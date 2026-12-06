//! Barycentrics for hosts without them (RDNA1: `BarycentricsSupported` is
//! false), for a mesh program drawn by its fallback vertex shader
//! ([`super::MeshFallback`]).
//!
//! A pixel program that needs the triangle's weights (`SV_Barycentrics`) or
//! an input's value at one corner (`attributeAtVertex`) gets a pipeline the
//! device refuses. Translated once more with them emulated, it reads both as
//! ordinary inputs instead, which the fallback vertex shader writes, drawn
//! unindexed (three vertices of its own per triangle, corner `SV_VertexID %
//! 3`):
//!
//! * the weights: an input `VICTORYBARY<mode>` of three floats with the
//!   interpolation mode the program asked for, which every corner writes as
//!   its own one-hot vector. Interpolated, that is the weights, in the same
//!   order (vertex 0 the provoking one), with the same perspective.
//! * an input at corner k (1 or 2): a constant input `VICTORYCORNER<n>` with
//!   the element's columns, which every corner of the triangle writes with
//!   the value of the vertex at corner k. Corner 0 is the element itself,
//!   declared constant (the provoking vertex's value).
//!
//! What is exact: both are what D3D12's own barycentrics give. What it
//! costs: such pipelines lose index reuse (three vertex shader runs per
//! triangle), and the new rows must fit the 32 a signature has.
//! Only programs the device would otherwise refuse are translated this way,
//! so nothing that draws today changes.
//!
//! Behind a translated vertex shader (triangles), a geometry shader of
//! three vertices in and out writes the same inputs instead
//! ([`emulate_barycentrics_with_geometry`]): it passes the vertex shader's
//! outputs on, register for register, and adds them after.

use std::cell::{Cell, RefCell};

use super::bitcode::{Attr, Term, V};
use super::container::SigElement;
use super::shader::{Geometry, Shader};
use super::{HostShader, MeshLayout, mesh_vs};
use crate::ShaderError;
use crate::dxbc::{Container, FourCC};
use crate::native::HwStage;

/// The weights' semantic name (index: the interpolation mode).
pub(crate) const WEIGHTS: &str = "VICTORYBARY";
/// The name of an input's value at another corner.
pub(crate) const CORNER: &str = "VICTORYCORNER";

/// `SFI0`'s barycentrics bit (`flags::BARYCENTRICS`).
const SFI0_BARYCENTRICS: u64 = 0x2_0000;

/// Where an emulated pixel input's value comes from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Source {
    /// The triangle's weights, one-hot at each corner.
    Weights,
    /// Input `name`/`index` at corner `k` of the triangle.
    Corner { name: String, index: u32, k: u8 },
}

/// A pixel input that stands in for barycentrics, as declared.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Emulated {
    pub element: SigElement,
    pub source: Source,
}

thread_local! {
    /// The first input row free for emulated inputs, while a translation
    /// emulates barycentrics ([`with_emulated`]).
    static FROM: Cell<Option<u32>> = const { Cell::new(None) };
    /// The emulated inputs the last lowering on this thread declared.
    static DECLARED: RefCell<Vec<Emulated>> = const { RefCell::new(Vec::new()) };
}

/// The first free row, when barycentrics are emulated.
pub(super) fn from() -> Option<u32> {
    FROM.get()
}

/// A lowering starts: what an earlier one declared is not its own.
pub(super) fn forget() {
    if FROM.get().is_some() {
        DECLARED.with_borrow_mut(Vec::clear);
    }
}

/// Runs `translate` with barycentrics emulated from row `first_row` on, and
/// the inputs its lowering declared for them.
pub(super) fn with_emulated<R>(first_row: u32, translate: impl FnOnce() -> R) -> (R, Vec<Emulated>) {
    let before = FROM.replace(Some(first_row));
    DECLARED.with_borrow_mut(Vec::clear);
    let r = translate();
    FROM.set(before);
    (r, DECLARED.take())
}

/// The weights' input for interpolation mode `mode`.
pub(super) fn weights(mode: u8) -> (SigElement, Source) {
    let element = SigElement {
        name: WEIGHTS.into(),
        index: u32::from(mode),
        kind: 0,
        comp: 9,
        interp: mode,
        row: None,
        col: 0,
        cols: 3,
        usage: 0,
        half: false,
    };
    (element, Source::Weights)
}

/// The input for `e`'s value at corner `k` (1 or 2).
pub(super) fn corner(e: &SigElement, k: u8) -> (SigElement, Source) {
    let row = e.row.unwrap_or(0);
    let element = SigElement {
        name: CORNER.into(),
        index: (row * 4 + u32::from(e.col)) * 3 + u32::from(k),
        kind: 0,
        comp: e.comp,
        interp: 1,
        row: None,
        col: e.col,
        cols: e.cols,
        usage: 0,
        half: false,
    };
    let source = Source::Corner {
        name: e.name.clone(),
        index: e.index,
        k,
    };
    (element, source)
}

/// The element of `inputs` for `(element, source)`, declared on a row of
/// its own after every other one (and from [`from`] on) the first time.
pub(super) fn declare(
    inputs: &mut Vec<SigElement>,
    first_row: u32,
    (mut element, source): (SigElement, Source),
) -> usize {
    if let Some(id) = inputs
        .iter()
        .position(|e| e.name == element.name && e.index == element.index)
    {
        return id;
    }
    let row = inputs
        .iter()
        .filter_map(|e| e.row.map(|r| r + 1))
        .max()
        .unwrap_or(0)
        .max(first_row);
    element.row = Some(row);
    DECLARED.with_borrow_mut(|d| {
        d.push(Emulated {
            element: element.clone(),
            source,
        })
    });
    inputs.push(element);
    inputs.len() - 1
}

/// Whether a translated container declares barycentrics in its `SFI0`
/// feature flags (a device without them refuses its pipelines).
pub fn uses_barycentrics(dxil: &[u8]) -> bool {
    let Ok(c) = Container::parse(dxil) else {
        return false;
    };
    let Some(bytes) = c
        .part(FourCC::SFI0)
        .and_then(|p| p.data.get(..8))
        .and_then(|s| <[u8; 8]>::try_from(s).ok())
    else {
        return false;
    };
    u64::from_le_bytes(bytes) & SFI0_BARYCENTRICS != 0
}

/// A pixel program translated with barycentrics emulated, and the vertex
/// shader of a mesh fallback that feeds it, drawn unindexed (as a
/// [`super::MeshFallback`] that is `expanded`, with the same compute pass).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EmulatedBarycentrics {
    pub pixel: HostShader,
    pub vertex: HostShader,
}

const fn unsupported(what: &'static str) -> ShaderError {
    ShaderError::Unsupported { offset: 0, what }
}

/// The pixel program of console container `pixel` with barycentrics
/// emulated, and the fallback vertex shader for the mesh program of console
/// container `mesh` (whose fallback has layout `layout`) that feeds it.
pub fn emulate_barycentrics(
    mesh: &[u8],
    pixel: &[u8],
    layout: &MeshLayout,
) -> Result<EmulatedBarycentrics, ShaderError> {
    // The mesh program's outputs as its lowering declares them
    // (`super::emit_with`): the vertex shader's record layout.
    let c = Container::parse(mesh)?;
    let sig = |fourcc| match c.part(fourcc) {
        Some(part) => super::signature(part.data),
        None => Ok(Vec::new()),
    };
    let mut outputs = sig(FourCC::OSG1)?;
    for e in &mut outputs {
        super::default_interp(e);
    }
    let mut prims = sig(FourCC::PSG1)?;
    prims.retain(|e| !matches!(e.kind, 10 | 30));
    for e in &mut prims {
        e.interp = 1;
    }
    if super::mesh_layout::packed_dwords(&outputs) != layout.vertex_dwords
        || super::mesh_layout::packed_dwords(&prims) != layout.primitive_dwords
    {
        return Err(unsupported(
            "a mesh program whose outputs are not those of its fallback",
        ));
    }
    // After every row the vertex shader writes (its per-primitive rows
    // follow the vertex rows, as `mesh_vs` places them).
    let vertex_end = outputs
        .iter()
        .filter_map(|o| o.row.map(|r| r + 1))
        .max()
        .unwrap_or(0);
    let low = prims.iter().filter_map(|p| p.row).min().unwrap_or(0);
    let prim_end = prims
        .iter()
        .filter_map(|p| p.row.map(|r| vertex_end + r - low + 1))
        .max()
        .unwrap_or(0);
    let first_row = vertex_end.max(prim_end);
    let (ps, emulated) = with_emulated(first_row, || super::translate(pixel));
    let ps = ps?;
    if ps.stage != HwStage::Ps {
        return Err(unsupported("barycentrics emulated outside a pixel program"));
    }
    if uses_barycentrics(&ps.dxil) {
        return Err(unsupported("barycentrics a pixel program still needs"));
    }
    if emulated.iter().any(|e| e.element.row.is_none_or(|r| r >= 32)) {
        return Err(unsupported("emulated barycentrics past a signature's 32 rows"));
    }
    let vertex = mesh_vs::vertex_shader_with(
        &outputs,
        &prims,
        layout.vertex_dwords,
        layout.primitive_dwords,
        &emulated,
    )
    .map_err(unsupported)?;
    Ok(EmulatedBarycentrics {
        pixel: ps,
        vertex: super::fallback_vertex_host(vertex),
    })
}

/// A pixel program translated with barycentrics emulated, and the geometry
/// shader (a DXIL container) that feeds it behind the translated vertex
/// shader it was made for (triangles only).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EmulatedGeometry {
    pub pixel: HostShader,
    pub geometry: Vec<u8>,
}

/// The pixel program of console container `pixel` with barycentrics
/// emulated, and the geometry shader that writes what stands in for them
/// behind the translated vertex shader `vs` (its [`HostShader::dxil`]).
pub fn emulate_barycentrics_with_geometry(
    vs: &[u8],
    pixel: &[u8],
) -> Result<EmulatedGeometry, ShaderError> {
    let c = Container::parse(vs)?;
    let outputs = match c.part(FourCC::OSG1) {
        Some(part) => super::signature(part.data)?,
        None => Vec::new(),
    };
    let first_row = outputs
        .iter()
        .filter_map(|o| o.row.map(|r| r + 1))
        .max()
        .unwrap_or(0);
    let (ps, emulated) = with_emulated(first_row, || super::translate(pixel));
    let ps = ps?;
    if ps.stage != HwStage::Ps {
        return Err(unsupported("barycentrics emulated outside a pixel program"));
    }
    if uses_barycentrics(&ps.dxil) {
        return Err(unsupported("barycentrics a pixel program still needs"));
    }
    if emulated.iter().any(|e| e.element.row.is_none_or(|r| r >= 32)) {
        return Err(unsupported("emulated barycentrics past a signature's 32 rows"));
    }
    let ps_inputs = match Container::parse(&ps.dxil)?.part(FourCC::ISG1) {
        Some(part) => super::signature(part.data)?,
        None => Vec::new(),
    };
    let geometry = geometry(outputs, &emulated, &ps_inputs)?;
    Ok(EmulatedGeometry { pixel: ps, geometry })
}

/// Vertices in and out: one triangle.
const CORNERS: u32 = 3;

/// The scalars a geometry shader may emit per invocation.
const MAX_SCALARS: u32 = 1024;

/// The geometry shader: the vertex shader's `outputs` as inputs and
/// outputs, then `emulated` (and the primitive id, if the pixel program's
/// `ps_inputs` declare one the vertex shader does not write).
pub(super) fn geometry(
    mut outputs: Vec<SigElement>,
    emulated: &[Emulated],
    ps_inputs: &[SigElement],
) -> Result<Vec<u8>, ShaderError> {
    if outputs.iter().any(|e| e.row.is_none()) {
        return Err(unsupported("a vertex output without a register"));
    }
    for e in &mut outputs {
        // As a vertex shader's outputs are declared (`rect`, `emit_with`).
        e.interp = match (e.kind, e.comp) {
            (3, _) => 4,
            (0 | 6 | 7, 9) => 2,
            (0, _) => 1,
            _ => 0,
        };
        e.usage = (1 << e.cols) - 1;
    }
    let mut s = Shader::new(false);
    s.geometry = Some(Geometry {
        max_vertices: CORNERS,
    });
    s.inputs = outputs.clone();
    let mut outs = outputs;
    // The primitive id the pixel program reads: the geometry stage gives it.
    let primitive = match ps_inputs
        .iter()
        .find(|e| e.kind == 10 && e.row.is_some())
        .filter(|_| !s.inputs.iter().any(|o| o.kind == 10))
    {
        Some(e) => {
            if outs.iter().any(|o| o.row == e.row) || emulated.iter().any(|x| x.element.row == e.row) {
                return Err(unsupported("a primitive id that shares a register"));
            }
            outs.push(SigElement {
                interp: 1,
                usage: (1 << e.cols) - 1,
                ..e.clone()
            });
            Some(outs.len() - 1)
        }
        None => None,
    };
    let first = outs.len();
    outs.extend(emulated.iter().map(|x| SigElement {
        usage: (1 << x.element.cols) - 1,
        ..x.element.clone()
    }));
    let scalars: u32 = outs.iter().map(|e| u32::from(e.cols)).sum();
    if scalars * CORNERS > MAX_SCALARS {
        return Err(unsupported("more output components than a geometry shader emits"));
    }
    s.outputs = outs;
    let b = s.entry;
    let float = |e: &SigElement| e.comp == 9;
    let load = |s: &mut Shader, id: usize, col: u8, vertex: u32| -> V {
        let (name, ty) = if float(&s.inputs[id]) {
            ("loadInput.f32", s.t.f32)
        } else {
            ("loadInput.i32", s.t.i32)
        };
        let args = [s.m.i32(id as u32), s.m.i32(0), s.m.i8(col), s.m.i32(vertex)];
        s.op(b, name, Attr::ReadNone, ty, 4, &args)
    };
    let store = |s: &mut Shader, id: usize, col: u8, x: V| {
        let name = if float(&s.outputs[id]) {
            "storeOutput.f32"
        } else {
            "storeOutput.i32"
        };
        let args = [s.m.i32(id as u32), s.m.i32(0), s.m.i8(col), x];
        s.op(b, name, Attr::NoUnwind, s.t.void, 5, &args);
    };
    // Where each corner input comes from: (input, its first column).
    let mut sources = Vec::new();
    for x in emulated {
        sources.push(match &x.source {
            Source::Weights => None,
            Source::Corner { name, index, k } => {
                let (id, e) = s
                    .inputs
                    .iter()
                    .enumerate()
                    .find(|(_, e)| e.name == *name && e.index == *index)
                    .ok_or(unsupported("an emulated input the vertex shader does not output"))?;
                let col = x.element.col;
                if col < e.col || col + x.element.cols > e.col + e.cols {
                    return Err(unsupported("an emulated input past its vertex output's columns"));
                }
                Some((id, col - e.col, u32::from(*k)))
            }
        });
    }
    let n = primitive.map(|_| s.op(b, "primitiveID.i32", Attr::ReadNone, s.t.i32, 108, &[]));
    let stream = s.m.i8(0);
    let (one, zero) = (s.m.f32(1.0f32.to_bits()), s.m.f32(0));
    for vertex in 0..CORNERS {
        for id in 0..s.inputs.len() {
            for col in 0..s.inputs[id].cols {
                let x = load(&mut s, id, col, vertex);
                store(&mut s, id, col, x);
            }
        }
        if let (Some(id), Some(n)) = (primitive, n) {
            store(&mut s, id, 0, n);
        }
        for (k, (x, source)) in emulated.iter().zip(&sources).enumerate() {
            let out = first + k;
            match *source {
                None => {
                    for c in 0..3 {
                        store(&mut s, out, c, if u32::from(c) == vertex { one } else { zero });
                    }
                }
                Some((id, from, corner)) => {
                    for c in 0..x.element.cols {
                        let v = load(&mut s, id, from + c, corner);
                        store(&mut s, out, c, v);
                    }
                }
            }
        }
        s.op(b, "emitStream", Attr::NoUnwind, s.t.void, 97, &[stream]);
    }
    s.m.terminate(b, Term::Ret);
    Ok(s.finish())
}
