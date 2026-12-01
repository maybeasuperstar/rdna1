//! Optional LLVM/DXC optimization (`IDxcOptimizer`) over emitted DXIL.
//!
//! Lowering writes straight-line and loop IR without general LLVM clean-up
//! passes. For shaders with loops and nontrivial control-flow joins, running
//! DXC's optimizer ("Receita R") cuts VGPR register pressure, scratch spills,
//! and instruction count, and simplifies CFGs that otherwise trip downstream
//! compilers (`dxil-spirv`). Straight-line shaders are skipped because passes
//! like `-instcombine` can increase register live ranges there.
//!
//! Controlled by `VICTORY_DXC_OPT` (`1`/`on`/`selective` or unset: selective;
//! `0`/`off`: disabled; `all`: every shader). The DLL is loaded from
//! `VICTORY_DXCOMPILER` if set, else the newest Windows SDK's
//! `bin\<version>\x64\dxcompiler.dll`, else the DLL search path. If the DLL is
//! missing or any step fails, the unoptimized container is returned intact.

use super::bitcode::CfgStats;

/// How `VICTORY_DXC_OPT` selects shaders to optimize.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub enum Mode {
    Off = 0,
    Selective = 1,
    All = 2,
}

/// Parses `VICTORY_DXC_OPT` (`None` -> `Selective`). Pure, for testing.
pub fn parse_mode(value: Option<&str>) -> Mode {
    match value.map(str::trim).map(str::to_ascii_lowercase).as_deref() {
        Some("0" | "off" | "false") => Mode::Off,
        Some("all") => Mode::All,
        _ => Mode::Selective,
    }
}

/// Active `VICTORY_DXC_OPT` mode.
pub fn mode() -> Mode {
    static MODE: std::sync::OnceLock<Mode> = std::sync::OnceLock::new();
    *MODE.get_or_init(|| parse_mode(std::env::var("VICTORY_DXC_OPT").ok().as_deref()))
}

/// Whether `stats` qualifies for DXC optimization under `mode`.
pub(crate) fn should_optimize_with(mode: Mode, stats: CfgStats) -> bool {
    match mode {
        Mode::Off => false,
        Mode::All => true,
        Mode::Selective => stats.back_edges >= 1 && stats.blocks >= 64 && stats.phis >= 80,
    }
}

/// Whether `stats` qualifies under the configured [`mode`].
pub(crate) fn should_optimize(stats: CfgStats) -> bool {
    should_optimize_with(mode(), stats)
}

/// Optimizes `container` (a valid DXBC/DXIL container whose original `ShaderFlags`
/// were `flags`), returning a re-assembled and container-hashed DXBC, or `None`
/// to fall back to the original container.
#[cfg(windows)]
pub(crate) fn optimize(container: &[u8], flags: u64) -> Option<Vec<u8>> {
    win::optimize(container, flags)
}

#[cfg(not(windows))]
pub(crate) fn optimize(_container: &[u8], _flags: u64) -> Option<Vec<u8>> {
    None
}

/// Whether the `@main` body in LLVM IR disassembly still references `i64`.
fn has_i64_in_main(ll: &str) -> bool {
    let mut in_main = false;
    for raw in ll.lines() {
        let line = raw.trim();
        if !in_main {
            if line.starts_with("define ") && line.contains("@main(") {
                in_main = true;
            }
            continue;
        }
        if line == "}" {
            break;
        }
        let code = line.split(';').next().unwrap_or("");
        if contains_token(code.as_bytes(), b"i64") {
            return true;
        }
    }
    false
}

fn contains_token(hay: &[u8], tok: &[u8]) -> bool {
    let is_ident = |b: u8| b.is_ascii_alphanumeric() || b == b'_';
    let mut from = 0;
    while let Some(pos) = hay[from..].windows(tok.len()).position(|w| w == tok) {
        let start = from + pos;
        let end = start + tok.len();
        let left_ok = start == 0 || !is_ident(hay[start - 1]);
        let right_ok = end == hay.len() || !is_ident(hay[end]);
        if left_ok && right_ok {
            return true;
        }
        from = start + 1;
    }
    false
}

/// Clears `flags::INT64` from `!dx.entryPoints`'s `ShaderFlags` property node
/// in disassembled DXIL text so re-assembly produces matching metadata and `SFI0`.
fn clear_int64_flag_in_ll(ll: &str) -> Option<String> {
    let ep_line = ll.lines().find(|l| l.trim_start().starts_with("!dx.entryPoints"))?;
    let ep_ref = extract_braced(ep_line)?.trim();
    let ep_id = ep_ref.split(',').next()?.trim();
    if !ep_id.starts_with('!') {
        return None;
    }
    let ep_def = find_md_def(ll, ep_id)?;
    let ep_body = extract_braced(ep_def)?;
    let props_id = ep_body.rsplit(',').next()?.trim();
    if !props_id.starts_with('!') {
        return None;
    }
    let props_def = find_md_def(ll, props_id)?;
    let open = props_def.find('{')?;
    let close = props_def.rfind('}')?;
    let inner = &props_def[open + 1..close];

    // Entry properties are tag/value pairs: `i32 0, i64 <flags>`.
    let items: Vec<&str> = inner.split(',').map(str::trim).collect();
    let mut i = 0;
    while i + 1 < items.len() {
        if items[i] == "i32 0"
            && let Some(num_str) = items[i + 1].strip_prefix("i64 ")
            && let Ok(val) = num_str.trim().parse::<u64>()
        {
            let cleared = val & !super::shader::flags::INT64;
            if cleared == val {
                return None;
            }
            let replacement = format!("i64 {cleared}");
            let mut new_items: Vec<String> = items.iter().map(|s| (*s).to_string()).collect();
            new_items[i + 1] = replacement;
            let new_line = format!("{}{{{}}}", &props_def[..open], new_items.join(", "));
            // Preserve the exact `ll` body while replacing `props_def`.
            let offset = props_def.as_ptr() as usize - ll.as_ptr() as usize;
            let mut out = String::with_capacity(ll.len());
            out.push_str(&ll[..offset]);
            out.push_str(&new_line);
            out.push_str(&ll[offset + props_def.len()..]);
            return Some(out);
        }
        i += 2;
    }
    None
}

fn extract_braced(line: &str) -> Option<&str> {
    let open = line.find("!{")?;
    let close = line.rfind('}')?;
    (open + 2 <= close).then(|| &line[open + 2..close])
}

fn find_md_def<'a>(ll: &'a str, id: &str) -> Option<&'a str> {
    let prefix = format!("{id} = ");
    ll.lines().find(|l| l.starts_with(&prefix))
}

#[cfg(windows)]
mod win {
    use std::cell::RefCell;
    use std::ffi::c_void;
    use std::path::PathBuf;
    use std::sync::OnceLock;

    use windows_sys::Win32::System::LibraryLoader::{GetProcAddress, LoadLibraryW};

    type Hresult = i32;
    type Object = *mut *const usize;
    type CreateInstance =
        unsafe extern "system" fn(*const Guid, *const Guid, *mut *mut c_void) -> Hresult;

    #[repr(C)]
    struct Guid(u32, u16, u16, [u8; 8]);

    // GUIDs from Windows SDK `dxcapi.h` (10.0.26100.0).
    const CLSID_DXC_UTILS: Guid = Guid(
        0x6245_d6af,
        0x66e0,
        0x48fd,
        [0x80, 0xb4, 0x4d, 0x27, 0x17, 0x96, 0x74, 0x8c],
    );
    const IID_IDXC_UTILS: Guid = Guid(
        0x4605_c4cb,
        0x2019,
        0x492a,
        [0xad, 0xa4, 0x65, 0xf2, 0x0b, 0xb7, 0xd6, 0x7f],
    );
    const CLSID_DXC_OPTIMIZER: Guid = Guid(
        0xae2c_d79f,
        0xcc22,
        0x453f,
        [0x9b, 0x6b, 0xb1, 0x24, 0xe7, 0xa5, 0x20, 0x4c],
    );
    const IID_IDXC_OPTIMIZER: Guid = Guid(
        0x2574_0e2e,
        0x9cba,
        0x401b,
        [0x91, 0x19, 0x4f, 0xb4, 0x2f, 0x39, 0xf2, 0x70],
    );
    const CLSID_DXC_ASSEMBLER: Guid = Guid(
        0xd728_db68,
        0xf903,
        0x4f80,
        [0x94, 0xcd, 0xdc, 0xcf, 0x76, 0xec, 0x71, 0x51],
    );
    const IID_IDXC_ASSEMBLER: Guid = Guid(
        0x091f_7a26,
        0x1c1f,
        0x4948,
        [0x90, 0x4b, 0xe6, 0xe3, 0xa8, 0xa7, 0x71, 0xd5],
    );
    const CLSID_DXC_COMPILER: Guid = Guid(
        0x73e2_2d93,
        0xe6ce,
        0x47f3,
        [0xb5, 0xbf, 0xf0, 0x66, 0x4f, 0x39, 0xc1, 0xb0],
    );
    const IID_IDXC_COMPILER: Guid = Guid(
        0x8c21_0bf3,
        0x011f,
        0x4422,
        [0x8d, 0x70, 0x6f, 0x9a, 0xcb, 0x8d, 0xb6, 0x17],
    );

    const DXC_CP_UTF8: u32 = 65001;

    /// Receita "R" + dead-prototype and unused-global clean-up.
    const PASSES: &[&str] = &[
        "-simplifycfg",
        "-instcombine,NoSink=0",
        "-simplifycfg",
        "-correlated-propagation",
        "-gvn",
        "-sccp",
        "-bdce",
        "-adce",
        "-dse",
        "-simplifycfg",
        "-instcombine,NoSink=0",
        "-dce",
        "-loop-rotate",
        "-indvars",
        "-loop-deletion",
        "-instcombine,NoSink=0",
        "-simplifycfg",
        "-dce",
        "-strip-dead-prototypes",
        "-globaldce",
    ];

    fn pass_ptrs() -> &'static [*const u16] {
        static WIDE: OnceLock<Vec<Vec<u16>>> = OnceLock::new();
        static PTRS: OnceLock<Vec<usize>> = OnceLock::new();
        let wide = WIDE.get_or_init(|| {
            PASSES
                .iter()
                .map(|s| s.encode_utf16().chain([0]).collect())
                .collect()
        });
        let ptrs = PTRS.get_or_init(|| wide.iter().map(|v| v.as_ptr() as usize).collect());
        // SAFETY: `usize` has the same size and alignment as `*const u16`,
        // and the underlying `WIDE` strings live for `'static`.
        unsafe { std::slice::from_raw_parts(ptrs.as_ptr().cast(), ptrs.len()) }
    }

    unsafe fn method<F: Copy>(obj: Object, slot: usize) -> F {
        // SAFETY: the caller names a slot of the COM interface's vtable.
        unsafe { std::mem::transmute_copy(&*(*obj).add(slot)) }
    }

    struct ComObj(Object);

    impl ComObj {
        fn new(obj: Object) -> Option<Self> {
            (!obj.is_null()).then_some(Self(obj))
        }
    }

    impl Drop for ComObj {
        fn drop(&mut self) {
            if !self.0.is_null() {
                // SAFETY: slot 2 of every COM interface is `Release`.
                unsafe { method::<unsafe extern "system" fn(Object) -> u32>(self.0, 2)(self.0) };
            }
        }
    }

    fn default_dll_path() -> Option<PathBuf> {
        if let Some(p) = std::env::var_os("VICTORY_DXCOMPILER") {
            return Some(p.into());
        }
        let kits = PathBuf::from(r"C:\Program Files (x86)\Windows Kits\10\bin");
        let mut versions: Vec<PathBuf> = std::fs::read_dir(&kits)
            .ok()?
            .filter_map(Result::ok)
            .map(|e| e.path().join(r"x64\dxcompiler.dll"))
            .filter(|p| p.exists())
            .collect();
        versions.sort();
        versions.pop()
    }

    fn create_instance() -> Option<CreateInstance> {
        static CREATE: OnceLock<Option<usize>> = OnceLock::new();
        let addr = CREATE
            .get_or_init(|| {
                let name: Vec<u16> = default_dll_path()
                    .map_or_else(|| "dxcompiler.dll".into(), |p| p.into_os_string())
                    .to_string_lossy()
                    .encode_utf16()
                    .chain([0])
                    .collect();
                // SAFETY: plain Win32 DLL load, kept open for the process lifetime.
                unsafe {
                    let module = LoadLibraryW(name.as_ptr());
                    if module.is_null() {
                        return None;
                    }
                    GetProcAddress(module, c"DxcCreateInstance".as_ptr().cast()).map(|f| f as usize)
                }
            })
            .as_ref()
            .copied()?;
        // SAFETY: `addr` came from `GetProcAddress(_, "DxcCreateInstance")`.
        Some(unsafe { std::mem::transmute::<usize, CreateInstance>(addr) })
    }

    struct DxcCtx {
        utils: ComObj,
        optimizer: ComObj,
        assembler: ComObj,
        compiler: ComObj,
    }

    impl DxcCtx {
        fn init() -> Option<Self> {
            let create = create_instance()?;
            let make = |clsid: &Guid, iid: &Guid| -> Option<ComObj> {
                let mut out = std::ptr::null_mut();
                // SAFETY: `DxcCreateInstance` initializes `out` with an owning ref.
                let hr = unsafe { create(clsid, iid, &mut out) };
                (hr >= 0).then(|| ComObj::new(out.cast())).flatten()
            };
            Some(Self {
                utils: make(&CLSID_DXC_UTILS, &IID_IDXC_UTILS)?,
                optimizer: make(&CLSID_DXC_OPTIMIZER, &IID_IDXC_OPTIMIZER)?,
                assembler: make(&CLSID_DXC_ASSEMBLER, &IID_IDXC_ASSEMBLER)?,
                compiler: make(&CLSID_DXC_COMPILER, &IID_IDXC_COMPILER)?,
            })
        }

        fn blob_from_pinned(&self, data: &[u8], code_page: u32) -> Option<ComObj> {
            let mut out: Object = std::ptr::null_mut();
            // SAFETY: `IDxcUtils::CreateBlobFromPinned` is slot 4; `data` stays
            // live while the returned blob is used synchronously in this function.
            let hr = unsafe {
                let f: unsafe extern "system" fn(
                    Object,
                    *const c_void,
                    u32,
                    u32,
                    *mut Object,
                ) -> Hresult = method(self.utils.0, 4);
                f(
                    self.utils.0,
                    data.as_ptr().cast(),
                    u32::try_from(data.len()).ok()?,
                    code_page,
                    &mut out,
                )
            };
            (hr >= 0).then(|| ComObj::new(out)).flatten()
        }

        fn run_optimizer(&self, in_blob: &ComObj) -> Option<ComObj> {
            let passes = pass_ptrs();
            let mut out_mod: Object = std::ptr::null_mut();
            let mut out_txt: Object = std::ptr::null_mut();
            // SAFETY: `IDxcOptimizer::RunOptimizer` is slot 5.
            let hr = unsafe {
                let f: unsafe extern "system" fn(
                    Object,
                    Object,
                    *const *const u16,
                    u32,
                    *mut Object,
                    *mut Object,
                ) -> Hresult = method(self.optimizer.0, 5);
                f(
                    self.optimizer.0,
                    in_blob.0,
                    passes.as_ptr(),
                    passes.len() as u32,
                    &mut out_mod,
                    &mut out_txt,
                )
            };
            let _txt = ComObj::new(out_txt);
            (hr >= 0).then(|| ComObj::new(out_mod)).flatten()
        }

        fn assemble_to_container(&self, shader_blob: &ComObj) -> Option<ComObj> {
            let mut res: Object = std::ptr::null_mut();
            // SAFETY: `IDxcAssembler::AssembleToContainer` is slot 3.
            let hr = unsafe {
                let f: unsafe extern "system" fn(Object, Object, *mut Object) -> Hresult =
                    method(self.assembler.0, 3);
                f(self.assembler.0, shader_blob.0, &mut res)
            };
            let res = (hr >= 0).then(|| ComObj::new(res)).flatten()?;
            let mut status: Hresult = -1;
            // SAFETY: `IDxcOperationResult::GetStatus` is slot 3, `GetResult` is slot 4.
            unsafe {
                let get_status: unsafe extern "system" fn(Object, *mut Hresult) -> Hresult =
                    method(res.0, 3);
                if get_status(res.0, &mut status) < 0 || status < 0 {
                    return None;
                }
                let mut container: Object = std::ptr::null_mut();
                let get_result: unsafe extern "system" fn(Object, *mut Object) -> Hresult =
                    method(res.0, 4);
                if get_result(res.0, &mut container) < 0 {
                    return None;
                }
                ComObj::new(container)
            }
        }

        fn disassemble(&self, container_blob: &ComObj) -> Option<String> {
            let mut out: Object = std::ptr::null_mut();
            // SAFETY: `IDxcCompiler::Disassemble` is slot 5.
            let hr = unsafe {
                let f: unsafe extern "system" fn(Object, Object, *mut Object) -> Hresult =
                    method(self.compiler.0, 5);
                f(self.compiler.0, container_blob.0, &mut out)
            };
            let blob = (hr >= 0).then(|| ComObj::new(out)).flatten()?;
            let bytes = blob_bytes(&blob);
            let s = String::from_utf8_lossy(bytes)
                .trim_end_matches('\0')
                .to_string();
            Some(s)
        }
    }

    fn blob_bytes(blob: &ComObj) -> &[u8] {
        // SAFETY: `IDxcBlob::GetBufferPointer` is slot 3, `GetBufferSize` is slot 4.
        unsafe {
            let ptr_fn: unsafe extern "system" fn(Object) -> *const u8 = method(blob.0, 3);
            let len_fn: unsafe extern "system" fn(Object) -> usize = method(blob.0, 4);
            let len = len_fn(blob.0);
            if len == 0 {
                &[]
            } else {
                std::slice::from_raw_parts(ptr_fn(blob.0), len)
            }
        }
    }

    thread_local! {
        static CTX: RefCell<Option<DxcCtx>> = const { RefCell::new(None) };
    }

    pub(super) fn optimize(container: &[u8], flags: u64) -> Option<Vec<u8>> {
        CTX.with(|cell| {
            let mut slot = cell.borrow_mut();
            if slot.is_none() {
                *slot = DxcCtx::init();
            }
            let ctx = slot.as_ref()?;
            let in_blob = ctx.blob_from_pinned(container, 0)?;
            let module = ctx.run_optimizer(&in_blob)?;
            let mut assembled = ctx.assemble_to_container(&module)?;
            drop(module);
            drop(in_blob);

            if flags & super::super::shader::flags::INT64 != 0 {
                let ll = ctx.disassemble(&assembled)?;
                if !super::has_i64_in_main(&ll) {
                    let patched = super::clear_int64_flag_in_ll(&ll)?;
                    let ll_blob = ctx.blob_from_pinned(patched.as_bytes(), DXC_CP_UTF8)?;
                    assembled = ctx.assemble_to_container(&ll_blob)?;
                }
            }

            let mut out = blob_bytes(&assembled).to_vec();
            if out.len() < 20 || &out[..4] != b"DXBC" {
                return None;
            }
            let digest = super::super::container::hash(&out[20..]);
            out[4..20].copy_from_slice(&digest);
            Some(out)
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mode_parsing_handles_all_variants() {
        assert_eq!(parse_mode(None), Mode::Selective);
        assert_eq!(parse_mode(Some("1")), Mode::Selective);
        assert_eq!(parse_mode(Some("on")), Mode::Selective);
        assert_eq!(parse_mode(Some("selective")), Mode::Selective);
        assert_eq!(parse_mode(Some("0")), Mode::Off);
        assert_eq!(parse_mode(Some("off")), Mode::Off);
        assert_eq!(parse_mode(Some("ALL")), Mode::All);
    }

    #[test]
    fn selective_filter_boundaries() {
        assert!(!should_optimize_with(
            Mode::Off,
            CfgStats {
                blocks: 500,
                phis: 500,
                back_edges: 10
            }
        ));
        assert!(should_optimize_with(
            Mode::All,
            CfgStats {
                blocks: 1,
                phis: 0,
                back_edges: 0
            }
        ));
        assert!(should_optimize_with(
            Mode::Selective,
            CfgStats {
                blocks: 64,
                phis: 80,
                back_edges: 1
            }
        ));
        // Straight-line large shader (`47d8c225` shape): skipped.
        assert!(!should_optimize_with(
            Mode::Selective,
            CfgStats {
                blocks: 18,
                phis: 8,
                back_edges: 0
            }
        ));
        assert!(!should_optimize_with(
            Mode::Selective,
            CfgStats {
                blocks: 63,
                phis: 80,
                back_edges: 1
            }
        ));
        assert!(!should_optimize_with(
            Mode::Selective,
            CfgStats {
                blocks: 64,
                phis: 79,
                back_edges: 1
            }
        ));
    }

    #[test]
    fn detects_i64_only_in_main_code() {
        let dead_only = "\
target datalayout = \"e-m:e-p:32:32-i64:64\"
define void @main() {
  ; comment mentioning i64
  %i64_tmp = add i32 1, 2
  ret void
}
!11 = !{i32 0, i64 1048576}";
        assert!(!has_i64_in_main(dead_only));

        let real_i64 = "\
define void @main() {
  %x = zext i32 1 to i64
  ret void
}";
        assert!(has_i64_in_main(real_i64));
    }

    #[test]
    fn clears_int64_flag_in_entry_props() {
        let ll = "\
!dx.entryPoints = !{!7}
!0 = !{null, null, !1, null}
!7 = !{void ()* @main, !\"main\", null, !0, !8}
!8 = !{i32 0, i64 1075314704, i32 4, !9}
!9 = !{i32 32, i32 1, i32 1}";
        let patched = clear_int64_flag_in_ll(ll).unwrap();
        assert!(patched.contains("!8 = !{i32 0, i64 1074266128, i32 4, !9}"));
        assert!(clear_int64_flag_in_ll(&patched).is_none());
    }

    #[cfg(windows)]
    fn build_shader_with_dead_i64() -> Vec<u8> {
        use super::super::bitcode::{Attr, Bin, Cast, Term};
        use super::super::shader::{Shader, flags};
        use crate::dxbc::{Container, FourCC};

        let mut s = Shader::new(false);
        s.threads = Some([1, 1, 1]);
        s.flags |= flags::INT64;
        let b = s.entry;
        let i32t = s.t.i32;
        let i64t = s.m.int(64);
        let c0 = s.m.i32(0);
        let h = s.heap_handle(b, c0, false, false, (11 | (1 << 12), 0));
        let tid = s.op(b, "threadId.i32", Attr::ReadNone, i32t, 93, &[c0]);
        // Dead i64 shift chain that `-instcombine` folds to 32-bit ops.
        let wide = s.m.cast(b, Cast::ZExt, tid, i64t);
        let c8_64 = s.m.int_const(i64t, 8);
        let shl = s.m.bin(b, Bin::Shl, wide, c8_64);
        let c32_64 = s.m.int_const(i64t, 32);
        let shr = s.m.bin(b, Bin::LShr, shl, c32_64);
        let narrow = s.m.cast(b, Cast::Trunc, shr, i32t);
        let c2 = s.m.i32(2);
        let addr = s.m.bin(b, Bin::Shl, narrow, c2);
        let undef_i32 = s.m.undef(i32t);
        let mask1 = s.m.i8(1);
        let align4 = s.m.i32(4);
        let void_t = s.t.void;
        let _ = s.op(
            b,
            "rawBufferStore.i32",
            Attr::NoUnwind,
            void_t,
            140,
            &[h, addr, undef_i32, tid, undef_i32, undef_i32, undef_i32, mask1, align4],
        );
        s.m.terminate(b, Term::Ret);

        let container = s.finish();
        let parsed = Container::parse(&container).unwrap();
        assert!(parsed.part(FourCC::SFI0).is_some());
        container
    }

    #[cfg(windows)]
    #[test]
    fn optimizes_and_clears_dead_int64_then_validates() {
        use super::super::container;
        use super::super::shader::flags;
        use super::super::validator::Validator;
        use crate::dxbc::{Container, FourCC};

        let Ok(mut val) = Validator::load(Validator::default_path().as_deref()) else {
            return;
        };
        let orig = build_shader_with_dead_i64();
        let mut opt = optimize(&orig, flags::INT64).expect("dxcompiler optimization succeeded");
        assert_eq!(&opt[4..20], &container::hash(&opt[20..]));
        let c = Container::parse(&opt).unwrap();
        let sfi0 = u64::from_le_bytes(c.part(FourCC::SFI0).unwrap().data.try_into().unwrap());
        assert_eq!(sfi0 & 0x8000, 0, "INT64 feature bit cleared in SFI0");
        val.validate(&mut opt).expect("dxil.dll accepts optimized shader");
    }

    #[cfg(windows)]
    #[test]
    fn optimizes_concurrently_across_threads() {
        use super::super::shader::flags;
        use super::super::validator::Validator;

        if Validator::load(Validator::default_path().as_deref()).is_err() {
            return;
        }
        let orig = std::sync::Arc::new(build_shader_with_dead_i64());
        let handles: Vec<_> = (0..4)
            .map(|_| {
                let orig = orig.clone();
                std::thread::spawn(move || {
                    let mut opt = optimize(&orig, flags::INT64).unwrap();
                    let mut val = Validator::load(Validator::default_path().as_deref()).unwrap();
                    val.validate(&mut opt).unwrap();
                })
            })
            .collect();
        for h in handles {
            h.join().unwrap();
        }
    }
}
