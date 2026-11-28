//! What the log says about a host list whose `Close` failed (ERR-017 in
//! the RDNA1 notes): without the debug layer the call only answers
//! `E_FAIL`, and the run ends with no word of which list it was or what it
//! held. Every failure so far came right after new mesh pipelines were made
//! for a part of the world not seen before, never with the debug layer on.
//!
//! The report names the pipelines the list binds (kept for every list),
//! the memory of the process and of the card at that moment (a driver that
//! cannot grow the list's command memory is one explanation), and, with
//! `VICTORY_D3D12_DRED=1` in a diagnostics build, how many commands the
//! list noted and the last of them. It is text appended to the failure.

use super::HostList;

/// The most pipelines and commands the report names.
const MOST_PIPELINES: usize = 24;
const LAST_NOTES: usize = 150;

/// The report for `list`, whose `Close` just failed.
pub(super) fn report(list: &HostList) -> String {
    let mut out = String::new();
    {
        let pipelines = list.pipelines.lock().unwrap_or_else(|e| e.into_inner());
        out.push_str(&pipelines_text(pipelines.iter().map(String::as_str), pipelines.len()));
    }
    out.push_str(&memory_text(super::ram_sample(), super::host().and_then(|h| h.video_memory())));
    #[cfg(feature = "diagnostics")]
    {
        if super::dred_on() {
            let notes = list.notes.lock().unwrap_or_else(|e| e.into_inner());
            out.push_str(&notes_text(notes.iter().map(|n| n.0.as_str()), notes.len()));
        } else {
            out.push_str("; the list's commands were not noted (VICTORY_D3D12_DRED=1 notes them)");
        }
    }
    out
}

/// "; it binds N pipelines: a, b, …" with at most [`MOST_PIPELINES`].
fn pipelines_text<'a>(names: impl Iterator<Item = &'a str>, count: usize) -> String {
    if count == 0 {
        return "; it binds no pipeline".into();
    }
    let named: Vec<&str> = names.take(MOST_PIPELINES).collect();
    let more = count.saturating_sub(named.len());
    let tail = if more > 0 { format!(" and {more} more") } else { String::new() };
    format!("; it binds {count} pipelines: {}{tail}", named.join(", "))
}

/// The process's and the card's memory, in MB.
fn memory_text(ram: Option<(u64, u64, u64, u64, u64, u64)>, card: Option<[u64; 4]>) -> String {
    let mb = |b: u64| b >> 20;
    let mut out = match ram {
        Some((working, private, free, commit_left, _, _)) => format!(
            "; memory: {} MB private ({} MB in memory), the PC has {} MB free and {} MB left to commit",
            mb(private),
            mb(working),
            mb(free),
            mb(commit_left)
        ),
        None => "; memory: not known".into(),
    };
    if let Some([budget, used, shared_budget, shared_used]) = card {
        out.push_str(&format!(
            "; the card's memory: {} MB in use of a {} MB budget, the PC's shared with it {} of {} MB",
            mb(used),
            mb(budget),
            mb(shared_used),
            mb(shared_budget)
        ));
    }
    out
}

/// "; N commands noted, the last K: …" with at most [`LAST_NOTES`].
#[cfg_attr(not(any(test, feature = "diagnostics")), allow(dead_code))]
fn notes_text<'a>(notes: impl DoubleEndedIterator<Item = &'a str>, count: usize) -> String {
    let mut last: Vec<&str> = notes.rev().take(LAST_NOTES).collect();
    last.reverse();
    let shown: Vec<String> = last.iter().map(|n| n.chars().take(200).collect()).collect();
    format!("; {count} commands noted, the last {}: {}", shown.len(), shown.join(" | "))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pipelines_are_named_up_to_the_most() {
        assert_eq!(pipelines_text(std::iter::empty(), 0), "; it binds no pipeline");
        assert_eq!(pipelines_text(["a", "b"].into_iter(), 2), "; it binds 2 pipelines: a, b");
        let many: Vec<String> = (0..30).map(|i| format!("p{i}")).collect();
        let text = pipelines_text(many.iter().map(String::as_str), many.len());
        assert!(text.starts_with("; it binds 30 pipelines: p0, p1"), "{text}");
        assert!(text.ends_with("p23 and 6 more"), "{text}");
    }

    #[test]
    fn memory_is_given_in_megabytes() {
        let ram = Some((3 << 20, 5 << 20, 7 << 20, 11 << 20, 0, 0));
        let card = Some([4800 << 20, 5000 << 20, 7474 << 20, 6200 << 20]);
        assert_eq!(
            memory_text(ram, card),
            "; memory: 5 MB private (3 MB in memory), the PC has 7 MB free and 11 MB left to commit; \
             the card's memory: 5000 MB in use of a 4800 MB budget, the PC's shared with it 6200 of 7474 MB"
        );
        assert_eq!(memory_text(None, None), "; memory: not known");
    }

    #[test]
    fn the_last_notes_are_kept_in_order() {
        let small: Vec<String> = (0..40).map(|i| format!("n{i}")).collect();
        let small_text = notes_text(small.iter().map(String::as_str), small.len());
        assert!(small_text.starts_with("; 40 commands noted, the last 40: n0 | n1"), "{small_text}");
        assert!(small_text.ends_with("n38 | n39"), "{small_text}");

        let notes: Vec<String> = (0..160).map(|i| format!("n{i}")).collect();
        let text = notes_text(notes.iter().map(String::as_str), notes.len());
        assert!(text.starts_with("; 160 commands noted, the last 150: n10 | n11"), "{text}");
        assert!(text.ends_with("n158 | n159"), "{text}");
        assert_eq!(notes_text(std::iter::empty(), 0), "; 0 commands noted, the last 0: ");
    }
}
