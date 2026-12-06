//! The vertex shader that draws what a mesh program run as compute wrote
//! ([`super::MeshLayout`]), reading `u0`-`u2` as `t0`-`t2` in
//! [`MESH_OUT_SPACE`]. Its outputs are the mesh program's output
//! signature, so the title's pixel shader (which links by semantic) stays
//! as it is.
//!
//! * Without per-primitive outputs it is drawn indexed (`u1` the index
//!   buffer): vertex `SV_VertexID` is vertex record `SV_VertexID`.
//! * With them, it is drawn unindexed, three vertices per primitive:
//!   vertex `SV_VertexID` is corner `SV_VertexID % 3` of primitive
//!   `SV_VertexID / 3`. It reads the corner's vertex index from `t1` and
//!   writes the primitive's record from `t2` as constant-interpolated
//!   outputs after the vertex outputs: the same value at every corner.

use super::bary_emul::{Emulated, Source};
use super::bitcode::{Attr, Bin, Cast, Term, V, pred};
use super::container::SigElement;
use super::shader::{MESH_OUT_SPACE, Shader};

/// Writes the packed record elements `elements` of the raw buffer
/// `t<register>` at byte `base` as outputs `first..`.
fn copy_record(s: &mut Shader, register: u8, base: V, elements: &[SigElement], first: usize) {
    let e = s.entry;
    let i32t = s.t.i32;
    let h = s.mesh_in_handle(register);
    let mut dword = 0u32;
    for (k, el) in elements.iter().enumerate() {
        if el.cols == 0 {
            continue;
        }
        let at = s.m.i32(dword * 4);
        let off = s.m.bin(e, Bin::Add, base, at);
        let loaded = load_vec(s, h, off, (1u8 << el.cols) - 1);
        for col in 0..el.cols {
            let x = s.m.extract(e, loaded, u32::from(col));
            let (suffix, x) = if el.comp == 9 {
                (".f32", x)
            } else {
                (".i32", s.m.cast(e, Cast::Bitcast, x, i32t))
            };
            let args = [s.m.i32((first + k) as u32), s.m.i32(0), s.m.i8(col), x];
            let void = s.t.void;
            s.op(
                e,
                &format!("storeOutput{suffix}"),
                Attr::NoUnwind,
                void,
                5,
                &args,
            );
        }
        dword += u32::from(el.cols);
    }
}

/// Up to four dwords at byte `off` of raw buffer `h`, as floats (`ResRet`).
fn load_vec(s: &mut Shader, h: V, off: V, mask: u8) -> V {
    let e = s.entry;
    let (u, mask, al) = (s.m.undef(s.t.i32), s.m.i8(mask), s.m.i32(4));
    s.op(
        e,
        "rawBufferLoad.f32",
        Attr::ReadOnly,
        s.t.res_ret,
        139,
        &[h, off, u, mask, al],
    )
}

/// The dword at byte `off` of raw buffer `h`, as a float.
fn load(s: &mut Shader, h: V, off: V) -> V {
    let r = load_vec(s, h, off, 1);
    s.m.extract(s.entry, r, 0)
}

/// The vertex shader for a mesh program with these output and
/// per-primitive elements (in signature order, as the program was lowered
/// with) and record sizes in dwords; unindexed when `prims` is not empty.
pub(crate) fn vertex_shader(
    outputs: &[SigElement],
    prims: &[SigElement],
    vertex_dwords: u32,
    primitive_dwords: u32,
) -> Vec<u8> {
    vertex_shader_with(outputs, prims, vertex_dwords, primitive_dwords, &[])
        .expect("a vertex shader without emulated inputs")
}

/// The dword of a record at `base` that holds channel `channel` (absolute,
/// as signatures count columns) of `name`/`index`, if `elements` has it.
fn channel_at(
    elements: &[SigElement],
    name: &str,
    index: u32,
    channel: u8,
) -> Option<u32> {
    let (k, e) = elements
        .iter()
        .enumerate()
        .find(|(_, e)| e.name == name && e.index == index)?;
    (channel >= e.col && channel < e.col + e.cols)
        .then(|| super::mesh_layout::elem_dword_offset(elements, k) + u32::from(channel - e.col))
}

/// [`vertex_shader`], also writing the pixel inputs that stand in for
/// barycentrics (`super::bary_emul`), after every other output: then it is
/// unindexed even without per-primitive outputs.
pub(crate) fn vertex_shader_with(
    outputs: &[SigElement],
    prims: &[SigElement],
    vertex_dwords: u32,
    primitive_dwords: u32,
    emulated: &[Emulated],
) -> Result<Vec<u8>, &'static str> {
    let expanded = !prims.is_empty() || !emulated.is_empty();
    let mut s = Shader::new(false);
    s.inputs = vec![SigElement {
        name: "SV_VertexID".into(),
        index: 0,
        kind: 1,
        comp: 5,
        interp: 0,
        row: Some(0),
        col: 0,
        cols: 1,
        usage: 1,
        half: false,
    }];
    let e = s.entry;
    let i32t = s.t.i32;
    let args = [s.m.i32(0), s.m.i32(0), s.m.i8(0), s.m.undef(i32t)];
    let id = s.op(e, "loadInput.i32", Attr::ReadNone, i32t, 4, &args);
    let vertex = if !expanded {
        id
    } else {
        // The corner's index: triangles are three consecutive dwords.
        let four = s.m.i32(4);
        let at = s.m.bin(e, Bin::Mul, id, four);
        let h = s.mesh_in_handle(1);
        let x = load(&mut s, h, at);
        s.m.cast(e, Cast::Bitcast, x, i32t)
    };
    let record = s.m.i32(vertex_dwords * 4);
    let base = s.m.bin(e, Bin::Mul, vertex, record);
    copy_record(&mut s, 0, base, outputs, 0);
    // Per-primitive outputs go in rows after the vertex outputs, constant.
    let first_row = outputs
        .iter()
        .filter_map(|o| o.row.map(|r| r + 1))
        .max()
        .unwrap_or(0);
    let low = prims.iter().filter_map(|p| p.row).min().unwrap_or(0);
    let mut placed: Vec<SigElement> = prims
        .iter()
        .cloned()
        .map(|mut p| {
            p.row = p.row.map(|r| first_row + r - low);
            p.interp = 1;
            p
        })
        .collect();
    if !prims.is_empty() {
        let three = s.m.i32(3);
        let primitive = s.m.bin(e, Bin::UDiv, id, three);
        let record = s.m.i32(primitive_dwords * 4);
        let base = s.m.bin(e, Bin::Mul, primitive, record);
        copy_record(&mut s, 2, base, prims, outputs.len());
    }
    if !emulated.is_empty() {
        let first = outputs.len() + prims.len();
        emulate(&mut s, id, outputs, prims, vertex_dwords, primitive_dwords, emulated, first)?;
    }
    let mut all: Vec<SigElement> = outputs.to_vec();
    all.append(&mut placed);
    all.extend(emulated.iter().map(|e| e.element.clone()));
    s.outputs = all
        .into_iter()
        .map(|mut el| {
            el.usage = (1 << el.cols) - 1;
            el
        })
        .collect();
    s.m.terminate(e, Term::Ret);
    debug_assert_eq!(MESH_OUT_SPACE, super::MESH_OUT_SPACE);
    Ok(s.finish())
}

/// Writes outputs `first..` for `emulated`, at vertex `id` of an unindexed
/// draw: the weights as the corner's one-hot vector, an input at corner k
/// as that vertex's record (or the primitive's, for a per-primitive one).
#[allow(clippy::too_many_arguments)]
fn emulate(
    s: &mut Shader,
    id: V,
    outputs: &[SigElement],
    prims: &[SigElement],
    vertex_dwords: u32,
    primitive_dwords: u32,
    emulated: &[Emulated],
    first: usize,
) -> Result<(), &'static str> {
    let e = s.entry;
    let i32t = s.t.i32;
    let three = s.m.i32(3);
    let primitive = s.m.bin(e, Bin::UDiv, id, three);
    let corner = s.m.bin(e, Bin::URem, id, three);
    let indices = s.mesh_in_handle(1);
    let void = s.t.void;
    let store = |s: &mut Shader, out: usize, col: u8, x: V, float: bool| {
        let (suffix, x) = if float {
            (".f32", x)
        } else {
            (".i32", s.m.cast(e, Cast::Bitcast, x, i32t))
        };
        let args = [s.m.i32(out as u32), s.m.i32(0), s.m.i8(col), x];
        s.op(e, &format!("storeOutput{suffix}"), Attr::NoUnwind, void, 5, &args);
    };
    for (n, em) in emulated.iter().enumerate() {
        let out = first + n;
        let el = &em.element;
        match &em.source {
            Source::Weights => {
                let (one, zero) = (s.m.f32(1.0f32.to_bits()), s.m.f32(0));
                for c in 0..3u8 {
                    let k = s.m.i32(u32::from(c));
                    let is = s.m.cmp(e, pred::EQ, corner, k);
                    let w = s.m.select(e, is, one, zero);
                    store(s, out, c, w, true);
                }
            }
            Source::Corner { name, index, k } => {
                // The record: the vertex at corner k, or the primitive's.
                let in_vertex = channel_at(outputs, name, *index, el.col).is_some();
                let (register, base) = if in_vertex {
                    let three_p = s.m.bin(e, Bin::Mul, primitive, three);
                    let kk = s.m.i32(u32::from(*k));
                    let at = s.m.bin(e, Bin::Add, three_p, kk);
                    let four = s.m.i32(4);
                    let at = s.m.bin(e, Bin::Mul, at, four);
                    let x = load(s, indices, at);
                    let v = s.m.cast(e, Cast::Bitcast, x, i32t);
                    let record = s.m.i32(vertex_dwords * 4);
                    (0, s.m.bin(e, Bin::Mul, v, record))
                } else {
                    let record = s.m.i32(primitive_dwords * 4);
                    (2, s.m.bin(e, Bin::Mul, primitive, record))
                };
                let elements = if in_vertex { outputs } else { prims };
                let h = s.mesh_in_handle(register);
                for c in 0..el.cols {
                    let dword = channel_at(elements, name, *index, el.col + c)
                        .ok_or("an emulated input the mesh program does not output")?;
                    let at = s.m.i32(dword * 4);
                    let off = s.m.bin(e, Bin::Add, base, at);
                    let x = load(s, h, off);
                    store(s, out, c, x, el.comp == 9);
                }
            }
        }
    }
    Ok(())
}
