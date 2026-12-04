//! Where the card's memory waits come from.
//!
//! Every buffer or texture made for the card is a `MakeResident` and,
//! mostly, a mapping the system's paging queue runs before the next
//! submission may ([`crate::host::resident`], [`crate::host::mapped`]); the
//! first run of the frame rings counted 377,000 and 244,000 of them and the
//! rings could account for few. Each is noted here against the place that
//! asked for the memory: the makers (`Host::upload_buffer`, `uav_buffer`
//! and the others) carry `#[track_caller]`, so the place is the one that
//! called them, a file and a line. [`lines`] says the biggest places, so the
//! count and the time of the waits add up by who made them.
//!
//! A leaf: it takes a lock of its own for a moment (about five hundred notes
//! a second) and nothing else.

use std::collections::HashMap;
use std::panic::Location;
use std::sync::Mutex;

/// Where the memory was asked for.
pub(crate) type Origin = &'static Location<'static>;

/// The wait that was noted.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Kind {
    /// `MakeResident`.
    Resident = 0,
    /// The mapping wait after it ([`crate::host::mapped`]).
    Mapped = 1,
}

/// Times and microseconds, for each [`Kind`].
type Site = [(u64, u64); 2];

static SITES: Mutex<Option<HashMap<(&'static str, u32), Site>>> = Mutex::new(None);

/// One wait of `kind` that took `us` microseconds, for the place `at`.
pub(crate) fn note(kind: Kind, at: Origin, us: u64) {
    let mut sites = SITES.lock().unwrap_or_else(|e| e.into_inner());
    let site = sites.get_or_insert_with(HashMap::new).entry((at.file(), at.line())).or_default();
    site[kind as usize].0 += 1;
    site[kind as usize].1 += us;
}

/// What a place waited since the start.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Line {
    pub(crate) place: String,
    pub(crate) resident: (u64, f64),
    pub(crate) mapped: (u64, f64),
}

/// The file's name without the crate's folders: `src/draw.rs` as `draw.rs`,
/// `src/host/place.rs` as `host/place.rs`.
fn short(file: &str) -> String {
    let file = file.replace('\\', "/");
    match file.rfind("/src/") {
        Some(i) => file[i + 5..].to_string(),
        None => file,
    }
}

/// The places that waited most since the start (by the time of both waits),
/// at most `most`, and what the others add up to as one last line. The total
/// of all is in the sum of the lines.
pub(crate) fn lines(most: usize) -> Vec<Line> {
    let guard = SITES.lock().unwrap_or_else(|e| e.into_inner());
    let Some(sites) = guard.as_ref() else {
        return Vec::new();
    };
    let ms = |us: u64| us as f64 / 1000.0;
    let mut all: Vec<Line> = sites
        .iter()
        .map(|(&(file, line), s)| Line {
            place: format!("{}:{line}", short(file)),
            resident: (s[0].0, ms(s[0].1)),
            mapped: (s[1].0, ms(s[1].1)),
        })
        .collect();
    drop(guard);
    all.sort_by(|a, b| (b.resident.1 + b.mapped.1).total_cmp(&(a.resident.1 + a.mapped.1)).then(a.place.cmp(&b.place)));
    if all.len() > most {
        let rest = all.split_off(most);
        let mut others = Line { place: format!("{} others", rest.len()), resident: (0, 0.0), mapped: (0, 0.0) };
        for r in rest {
            others.resident = (others.resident.0 + r.resident.0, others.resident.1 + r.resident.1);
            others.mapped = (others.mapped.0 + r.mapped.0, others.mapped.1 + r.mapped.1);
        }
        all.push(others);
    }
    all
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn waits_add_up_by_the_place_that_asked() {
        // (A place of this file: the test only reads its own.)
        let here = Location::caller();
        note(Kind::Resident, here, 400);
        note(Kind::Resident, here, 600);
        note(Kind::Mapped, here, 100);
        let me = format!("{}:{}", short(here.file()), here.line());
        let all = lines(usize::MAX);
        let mine = all.iter().find(|l| l.place == me).unwrap();
        assert_eq!(mine.resident, (2, 1.0));
        assert_eq!(mine.mapped, (1, 0.1));
    }

    #[test]
    fn crate_folders_are_cut_from_a_place() {
        assert_eq!(short("crates/victory-gpu/src/host/place.rs"), "host/place.rs");
        assert_eq!(short("D:\\a\\crates\\victory-gpu\\src\\draw.rs"), "draw.rs");
        assert_eq!(short("lib.rs"), "lib.rs");
    }
}
