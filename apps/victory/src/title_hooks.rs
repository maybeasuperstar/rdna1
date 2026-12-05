//! Hooks on functions of the title's (`VICTORY_HOOKS_FILE=<file>`; none
//! without it). Where a function lies and what its first bytes are is the
//! title's, so the table of them stays beside the run, not in the repository
//! (`victory_loader::hooks`): this file names the functions and holds the
//! hooks that stand in for them. With no file nothing here runs, and with no
//! hook listed below the file's lines are left unused.

use victory_loader::hooks::{Known, Report, apply_asked};

/// The functions we have a hook for.
fn known() -> Vec<Known> {
    Vec::new()
}

/// Installs the hooks the table at `VICTORY_HOOKS_FILE` names, in the image at
/// `base` (`size` bytes) of the build with the blake3 `build`; before the
/// title runs.
///
/// # Safety
/// The image stays mapped and nothing of it has run yet.
pub(crate) unsafe fn install(build: &str, base: usize, size: usize) -> Option<Report> {
    // SAFETY: by the caller; each hook of `known` has its function's signature.
    let report = unsafe { apply_asked(build, base, size, &known()) }?;
    println!(
        "title hooks    {} of {} installed (VICTORY_HOOKS_FILE){}",
        report.outcomes.iter().filter(|(_, o)| *o == victory_loader::hooks::Outcome::Installed).count(),
        report.outcomes.len(),
        if report.for_this_build { "" } else { "; the table is not for this build" }
    );
    Some(report)
}
