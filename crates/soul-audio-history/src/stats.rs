//! Listening-statistics queries over the [`crate::History`] log: recently
//! played, the time-capsule date window, play counts, top tracks, and totals.

use alloc::collections::BTreeMap;
use alloc::vec::Vec;

use crate::History;
use crate::model::PlayEvent;

/// A half-open time window over `started_at` (Unix seconds).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TimeWindow {
    pub from: u64,
    pub to: u64,
}

impl TimeWindow {
    /// Every event.
    pub const ALL: TimeWindow = TimeWindow {
        from: 0,
        to: u64::MAX,
    };

    /// Whether `t` (Unix seconds) falls in `[from, to)`.
    #[must_use]
    pub fn contains(self, t: u64) -> bool {
        t >= self.from && t < self.to
    }
}

/// Listening totals in a window.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub struct Totals {
    pub plays: u32,
    pub listened_ms: u64,
    pub distinct_tracks: u32,
}

/// Days-since-1970 to (year, month, day). Howard Hinnant's civil-from-days
/// algorithm: pure integer math, no_std, leap-correct for all years.
fn civil_from_days(z: i64) -> (i64, u8, u8) {
    let z = z + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = z - era * 146_097; // [0, 146096]
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365; // [0, 399]
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100); // [0, 365]
    let mp = (5 * doy + 2) / 153; // [0, 11]
    let d = (doy - (153 * mp + 2) / 5 + 1) as u8; // [1, 31]
    let m = if mp < 10 { mp + 3 } else { mp - 9 } as u8; // [1, 12]
    let y = yoe + era * 400 + i64::from(m <= 2);
    (y, m, d)
}

/// The (month, day) of a Unix-seconds timestamp (UTC).
fn month_day(started_at: u64) -> (u8, u8) {
    let (_, m, d) = civil_from_days((started_at / 86_400) as i64);
    (m, d)
}

/// A year-agnostic ordinal for a (month, day), non-leap basis. Feb 29 folds
/// onto the Feb 28/Mar 1 boundary, which is immaterial for a time-capsule.
fn day_of_year(month: u8, day: u8) -> u16 {
    const CUM: [u16; 12] = [0, 31, 59, 90, 120, 151, 181, 212, 243, 273, 304, 334];
    CUM[(month.clamp(1, 12) - 1) as usize] + u16::from(day)
}

/// Circular distance on a 365-day ring.
fn circular_distance(a: u16, b: u16) -> u16 {
    let d = (i32::from(a) - i32::from(b)).unsigned_abs() as u16 % 365;
    d.min(365 - d)
}

impl History {
    /// The most recently played tracks, newest-first, with runs of the same
    /// track collapsed to one entry (A, A, B becomes A, B). At most `limit`.
    #[must_use]
    pub fn recently_played(&self, limit: usize) -> Vec<&PlayEvent> {
        let mut out = Vec::new();
        if limit == 0 {
            return out;
        }
        let mut last = None;
        for ev in self.events().iter().rev() {
            if last == Some(ev.track) {
                continue;
            }
            last = Some(ev.track);
            out.push(ev);
            if out.len() == limit {
                break;
            }
        }
        out
    }

    /// The Time Capsule query: events whose (month, day) is within
    /// `window_days` of the given date, across all years, newest-first. The
    /// caller derives (month, day) from today and picks which prior year(s) to
    /// show. Events with an unknown timestamp (`started_at == 0`) never match.
    #[must_use]
    pub fn played_around(&self, month: u8, day: u8, window_days: u8) -> Vec<&PlayEvent> {
        let target = day_of_year(month, day);
        let mut out: Vec<&PlayEvent> = self
            .events()
            .iter()
            .filter(|e| e.started_at != 0)
            .filter(|e| {
                let (m, d) = month_day(e.started_at);
                circular_distance(day_of_year(m, d), target) <= u16::from(window_days)
            })
            .collect();
        out.sort_by(|a, b| b.started_at.cmp(&a.started_at));
        out
    }

    /// Lifetime play count for a track (O(1), from the aggregate). Skips excluded.
    #[must_use]
    pub fn play_count(&self, track: &soul_audio_catalog::TrackRef) -> u32 {
        self.stat(track).map_or(0, |s| s.play_count)
    }

    /// Tracks ranked by play count within `window`, descending, at most `limit`.
    /// Skips are not counted. Ties break by the track's ref for a stable order.
    #[must_use]
    pub fn top_tracks(
        &self,
        window: TimeWindow,
        limit: usize,
    ) -> Vec<(soul_audio_catalog::TrackRef, u32)> {
        let mut counts: BTreeMap<soul_audio_catalog::TrackRef, u32> = BTreeMap::new();
        for e in self.events() {
            if window.contains(e.started_at) && !e.flags.skipped() {
                *counts.entry(e.track).or_default() += 1;
            }
        }
        let mut ranked: Vec<(soul_audio_catalog::TrackRef, u32)> = counts.into_iter().collect();
        ranked.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(&b.0)));
        ranked.truncate(limit);
        ranked
    }

    /// Listening totals in `window`: qualified plays, listened milliseconds,
    /// and distinct tracks. Skips are excluded.
    #[must_use]
    pub fn totals(&self, window: TimeWindow) -> Totals {
        let mut distinct: BTreeMap<soul_audio_catalog::TrackRef, ()> = BTreeMap::new();
        let mut t = Totals::default();
        for e in self.events() {
            if window.contains(e.started_at) && !e.flags.skipped() {
                t.plays += 1;
                t.listened_ms += u64::from(e.ms_played);
                distinct.insert(e.track, ());
            }
        }
        t.distinct_tracks = distinct.len() as u32;
        t
    }

    /// Skips as a fraction of all recorded events in `window` (`0.0` when the
    /// window is empty, never NaN).
    #[must_use]
    pub fn skip_rate(&self, window: TimeWindow) -> f32 {
        let (mut skips, mut total) = (0u32, 0u32);
        for e in self.events() {
            if window.contains(e.started_at) {
                total += 1;
                if e.flags.skipped() {
                    skips += 1;
                }
            }
        }
        if total == 0 {
            0.0
        } else {
            skips as f32 / total as f32
        }
    }

    /// Every event whose `started_at` falls in `window`, oldest-first. The
    /// windowing primitive the `Library` facade groups over to roll track
    /// plays up to artist, album, or genre.
    pub fn events_in(&self, window: TimeWindow) -> impl Iterator<Item = &PlayEvent> {
        self.events()
            .iter()
            .filter(move |e| window.contains(e.started_at))
    }
}

#[cfg(test)]
mod tests {
    use crate::{History, PlayEvent, PlayFlags, TimeWindow, Totals, TrackRef};
    use alloc::vec;

    fn tref(uid: u32) -> TrackRef {
        TrackRef { source_uid: 1, uid }
    }
    fn play(uid: u32, at: u64, ms: u32, flags: u8) -> PlayEvent {
        PlayEvent {
            track: tref(uid),
            started_at: at,
            ms_played: ms,
            flags: PlayFlags(flags),
            audio_key: None,
        }
    }
    // 2021-06-15 12:00:00 UTC = 1_623_758_400.
    const JUN15_2021: u64 = 1_623_758_400;
    const DAY: u64 = 86_400;

    #[test]
    fn recently_played_is_newest_first_with_consecutive_dupes_collapsed() {
        let h = History::from_events(vec![
            play(1, 100, 1000, 0),
            play(2, 200, 1000, 0),
            play(2, 300, 1000, 0), // consecutive dup of track 2
            play(3, 400, 1000, 0),
            play(1, 500, 1000, 0), // non-consecutive repeat of track 1: kept
        ]);
        let got: alloc::vec::Vec<u32> = h.recently_played(10).iter().map(|e| e.track.uid).collect();
        assert_eq!(got, vec![1, 3, 2, 1]);
        // Respects the limit.
        let got2: alloc::vec::Vec<u32> = h.recently_played(2).iter().map(|e| e.track.uid).collect();
        assert_eq!(got2, vec![1, 3]);
        assert!(h.recently_played(0).is_empty());
    }

    #[test]
    fn played_around_selects_the_same_calendar_day_across_years() {
        let h = History::from_events(vec![
            play(1, JUN15_2021, 1000, 0),             // on the day
            play(2, JUN15_2021 + 2 * DAY, 1000, 0),   // +2 days: inside a 3-day window
            play(3, JUN15_2021 + 10 * DAY, 1000, 0),  // +10 days: outside
            play(4, JUN15_2021 - 365 * DAY, 1000, 0), // ~a year earlier, same date-ish
        ]);
        let got: alloc::vec::Vec<u32> = h
            .played_around(6, 15, 3)
            .iter()
            .map(|e| e.track.uid)
            .collect();
        // Newest-first; tracks 1 and 2 are within +/-3 days of Jun 15.
        assert!(got.contains(&1));
        assert!(got.contains(&2));
        assert!(!got.contains(&3));
        // Events with started_at == 0 (unknown) are never matched.
        let h2 = History::from_events(vec![play(9, 0, 1000, 0)]);
        assert!(h2.played_around(1, 1, 5).is_empty());
    }

    #[test]
    fn play_count_comes_from_the_aggregate() {
        let h = History::from_events(vec![
            play(1, 100, 1000, 0),
            play(1, 200, 1000, 0),
            play(1, 300, 1000, PlayFlags::SKIPPED), // a skip: not a play
            play(2, 400, 1000, 0),
        ]);
        assert_eq!(h.play_count(&tref(1)), 2);
        assert_eq!(h.play_count(&tref(2)), 1);
        assert_eq!(h.play_count(&tref(42)), 0);
    }

    #[test]
    fn top_tracks_ranks_plays_in_a_window() {
        let h = History::from_events(vec![
            play(1, 100, 1000, 0),
            play(2, 150, 1000, 0),
            play(1, 200, 1000, 0),
            play(1, 900, 1000, 0),                  // outside the window below
            play(2, 180, 1000, PlayFlags::SKIPPED), // a skip: not counted
        ]);
        let w = TimeWindow { from: 0, to: 500 };
        let top = h.top_tracks(w, 10);
        assert_eq!(top, vec![(tref(1), 2), (tref(2), 1)]);
        // Limit.
        assert_eq!(h.top_tracks(w, 1), vec![(tref(1), 2)]);
    }

    #[test]
    fn totals_and_skip_rate_over_a_window() {
        let h = History::from_events(vec![
            play(1, 100, 180_000, 0),
            play(2, 200, 90_000, 0),
            play(1, 300, 60_000, PlayFlags::SKIPPED),
        ]);
        let t = h.totals(TimeWindow::ALL);
        assert_eq!(t.plays, 2);
        assert_eq!(t.listened_ms, 180_000 + 90_000);
        assert_eq!(t.distinct_tracks, 2);
        // 1 skip out of 3 recorded events.
        assert!((h.skip_rate(TimeWindow::ALL) - 1.0 / 3.0).abs() < 1e-6);
        // Empty window: zero, no NaN.
        let empty = TimeWindow {
            from: 10_000,
            to: 20_000,
        };
        assert_eq!(h.totals(empty), Totals::default());
        assert_eq!(h.skip_rate(empty), 0.0);
    }

    #[test]
    fn events_in_filters_by_window() {
        let h = History::from_events(vec![
            play(1, 100, 1000, 0),
            play(2, 600, 1000, 0),
            play(3, 900, 1000, 0),
        ]);
        let got: alloc::vec::Vec<u32> = h
            .events_in(TimeWindow { from: 0, to: 700 })
            .map(|e| e.track.uid)
            .collect();
        assert_eq!(got, vec![1, 2]);
        assert_eq!(h.events_in(TimeWindow::ALL).count(), 3);
    }
}
