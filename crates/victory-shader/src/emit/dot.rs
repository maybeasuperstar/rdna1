//! The console's integer dot products of four signed bytes,
//! `v_dot4_i32_i8` (VOP3P) and `v_dot4c_i32_i8` (VOP2), as shifts,
//! multiplies and adds: the host card has no such instruction either.
//!
//! The tests are in `valu_tests.rs`.

use super::{Bin, Fields, Inst, Lower, Operand, Reg, V, Why};

impl<'a> Lower<'a> {
    /// The four signed byte products of src0 and src1 added to src2
    /// (VOP3P) or to the destination (the VOP2 `c` form), wrapping at 32
    /// bits.
    pub(super) fn dot4_i8(&mut self, inst: &Inst, guard: Option<V>) -> Result<(), Why> {
        let Fields::Valu(v) = &inst.fields else {
            unreachable!()
        };
        if v.clamp || v.neg != 0 || v.neg_hi != 0 {
            return Err("modifiers on an integer dot product");
        }
        let c = self.cur;
        let (a, b, acc) = if inst.name() == "v_dot4_i32_i8" {
            // op_sel / op_sel_hi pick each 16-bit half of a source, as for
            // the other packed instructions.
            let mut ab = [None; 2];
            for (k, x) in ab.iter_mut().enumerate() {
                let lo = self.packed_src(inst, k, false, false)?;
                let hi = self.packed_src(inst, k, true, false)?;
                let k16 = self.s.m.i32(16);
                let hi = self.s.m.bin(c, Bin::Shl, hi, k16);
                *x = Some(self.s.m.bin(c, Bin::Or, lo, hi));
            }
            let [Some(a), Some(b)] = ab else {
                unreachable!()
            };
            (a, b, self.src(inst, 2)?)
        } else {
            let Some(Operand::Vector { reg, .. }) = v.dst else {
                return Err("an accumulator");
            };
            let acc = inst.read(Reg::V(reg)).ok_or("an accumulator")?;
            let acc = self.i32_of(acc)?;
            (self.src(inst, 0)?, self.src(inst, 1)?, acc)
        };
        let k24 = self.s.m.i32(24);
        let mut r = acc;
        for i in 0..4u32 {
            let byte = |l: &mut Self, x: V| {
                let up = l.s.m.i32(24 - 8 * i);
                let t = l.s.m.bin(c, Bin::Shl, x, up);
                l.s.m.bin(c, Bin::AShr, t, k24)
            };
            let (x, y) = (byte(self, a), byte(self, b));
            let p = self.s.m.bin(c, Bin::Mul, x, y);
            r = self.s.m.bin(c, Bin::Add, r, p);
        }
        self.write_i(inst, r, guard)
    }
}
