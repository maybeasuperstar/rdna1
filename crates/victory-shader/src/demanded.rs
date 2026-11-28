//! The bits of a VGPR value that can reach anything the program does.
//!
//! A value shifted out of a 64-bit shift (`v_lshlrev_b64`) leaves nothing
//! behind, yet the instruction reads it. [`demanded`] follows a value to its
//! readers and, for a few bit operations by constants, works out which of
//! its bits their results still depend on, from the bits the results'
//! readers need in turn. Everything else needs every bit: other
//! instructions, modifiers, shifts by registers, cycles, deep chains. A
//! write that keeps the old value of its register in some lanes (a guard,
//! part of a dword) needs every bit of that old value, even where the
//! instruction also reads the register as an operand.

use std::collections::{HashMap, HashSet};

use crate::gfx10::{Fields, Operand};
use crate::ir::{Inst, Program, Reg, Value};
use crate::resource::Site;
use crate::structure::Structured;

const ALL: u32 = u32::MAX;
/// Readers followed in a chain before every bit counts.
const MAX_DEPTH: usize = 64;

/// The bits of `x` some lane may use. The operands of the instructions of
/// `skip` are the caller's to account for; the old values they keep are not.
pub(crate) fn demanded(p: &Program, st: &Structured, x: Value, skip: &HashSet<Site>) -> u32 {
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
    let mut d = Demand {
        p,
        st,
        skip,
        users,
        memo: HashMap::new(),
        open: HashSet::new(),
    };
    d.of(x, 0)
}

#[derive(Debug, Clone, Copy)]
enum User {
    Inst(usize, usize),
    Phi(usize, usize),
}

struct Demand<'a> {
    p: &'a Program,
    st: &'a Structured,
    skip: &'a HashSet<Site>,
    users: HashMap<Value, Vec<User>>,
    memo: HashMap<Value, u32>,
    /// Values whose demand is being worked out: met again, a cycle.
    open: HashSet<Value>,
}

impl Demand<'_> {
    fn of(&mut self, v: Value, depth: usize) -> u32 {
        if let Some(&d) = self.memo.get(&v) {
            return d;
        }
        if depth > MAX_DEPTH || !self.open.insert(v) {
            return ALL;
        }
        let mut d = 0;
        let users = self.users.get(&v).cloned().unwrap_or_default();
        for u in users {
            d |= match u {
                User::Phi(b, k) => {
                    let phi = self.p.blocks[b].phis[k].value;
                    self.of(phi, depth + 1)
                }
                User::Inst(b, i) => {
                    let skipped = self.skip.contains(&(b, i));
                    self.by_inst(b, i, v, depth, skipped)
                }
            };
            if d == ALL {
                break;
            }
        }
        self.open.remove(&v);
        self.memo.insert(v, d);
        d
    }

    /// The bits of `v` instruction `i` of block `b` may use; with `skipped`, only
    /// through the old values it keeps (the caller accounts for its operands).
    fn by_inst(&mut self, b: usize, i: usize, v: Value, depth: usize, skipped: bool) -> u32 {
        let (p, st) = (self.p, self.st);
        let inst = &p.blocks[b].insts[i];
        let operands = crate::ir::operand_reads(p, inst);
        let guarded = st.guards.get(b).and_then(|g| g.get(i)).is_none_or(Option::is_some);
        let mut d = 0;
        for &(r, rv) in &inst.reads {
            if rv != v {
                continue;
            }
            if !matches!(r, Reg::V(_)) {
                return ALL;
            }
            // The old value, which lanes that do not write all of the dword keep.
            if inst.write(r).is_some() && (guarded || !inst.writes_whole_dwords()) {
                return ALL;
            }
            if skipped {
                continue;
            }
            if operands.contains(&r) {
                let Some(o) = self.operand(inst, v, depth) else {
                    return ALL;
                };
                d |= o;
            } else if inst.write(r).is_none() {
                // Neither an operand nor an old value: not understood.
                return ALL;
            }
        }
        d
    }

    /// The bits of `v` a known bit operation of `inst` takes into its
    /// results, as their readers use them; `None` for any other.
    fn operand(&mut self, inst: &Inst, v: Value, depth: usize) -> Option<u32> {
        let Fields::Valu(f) = &inst.fields else { return None };
        if f.sdwa.is_some() || f.dpp.is_some() || f.neg != 0 || f.abs != 0 || f.clamp || f.omod != 0 {
            return None;
        }
        let Some(Operand::Vector { reg: dst, .. }) = f.dst else { return None };
        // Which dwords of the sources hold `v`: (source, dword).
        let at: Vec<(usize, u8)> = f
            .src
            .iter()
            .enumerate()
            .flat_map(|(k, s)| match *s {
                Operand::Vector { reg, dwords } => (0..dwords)
                    .filter(|&w| reg.checked_add(w).is_some_and(|r| inst.read(Reg::V(r)) == Some(v)))
                    .map(|w| (k, w))
                    .collect(),
                _ => Vec::new(),
            })
            .collect();
        if at.is_empty() {
            return None;
        }
        let shift = |k: usize, mask: u32| match f.src.get(k) {
            Some(&Operand::Const(c @ 128..=192)) => Some(u32::from(c - 128) & mask),
            Some(&Operand::Literal(x)) => Some(x & mask),
            _ => None,
        };
        let result = |l: &mut Self, w: u8| -> u32 {
            match dst.checked_add(w).and_then(|r| inst.write(Reg::V(r))) {
                Some(r) => l.of(r, depth + 1),
                None => ALL,
            }
        };
        match inst.name() {
            "v_lshlrev_b64" => {
                let k = shift(0, 63)?;
                let wide = u64::from(result(self, 1)) << 32 | u64::from(result(self, 0));
                let src = wide >> k;
                at.iter().try_fold(0, |d, &(s, w)| match (s, w) {
                    (1, 0) => Some(d | src as u32),
                    (1, 1) => Some(d | (src >> 32) as u32),
                    _ => None,
                })
            }
            "v_lshlrev_b32" => {
                let k = shift(0, 31)?;
                let src = result(self, 0) >> k;
                at.iter().try_fold(0, |d, &a| (a == (1, 0)).then_some(d | src))
            }
            "v_alignbit_b32" => {
                // ({src0, src1} >> k)[31:0]
                let k = shift(2, 31)?;
                let r = result(self, 0);
                let high = if k == 0 { 0 } else { r >> (32 - k) };
                at.iter().try_fold(0, |d, &a| match a {
                    (0, 0) => Some(d | high),
                    (1, 0) => Some(d | r << k),
                    _ => None,
                })
            }
            "v_or_b32" | "v_and_b32" | "v_xor_b32" | "v_and_or_b32" | "v_or3_b32" => {
                let r = result(self, 0);
                at.iter().all(|a| a.1 == 0).then_some(r)
            }
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const S_ENDPGM: u32 = 0xBF81_0000;

    fn build(words: &[u32]) -> Program {
        let code: Vec<u8> = words.iter().flat_map(|w| w.to_le_bytes()).collect();
        crate::ir::build(&code, false, 16).unwrap()
    }

    /// The bits of the value v1 holds on entry that `words` use.
    fn entry_v1(words: &[u32]) -> u32 {
        let p = build(words);
        let st = crate::structure::structure(&p).unwrap();
        let x = p.inputs.iter().find(|i| i.0 == Reg::V(1)).unwrap().1;
        demanded(&p, &st, x, &HashSet::new())
    }

    /// `v_lshlrev_b64 v[0:1], k, v[0:1]`.
    fn shl64(k: u32) -> [u32; 2] {
        [0xD6FF_0000, 0x0002_0080 + k]
    }

    const EXP_V2_V3: [u32; 2] = [0xF800_1803, 0x0000_0302]; // exp mrt0, v2, v3, off, off done vm
    const EXP_V0_V1: [u32; 2] = [0xF800_1803, 0x0000_0100]; // exp mrt0, v0, v1, off, off done vm

    #[test]
    fn bits_shifted_out_of_a_64_bit_shift_are_not_used() {
        // v[0:1] <<= 40 in two steps; the high dword's bits all leave.
        let mut w = Vec::new();
        w.extend(shl64(13));
        w.extend(shl64(27));
        w.extend(EXP_V0_V1);
        w.push(S_ENDPGM);
        assert_eq!(entry_v1(&w), 0);
        // Exported as is: every bit.
        assert_eq!(entry_v1(&[EXP_V0_V1[0], EXP_V0_V1[1], S_ENDPGM]), ALL);
    }

    #[test]
    fn bits_still_inside_a_shift_are_used() {
        // v[0:1] <<= 13: the low 19 bits of v1 are in the result's high dword.
        let mut w = shl64(13).to_vec();
        w.extend(EXP_V0_V1);
        w.push(S_ENDPGM);
        assert_eq!(entry_v1(&w), 0x0007_FFFF);
        // Then v2 = v1 << 20 and v3 = alignbit(v1, v0, 31) = v1 << 1 | v0 >> 31: the
        // shifted high dword's bits 0..30 reach v3, its source bits 0..17.
        let mut w = shl64(13).to_vec();
        w.extend([0x3404_0294, 0xD54E_0003, 0x027E_0101]); // v_lshlrev_b32 v2, 20, v1; v_alignbit_b32 v3, v1, v0, 31
        w.extend(EXP_V2_V3);
        w.push(S_ENDPGM);
        assert_eq!(entry_v1(&w), 0x0003_FFFF);
    }

    #[test]
    fn a_shift_by_a_register_uses_every_bit() {
        // v_lshlrev_b64 v[0:1], v4, v[0:1]
        let mut w = vec![0xD6FF_0000, 0x0002_0104];
        w.extend(shl64(40));
        w.extend(EXP_V0_V1);
        w.push(S_ENDPGM);
        assert_eq!(entry_v1(&w), ALL);
    }

    #[test]
    fn a_guarded_shift_keeps_the_old_value_elsewhere() {
        // After v_cmpx_gt_f32 v2, v3 the lanes outside EXEC keep v[0:1] as it was,
        // and the shift reads it in place: every bit, though it shifts all out.
        let mut w = vec![0x7C28_0702];
        w.extend(shl64(40));
        w.extend([0x887E_067E]); // s_or_b32 exec_lo, exec_lo, s6 (s6 = 0: no lane comes back)
        w.extend(EXP_V0_V1);
        w.push(S_ENDPGM);
        assert_eq!(entry_v1(&w), ALL);
    }

    #[test]
    fn a_skipped_instruction_still_keeps_its_old_value() {
        // v_cvt_f16_f32 v1, v0 keeps v1's high half; then v[0:1] <<= 40.
        let mut w = vec![0x7E02_1500];
        w.extend(shl64(40));
        w.extend(EXP_V0_V1);
        w.push(S_ENDPGM);
        let p = build(&w);
        let st = crate::structure::structure(&p).unwrap();
        let x = p.inputs.iter().find(|i| i.0 == Reg::V(1)).unwrap().1;
        let skip = HashSet::from([(0, 0)]);
        assert_eq!(demanded(&p, &st, x, &skip), ALL);
        // A whole write (v_cvt_f32_f16 v1, v0) leaves nothing: only its operands are skipped.
        let mut w = vec![0x7E02_1700];
        w.extend(shl64(40));
        w.extend(EXP_V0_V1);
        w.push(S_ENDPGM);
        let p = build(&w);
        let st = crate::structure::structure(&p).unwrap();
        let x = p.inputs.iter().find(|i| i.0 == Reg::V(1)).unwrap().1;
        assert_eq!(demanded(&p, &st, x, &skip), 0);
    }

    #[test]
    fn a_join_takes_what_every_reader_after_it_uses() {
        // if (s0 == 0) v1 = 1 (uniform), then v[0:1] <<= 40 and v1 exported too.
        let mut w = vec![0xBF06_8000, 0xBF85_0001, 0x7E02_0281]; // s_cmp_eq_u32 s0, 0; s_cbranch_scc1 +1; v_mov_b32 v1, 1
        w.extend(shl64(40));
        w.extend(EXP_V0_V1);
        w.push(S_ENDPGM);
        assert_eq!(entry_v1(&w), 0);
        let mut w = vec![0xBF06_8000, 0xBF85_0001, 0x7E02_0281];
        w.extend([0x7E04_0301]); // v_mov_b32 v2, v1
        w.extend(shl64(40));
        w.extend(EXP_V2_V3);
        w.push(S_ENDPGM);
        assert_eq!(entry_v1(&w), ALL);
    }
}
