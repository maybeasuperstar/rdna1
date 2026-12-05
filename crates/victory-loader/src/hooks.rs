//! Function hooks of the title's, installed from a table kept beside the
//! run, not in the repository (`VICTORY_HOOKS_FILE=<file>`; nothing is
//! installed without it).
//!
//! The functions are named by us (`place`, `release`, ...) and found by a
//! table the user keeps outside the repository, since where a function lies
//! and what its first bytes are is the title's, not ours (`docs/asset-policy.md`
//! allows what the repository would hold; the table is stricter, as
//! `VICTORY_WRITE_SITES` is). One line each:
//!
//! ```text
//! # comments and blank lines are left out
//! build <blake3 of the original executable, hexadecimal; 16 digits or more>
//! hook <name> <rva, hexadecimal> <the function's first bytes, hexadecimal> [rip <offset> <offset>..]
//! global <name> <rva, hexadecimal>
//! ```
//!
//! A `global` is a variable of the title's that a hook reads (its address is
//! `base + rva`, given in the [`Report`]). The `build` line gates the table: with another build, or none, nothing is
//! installed. The first bytes are those the detour displaces (whole
//! instructions, five or more; the offsets after `rip` say where a
//! RIP-relative displacement lies in them, [`crate::detour::detour`]).
//! Everything is checked before anything is written: if the bytes of one
//! hook asked for are not those of the image, none is installed.
//!
//! Hooks go in before the title runs (the write over a function's first
//! bytes is not atomic).

use std::path::Path;
use std::sync::atomic::AtomicUsize;

use crate::detour::{DetourError, MAX_DISPLACED, detour};

/// One line of the table.
#[derive(Debug, PartialEq, Eq)]
pub struct Spec {
    pub name: String,
    pub rva: usize,
    pub displaced: Vec<u8>,
    pub rip_relative: Vec<usize>,
}

/// A table: the build it is for and its hooks, and how many lines were not understood.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Table {
    pub build: Option<String>,
    pub hooks: Vec<Spec>,
    pub globals: Vec<(String, usize)>,
    pub bad: usize,
}

fn hex_bytes(text: &str) -> Option<Vec<u8>> {
    if text.is_empty() || !text.len().is_multiple_of(2) || !text.is_ascii() {
        return None;
    }
    (0..text.len()).step_by(2).map(|i| u8::from_str_radix(&text[i..i + 2], 16).ok()).collect()
}

/// Reads the table's lines.
pub fn parse(text: &str) -> Table {
    let mut table = Table::default();
    for line in text.lines() {
        let line = line.split('#').next().unwrap_or("").trim();
        if line.is_empty() {
            continue;
        }
        let mut words = line.split_whitespace();
        let ok = match words.next() {
            Some("build") => match words.next() {
                Some(hash) if hash.len() >= 16 && hash.chars().all(|c| c.is_ascii_hexdigit()) && words.next().is_none() => {
                    table.build = Some(hash.to_ascii_lowercase());
                    true
                }
                _ => false,
            },
            Some("hook") => hook_line(&mut table, words),
            Some("global") => match (words.next(), words.next().map(|r| usize::from_str_radix(r.trim_start_matches("0x"), 16)), words.next()) {
                (Some(name), Some(Ok(rva)), None) => {
                    table.globals.push((name.to_string(), rva));
                    true
                }
                _ => false,
            },
            _ => false,
        };
        if !ok {
            table.bad += 1;
        }
    }
    table
}

fn hook_line<'a>(table: &mut Table, mut words: impl Iterator<Item = &'a str>) -> bool {
    let (Some(name), Some(rva), Some(bytes)) = (words.next(), words.next(), words.next()) else {
        return false;
    };
    let rva = rva.trim_start_matches("0x");
    let (Ok(rva), Some(displaced)) = (usize::from_str_radix(rva, 16), hex_bytes(bytes)) else {
        return false;
    };
    if !(5..=MAX_DISPLACED).contains(&displaced.len()) {
        return false;
    }
    let mut rip_relative = Vec::new();
    match words.next() {
        None => {}
        Some("rip") => {
            for word in words {
                match word.parse::<usize>() {
                    Ok(at) if at + 4 <= displaced.len() => rip_relative.push(at),
                    _ => return false,
                }
            }
        }
        Some(_) => return false,
    }
    table.hooks.push(Spec { name: name.to_string(), rva, displaced, rip_relative });
    true
}

/// A function of the title's that we have a hook for: its name in the table,
/// the hook (which has the function's signature) and where the way to the
/// function as it was is stored.
pub struct Known {
    pub name: &'static str,
    pub hook: usize,
    pub original: &'static AtomicUsize,
}

#[derive(Debug, PartialEq, Eq)]
pub enum Outcome {
    Installed,
    /// The table has no line for it.
    NotInTable,
    /// Refused, nothing written (another build's bytes, the image's end, ...).
    Refused(String),
    /// Not asked for: another hook of the table was refused, or the table is not for this build.
    Skipped,
}

#[derive(Debug, Default)]
pub struct Report {
    pub outcomes: Vec<(&'static str, Outcome)>,
    /// The table's hooks no code of ours knows.
    pub unknown: Vec<String>,
    /// The table's globals (name, address in the image at `base`), if it is for this build.
    pub globals: Vec<(String, usize)>,
    /// Lines of the table that were not understood.
    pub bad: usize,
    /// Whether the table is for this build.
    pub for_this_build: bool,
}

impl Report {
    /// Whether every hook asked for is in place.
    pub fn all_installed(&self) -> bool {
        !self.outcomes.is_empty() && self.outcomes.iter().all(|(_, o)| *o == Outcome::Installed)
    }

    /// Whether the named hook is in place.
    pub fn installed(&self, name: &str) -> bool {
        self.outcomes.iter().any(|(n, o)| *n == name && *o == Outcome::Installed)
    }
}

/// Installs the hooks of `text` that `known` has code for, in the image at
/// `base` (`size` bytes), if the table is for `build` (the blake3 of the
/// original executable, in hexadecimal). Checks every hook before it writes
/// one.
///
/// # Safety
/// The image stays mapped, nothing of it has run yet, and each `Known`'s
/// hook has the signature of the function it stands in for
/// ([`crate::detour::detour`]).
pub unsafe fn apply(text: &str, build: &str, base: usize, size: usize, known: &[Known]) -> Report {
    let table = parse(text);
    let mut report = Report { bad: table.bad, ..Report::default() };
    report.unknown = table.hooks.iter().filter(|h| !known.iter().any(|k| k.name == h.name)).map(|h| h.name.clone()).collect();
    let build = build.to_ascii_lowercase();
    report.for_this_build = table.build.as_deref().is_some_and(|b| build.starts_with(b));
    if report.for_this_build {
        report.globals = table.globals.iter().map(|(name, rva)| (name.clone(), base + rva)).collect();
    }
    let mut chosen: Vec<(&Known, &Spec)> = Vec::new();
    for k in known {
        let outcome = match table.hooks.iter().find(|h| h.name == k.name) {
            None => Outcome::NotInTable,
            Some(_) if !report.for_this_build => Outcome::Skipped,
            Some(spec) => match check(spec, base, size) {
                Ok(()) => {
                    chosen.push((k, spec));
                    Outcome::Skipped
                }
                Err(e) => Outcome::Refused(e.to_string()),
            },
        };
        report.outcomes.push((k.name, outcome));
    }
    // One refused: none is installed.
    if report.outcomes.iter().any(|(_, o)| matches!(o, Outcome::Refused(_))) {
        return report;
    }
    for (k, spec) in chosen {
        // SAFETY: by the caller; the bytes were compared above.
        let outcome = match unsafe { detour(base + spec.rva, &spec.displaced, &spec.rip_relative, k.hook, k.original) } {
            Ok(()) => Outcome::Installed,
            Err(e) => Outcome::Refused(e.to_string()),
        };
        if let Some(slot) = report.outcomes.iter_mut().find(|(n, _)| *n == k.name) {
            slot.1 = outcome;
        }
    }
    report
}

/// Whether the image holds `spec`'s bytes where it says.
fn check(spec: &Spec, base: usize, size: usize) -> Result<(), DetourError> {
    let at = base + spec.rva;
    if spec.rva.checked_add(spec.displaced.len()).is_none_or(|end| end > size) {
        return Err(DetourError::OtherCode(at));
    }
    // SAFETY: inside the image, mapped, by the line above.
    if unsafe { std::slice::from_raw_parts(at as *const u8, spec.displaced.len()) } != spec.displaced {
        return Err(DetourError::OtherCode(at));
    }
    Ok(())
}

/// [`apply`] with the file `VICTORY_HOOKS_FILE` names; `None` without it.
///
/// # Safety
/// As [`apply`].
pub unsafe fn apply_asked(build: &str, base: usize, size: usize, known: &[Known]) -> Option<Report> {
    let file = std::env::var_os("VICTORY_HOOKS_FILE")?;
    let Ok(text) = std::fs::read_to_string(Path::new(&file)) else {
        tracing::warn!("VICTORY_HOOKS_FILE names a file that cannot be read: no hook of the title's installed");
        return None;
    };
    // SAFETY: by the caller.
    let report = unsafe { apply(&text, build, base, size, known) };
    if !report.for_this_build {
        tracing::warn!("VICTORY_HOOKS_FILE is not for this build (its `build` line): no hook of the title's installed");
    }
    for (name, outcome) in &report.outcomes {
        match outcome {
            Outcome::Installed => tracing::info!(hook = name, "hook of the title's installed (VICTORY_HOOKS_FILE)"),
            Outcome::NotInTable => tracing::info!(hook = name, "hook of the title's: no line for it in the table"),
            Outcome::Refused(why) => tracing::warn!(hook = name, why, "hook of the title's refused, none installed (VICTORY_HOOKS_FILE)"),
            Outcome::Skipped => tracing::info!(hook = name, "hook of the title's not installed (VICTORY_HOOKS_FILE)"),
        }
    }
    if !report.unknown.is_empty() || report.bad > 0 {
        tracing::warn!(unknown = ?report.unknown, lines_not_understood = report.bad, "VICTORY_HOOKS_FILE has lines nothing used");
    }
    Some(report)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::Ordering;
    use windows_sys::Win32::System::Memory::{MEM_COMMIT, MEM_RESERVE, PAGE_EXECUTE_READWRITE, VirtualAlloc};

    static ORIGINAL_A: AtomicUsize = AtomicUsize::new(0);
    static ORIGINAL_B: AtomicUsize = AtomicUsize::new(0);

    extern "system" fn hook_a(_: u64) -> u64 {
        77
    }
    extern "system" fn hook_b(_: u64) -> u64 {
        88
    }

    #[test]
    fn the_table_is_read_line_by_line() {
        let table = parse(
            "# for one build\nbuild ABCDEF0123456789ab\nhook place 0x50f0 4157415641 rip\nhook place2 50f1 48 8d 05\nhook one 10 b805000000c3 rip 1\nglobal window_a 9e0\nglobal x\n\nhook x 1\nnonsense\nbuild short\n",
        );
        assert_eq!(table.build.as_deref(), Some("abcdef0123456789ab"));
        assert_eq!(table.hooks.len(), 2);
        assert_eq!(table.globals, vec![("window_a".to_string(), 0x9e0)]);
        assert_eq!(table.hooks[0], Spec { name: "place".into(), rva: 0x50f0, displaced: vec![0x41, 0x57, 0x41, 0x56, 0x41], rip_relative: vec![] });
        assert_eq!(table.hooks[1].rip_relative, vec![1]);
        // `hook place2 50f1 48 8d 05` (too short, and words), `global x`, `hook x 1`, `nonsense`, a short build.
        assert_eq!(table.bad, 5);
    }

    fn functions() -> (usize, usize) {
        // SAFETY: fresh memory for code, written before it runs.
        let page = unsafe { VirtualAlloc(std::ptr::null(), 0x10000, MEM_COMMIT | MEM_RESERVE, PAGE_EXECUTE_READWRITE) } as usize;
        assert_ne!(page, 0);
        // mov eax, 5; ret (padded to 8 bytes), at 0 and at 0x40.
        for at in [0, 0x40] {
            let code = [0xb8, 5, 0, 0, 0, 0xc3, 0xcc, 0xcc];
            // SAFETY: inside the page.
            unsafe { std::ptr::copy_nonoverlapping(code.as_ptr(), (page + at) as *mut u8, code.len()) };
        }
        (page, 0x10000)
    }

    fn known() -> [Known; 2] {
        [
            Known { name: "alpha", hook: hook_a as *const () as usize, original: &ORIGINAL_A },
            Known { name: "beta", hook: hook_b as *const () as usize, original: &ORIGINAL_B },
        ]
    }

    #[test]
    fn what_is_in_the_table_and_the_image_is_installed() {
        let (base, size) = functions();
        let table = "build 00112233445566778899\nhook alpha 0 b805000000\nhook beta 40 b805000000\nhook gamma 80 b805000000\n";
        // SAFETY: the test's own code.
        let report = unsafe { apply(table, "00112233445566778899aabbccdd", base, size, &known()) };
        assert!(report.all_installed(), "{report:?}");
        assert_eq!(report.unknown, vec!["gamma".to_string()]);
        assert!(report.globals.is_empty());
        let (other, other_size) = functions();
        let report = unsafe { apply("build 00112233445566778899\nglobal w 10\n", "00112233445566778899", other, other_size, &known()) };
        assert_eq!(report.globals, vec![("w".to_string(), other + 0x10)]);
        let report = unsafe { apply("build ffffffffffffffffffff\nglobal w 10\n", "00112233445566778899", other, other_size, &known()) };
        assert!(report.globals.is_empty());
        let run = |at: usize| unsafe { std::mem::transmute::<usize, unsafe extern "system" fn(u64) -> u64>(base + at)(0) };
        assert_eq!((run(0), run(0x40)), (77, 88));
        let original = unsafe { std::mem::transmute::<usize, unsafe extern "system" fn(u64) -> u64>(ORIGINAL_A.load(Ordering::Acquire)) };
        assert_eq!(unsafe { original(0) } & 0xff, 5, "the function as it was");
    }

    #[test]
    fn a_table_for_another_build_installs_nothing() {
        let (base, size) = functions();
        let table = "build ffffffffffffffffffff\nhook alpha 0 b805000000\n";
        // SAFETY: the test's own code.
        let report = unsafe { apply(table, "00112233445566778899", base, size, &known()) };
        assert!(!report.for_this_build && !report.installed("alpha"));
        // SAFETY: the test's code.
        assert_eq!(unsafe { std::slice::from_raw_parts(base as *const u8, 5) }, [0xb8, 5, 0, 0, 0]);
        // Nor with no build line.
        let report = unsafe { apply("hook alpha 0 b805000000\n", "00112233445566778899", base, size, &known()) };
        assert!(!report.for_this_build && !report.installed("alpha"));
    }

    #[test]
    fn one_refused_leaves_all_as_they_were() {
        let (base, size) = functions();
        // beta's bytes are not the image's.
        let table = "build 00112233445566778899\nhook alpha 0 b805000000\nhook beta 40 b806000000\n";
        // SAFETY: the test's own code.
        let report = unsafe { apply(table, "00112233445566778899", base, size, &known()) };
        assert!(matches!(report.outcomes[1].1, Outcome::Refused(_)), "{report:?}");
        assert!(!report.installed("alpha"));
        assert_eq!(unsafe { std::slice::from_raw_parts(base as *const u8, 5) }, [0xb8, 5, 0, 0, 0]);
        // And past the image's end.
        let report = unsafe { apply("build 00112233445566778899\nhook alpha ffff b805000000\n", "00112233445566778899", base, size, &known()) };
        assert!(matches!(report.outcomes[0].1, Outcome::Refused(_)));
    }
}
