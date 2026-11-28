//! Whether a VGPR value a program overwrites can still reach a use, lane by
//! lane.
//!
//! A VGPR write keeps the old value in the lanes that do not run it (outside
//! its guard, [`Structured::guards`]), so the IR has it read the old value.
//! An `if`/`else` that writes the same register on both sides reads it twice
//! that way, yet no lane ends up with it: the `then` write keeps it only
//! where the `else` write runs. [`OldValues::reaches_use`] follows a value
//! through such writes with the lane condition under which the register can
//! still hold it, a conjunction of [`Bools`](crate::structure::Bools) literals,
//! and asks whether some lane that runs a reader can satisfy it.
//!
//! Conservative throughout, since a value found dead is replaced by zero: a
//! read of another lane's register (DPP, lane reads and permutes, swizzles,
//! image instructions with their derivatives, exports) is a use whatever the
//! lanes; so is a write that keeps part of a dword, any read it does not
//! understand, and a search that grows past its budget. A join forgets the
//! conditions it gets over a back edge (they name the previous round's
//! values), and joins every condition it gets.

use std::collections::{HashMap, HashSet};

use crate::gfx10::Fields;
use crate::ir::{Inst, Program, Reg, Value};
use crate::resource::Site;
use crate::structure::{Bool, Meets, Structured};

/// Values the search may visit (each with each condition) before it gives up
/// and counts a use.
const MAX_VISITS: usize = 1 << 14;

#[derive(Debug, Clone, Copy)]
enum User {
    Inst(usize, usize),
    Phi(usize, usize),
}

/// The readers of every value of a program, with its per-lane form.
pub(crate) struct OldValues<'a> {
    p: &'a Program,
    st: &'a Structured,
    users: HashMap<Value, Vec<User>>,
    /// Reverse-postorder index per block (`usize::MAX` when unreachable).
    rpo: Vec<usize>,
}

/// A lane condition: every `(b, holds)` at once.
type Held = Vec<(Bool, bool)>;

impl<'a> OldValues<'a> {
    pub(crate) fn new(p: &'a Program, st: &'a Structured) -> Self {
        let mut users: HashMap<Value, Vec<User>> = HashMap::new();
        for (b, block) in p.blocks.iter().enumerate() {
            for (k, phi) in block.phis.iter().enumerate() {
                for &a in &phi.args {
                    users.entry(a).or_default().push(User::Phi(b, k));
                }
            }
            for (i, inst) in block.insts.iter().enumerate() {
                let mut read: Vec<Value> = inst.reads.iter().map(|r| r.1).collect();
                read.sort_unstable();
                read.dedup();
                for v in read {
                    users.entry(v).or_default().push(User::Inst(b, i));
                }
            }
        }
        let mut rpo = vec![usize::MAX; p.blocks.len()];
        for (k, &b) in crate::ir::reverse_postorder(&p.blocks).iter().enumerate() {
            rpo[b] = k;
        }
        OldValues { p, st, users, rpo }
    }

    /// Whether some lane may use `x`: read it, or a register still holding
    /// it, as data. The instructions of `skip` are not looked at (their reads
    /// are the caller's to account for).
    pub(crate) fn reaches_use(&self, x: Value, skip: &HashSet<Site>) -> bool {
        let mut work: Vec<(Value, Held)> = vec![(x, Vec::new())];
        let mut seen: HashSet<(Value, Held)> = HashSet::new();
        let mut meets = Meets::default();
        while let Some((v, mut held)) = work.pop() {
            held.sort_unstable();
            held.dedup();
            if !seen.insert((v, held.clone())) {
                continue;
            }
            if seen.len() > MAX_VISITS {
                return true;
            }
            for &u in self.users.get(&v).map_or(&[][..], Vec::as_slice) {
                match u {
                    User::Phi(b, k) => {
                        let block = &self.p.blocks[b];
                        let phi = &block.phis[k];
                        for (&a, &pred) in phi.args.iter().zip(&block.preds) {
                            if a != v {
                                continue;
                            }
                            let back = self.rpo[pred] == usize::MAX
                                || self.rpo[b] == usize::MAX
                                || self.rpo[pred] >= self.rpo[b];
                            work.push((phi.value, if back { Vec::new() } else { held.clone() }));
                        }
                    }
                    User::Inst(b, i) => {
                        if !skip.contains(&(b, i))
                            && self.inst_uses(b, i, v, &held, &mut work, &mut meets)
                        {
                            return true;
                        }
                    }
                }
            }
        }
        false
    }

    /// Whether instruction `i` of block `b` uses `v`, which its registers
    /// hold under `held`; a write that keeps it in some lanes queues its
    /// result on `work`.
    fn inst_uses(
        &self,
        b: usize,
        i: usize,
        v: Value,
        held: &Held,
        work: &mut Vec<(Value, Held)>,
        meets: &mut Meets,
    ) -> bool {
        let (p, st) = (self.p, self.st);
        let inst = &p.blocks[b].insts[i];
        let operands = crate::ir::operand_reads(p, inst);
        let (Some(&reach), Some(guard)) = (
            st.reach.get(b),
            st.guards.get(b).and_then(|g| g.get(i)).copied(),
        ) else {
            return true;
        };
        for &(r, rv) in &inst.reads {
            if rv != v {
                continue;
            }
            let mut lanes = held.clone();
            lanes.push((reach, true));
            let written = match r {
                Reg::V(_) => inst.write(r),
                _ => None,
            };
            if operands.contains(&r) || written.is_none() {
                // Data: in the lanes that run the instruction, or any lane's.
                if cross_lane(inst) {
                    return true;
                }
                let mut run = lanes.clone();
                run.extend(guard.map(|g| (g, true)));
                if st.bools.meet_seen(&run, meets) {
                    return true;
                }
            }
            // A register the instruction also writes (read as data or not)
            // keeps the value in the lanes outside its guard.
            let Some(w) = written else { continue };
            if !inst.writes_whole_dwords() {
                return true;
            }
            if let Some(g) = guard {
                lanes.push((g, false));
                if st.bools.meet_seen(&lanes, meets) {
                    work.push((w, lanes));
                }
            }
            // Unguarded and whole: every lane that gets here overwrites it.
        }
        false
    }
}

/// Whether `inst` may read a VGPR of a lane other than the one running it.
fn cross_lane(inst: &Inst) -> bool {
    let name = inst.name();
    match &inst.fields {
        Fields::Valu(v) => {
            v.dpp.is_some()
                || ["readlane", "readfirstlane", "writelane", "permlane", "movrel", "swap"]
                    .iter()
                    .any(|k| name.contains(k))
        }
        Fields::Ds { .. } => matches!(name, "ds_swizzle_b32" | "ds_permute_b32" | "ds_bpermute_b32"),
        Fields::Vintrp { .. } | Fields::Buffer { .. } | Fields::Flat { .. } => false,
        // Image instructions (derivatives of their coordinates), exports and
        // whatever else.
        _ => true,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ir::Reg;

    const S_ENDPGM: u32 = 0xBF81_0000;
    const V_CMP_GT_F32: u32 = 0x7C08_0300; // v_cmp_gt_f32 vcc_lo, v0, v1
    const SAVEEXEC: u32 = 0xBE86_3C6A; // s_and_saveexec_b32 s6, vcc_lo
    const ELSE: u32 = 0x897E_7E06; // s_xor_b32 exec_lo, s6, exec_lo
    const RESTORE: u32 = 0x887E_067E; // s_or_b32 exec_lo, exec_lo, s6
    const MOV_V2_ONE: u32 = 0x7E04_02F2; // v_mov_b32 v2, 1.0
    const MOV_V2_TWO: u32 = 0x7E04_02F4; // v_mov_b32 v2, 2.0

    fn build(words: &[u32]) -> Program {
        let code: Vec<u8> = words.iter().flat_map(|w| w.to_le_bytes()).collect();
        crate::ir::build(&code, false, 16).unwrap()
    }

    /// Whether the value v2 holds on entry reaches a use.
    fn entry_v2_used(words: &[u32]) -> bool {
        let p = build(words);
        let st = crate::structure::structure(&p).unwrap();
        let x = p.inputs.iter().find(|i| i.0 == Reg::V(2)).unwrap().1;
        OldValues::new(&p, &st).reaches_use(x, &HashSet::new())
    }

    /// `if (v0 > v1) { then } else { other }`, then `after` and the end.
    fn if_else(then: &[u32], other: &[u32], after: &[u32]) -> Vec<u32> {
        let mut w = vec![V_CMP_GT_F32, SAVEEXEC];
        w.extend_from_slice(then);
        w.push(ELSE);
        w.extend_from_slice(other);
        w.push(RESTORE);
        w.extend_from_slice(after);
        w.push(S_ENDPGM);
        w
    }

    const EXP_V2: [u32; 2] = [0xF800_180F, 0x0202_0202]; // exp mrt0, v2, v2, v2, v2 done vm

    #[test]
    fn a_register_written_on_both_sides_loses_its_old_value() {
        assert!(!entry_v2_used(&if_else(&[MOV_V2_ONE], &[MOV_V2_TWO], &EXP_V2)));
        // The first write of v2 alone: the value is still read.
        assert!(entry_v2_used(&[EXP_V2[0], EXP_V2[1], S_ENDPGM]));
    }

    #[test]
    fn a_register_written_on_one_side_keeps_it_elsewhere() {
        assert!(entry_v2_used(&if_else(&[MOV_V2_ONE], &[], &EXP_V2)));
        assert!(entry_v2_used(&if_else(&[], &[MOV_V2_TWO], &EXP_V2)));
    }

    #[test]
    fn a_read_inside_the_side_that_overwrote_it_is_no_use() {
        // v_add_f32 v3, v2, v2 in the `then` lanes, which wrote v2 first.
        let add = 0x0606_0502;
        assert!(!entry_v2_used(&if_else(&[MOV_V2_ONE, add], &[MOV_V2_TWO], &EXP_V2)));
        // Before the write, it reads the old value.
        assert!(entry_v2_used(&if_else(&[add, MOV_V2_ONE], &[MOV_V2_TWO], &EXP_V2)));
    }

    #[test]
    fn a_register_read_and_written_under_a_guard_keeps_it_elsewhere() {
        // then: v2 = 1.0; v2 = v2 + v2 (v_add_f32 v2, v2, v2); no else: the
        // lanes outside the `if` still export the old v2 through both writes.
        let add_into_v2 = 0x0604_0502;
        assert!(entry_v2_used(&if_else(&[MOV_V2_ONE, add_into_v2], &[], &EXP_V2)));
        // Overwritten on the other side too, it is dead.
        assert!(!entry_v2_used(&if_else(&[MOV_V2_ONE, add_into_v2], &[MOV_V2_TWO], &EXP_V2)));
    }

    #[test]
    fn reads_of_other_lanes_count_whatever_the_lanes() {
        // In the `then` lanes, after their write: other lanes still have it.
        let dpp = [0x7E06_02FA, 0xFF00_B102]; // v_mov_b32 v3, v2 quad_perm:[1,0,3,2]
        let swizzle = [0xD8D4_041F, 0x0300_0002]; // ds_swizzle_b32 v3, v2 offset:0x41f
        let readlane = [0xD760_0003, 0x0001_0102]; // v_readlane_b32 s3, v2, 0
        for reader in [&dpp[..], &swizzle[..], &readlane[..]] {
            let mut then = vec![MOV_V2_ONE];
            then.extend_from_slice(reader);
            assert!(entry_v2_used(&if_else(&then, &[MOV_V2_TWO], &EXP_V2)), "{reader:08X?}");
        }
    }

    #[test]
    fn derivatives_of_image_coordinates_count_whatever_the_lanes() {
        // s_mov_b32 s8..s11, 0; image_sample v4, v[2:3], s[0:7], s[8:11].
        let mut then = vec![MOV_V2_ONE];
        then.extend([0xBE88_0380, 0xBE89_0380, 0xBE8A_0380, 0xBE8B_0380]);
        then.extend([0xF080_0108, 0x0040_0402]);
        assert!(entry_v2_used(&if_else(&then, &[MOV_V2_TWO], &EXP_V2)));
    }

    #[test]
    fn a_partial_write_keeps_its_old_value() {
        // v_cvt_f16_f32 v2, v0 on one side keeps v2's high half.
        let half = 0x7E04_1500;
        assert!(entry_v2_used(&if_else(&[half], &[MOV_V2_TWO], &EXP_V2)));
    }

    #[test]
    fn a_loop_forgets_what_its_rounds_held() {
        // do { if (v0 > v1) v3 = v2 + v2; v2 = 4.0; if (v0 > v1) v2 = 1.0; v0 += 1.0 }
        // while (s0 != 0): the 4.0 the second `if` keeps where v0 > v1 fails is
        // read by the next round's first `if`, whose test is a new one.
        let w = [
            0x7E08_0280, // v_mov_b32 v4, 0
            V_CMP_GT_F32, // 0x4: loop
            SAVEEXEC,
            0x0606_0502, // v_add_f32 v3, v2, v2
            RESTORE,
            0x7E04_02F6, // 0x14: v_mov_b32 v2, 4.0
            SAVEEXEC,
            MOV_V2_ONE,
            RESTORE,
            0x0600_00F2, // v_add_f32 v0, 1.0, v0
            0xBF06_8000, // s_cmp_eq_u32 s0, 0
            0xBF84_FFF5, // s_cbranch_scc0 loop
            0xF800_180F,
            0x0303_0303, // exp mrt0, v3, v3, v3, v3 done vm
            S_ENDPGM,
        ];
        let p = build(&w);
        let st = crate::structure::structure(&p).unwrap();
        let x = p
            .blocks
            .iter()
            .flat_map(|b| &b.insts)
            .find(|i| i.machine.offset == 0x14)
            .and_then(|i| i.write(Reg::V(2)))
            .unwrap();
        assert!(OldValues::new(&p, &st).reaches_use(x, &HashSet::new()));
    }
}
