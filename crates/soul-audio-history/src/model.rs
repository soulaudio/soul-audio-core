//! The append-only play-event log and its derived per-track aggregate.
//!
//! [`History`] owns the log ([`PlayEvent`]s, time-ordered as recorded) plus an
//! in-memory [`TrackStat`] index rebuilt from the log on load. Only the log is
//! meant to be persisted (via [`crate::codec`]); the index is always derived,
//! so it can never drift from the log.

use alloc::collections::BTreeMap;
use alloc::vec::Vec;
use soul_audio_catalog::TrackRef;

/// One recorded play. Narrow by design: no artist/title strings, resolve via
/// the catalog at read time. `started_at` is Unix seconds (caller-supplied,
/// `0` = unknown); `ms_played` is how long the track was actually heard.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct PlayEvent {
    pub track: TrackRef,
    pub started_at: u64,
    pub ms_played: u32,
    pub flags: PlayFlags,
    #[cfg_attr(
        feature = "serde",
        serde(default, skip_serializing_if = "Option::is_none")
    )]
    pub audio_key: Option<u64>,
}

/// One-byte flags on a play.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct PlayFlags(pub u8);

impl PlayFlags {
    /// The track reached its end (vs. the user moved on).
    pub const COMPLETED: u8 = 0b0000_0001;
    /// Left before the scrobble threshold: a skip, not a qualified play.
    pub const SKIPPED: u8 = 0b0000_0010;
    /// An explicit user pick (vs. autoplay / shuffle).
    pub const CHOSEN_BY_USER: u8 = 0b0000_0100;

    #[must_use]
    pub const fn completed(self) -> bool {
        self.0 & Self::COMPLETED != 0
    }
    #[must_use]
    pub const fn skipped(self) -> bool {
        self.0 & Self::SKIPPED != 0
    }
    #[must_use]
    pub const fn chosen_by_user(self) -> bool {
        self.0 & Self::CHOSEN_BY_USER != 0
    }
}

/// Per-track aggregate projection: the classic play-count / first / last /
/// skip fields, derived from the log so they are O(1) to read.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct TrackStat {
    pub play_count: u32,
    pub skip_count: u32,
    pub first_played: u64,
    pub last_played: u64,
    pub total_ms: u64,
}

/// The play-event log plus its derived aggregate index.
#[derive(Clone, Debug, Default)]
pub struct History {
    events: Vec<PlayEvent>,
    index: BTreeMap<TrackRef, TrackStat>,
}

impl History {
    /// An empty history.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Load from a time-ordered event log, rebuilding the aggregate index.
    #[must_use]
    pub fn from_events(events: Vec<PlayEvent>) -> Self {
        let mut h = Self::default();
        for ev in events {
            h.record(ev);
        }
        h
    }

    /// Append a qualified play (or a skip, flagged [`PlayFlags::SKIPPED`]) and
    /// fold it into the aggregate. The caller decides a play qualified via
    /// [`crate::scrobble::qualifies`] before calling this.
    pub fn record(&mut self, event: PlayEvent) {
        let s = self.index.entry(event.track).or_default();
        if event.flags.skipped() {
            s.skip_count += 1;
        } else {
            s.play_count += 1;
        }
        if s.first_played == 0 || (event.started_at != 0 && event.started_at < s.first_played) {
            s.first_played = event.started_at;
        }
        if event.started_at > s.last_played {
            s.last_played = event.started_at;
        }
        s.total_ms += u64::from(event.ms_played);
        self.events.push(event);
    }

    /// The raw log, oldest-first.
    #[must_use]
    pub fn events(&self) -> &[PlayEvent] {
        &self.events
    }

    #[must_use]
    pub fn len(&self) -> usize {
        self.events.len()
    }

    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.events.is_empty()
    }

    /// The aggregate for one track, if it has ever been recorded.
    #[must_use]
    pub fn stat(&self, track: &TrackRef) -> Option<&TrackStat> {
        self.index.get(track)
    }

    /// Drop events older than `cutoff` (Unix seconds) and rebuild the index.
    /// Events whose timestamp is unknown (`started_at == 0`, e.g. a clockless
    /// DAP) are kept regardless of `cutoff`. For a storage-bounded device; the
    /// default is to keep everything. Returns the number of events dropped.
    pub fn prune_before(&mut self, cutoff: u64) -> usize {
        let before = self.events.len();
        self.events
            .retain(|e| e.started_at == 0 || e.started_at >= cutoff);
        self.index.clear();
        let kept = core::mem::take(&mut self.events);
        for ev in kept {
            self.record(ev);
        }
        before - self.events.len()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use alloc::vec;

    fn tref(uid: u32) -> TrackRef {
        TrackRef {
            source_uid: 0x00ab_cdef_0123_4567,
            uid,
        }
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

    #[test]
    fn record_appends_and_updates_the_aggregate() {
        let mut h = History::new();
        h.record(play(1, 1000, 180_000, PlayFlags::COMPLETED));
        h.record(play(1, 2000, 60_000, PlayFlags::SKIPPED));
        h.record(play(1, 3000, 200_000, PlayFlags::COMPLETED));
        assert_eq!(h.len(), 3);
        assert!(!h.is_empty());
        let s = h.stat(&tref(1)).unwrap();
        assert_eq!(s.play_count, 2);
        assert_eq!(s.skip_count, 1);
        assert_eq!(s.first_played, 1000);
        assert_eq!(s.last_played, 3000);
        assert_eq!(s.total_ms, 180_000 + 60_000 + 200_000);
        assert_eq!(h.stat(&tref(99)), None);
    }

    #[test]
    fn flags_read_back() {
        let f = PlayFlags(PlayFlags::COMPLETED | PlayFlags::CHOSEN_BY_USER);
        assert!(f.completed());
        assert!(f.chosen_by_user());
        assert!(!f.skipped());
    }

    #[test]
    fn from_events_rebuilds_the_same_index() {
        let evs = vec![
            play(1, 1000, 180_000, PlayFlags::COMPLETED),
            play(2, 1500, 90_000, PlayFlags::COMPLETED),
            play(1, 3000, 200_000, PlayFlags::SKIPPED),
        ];
        let h = History::from_events(evs.clone());
        assert_eq!(h.events(), evs.as_slice());
        assert_eq!(h.stat(&tref(1)).unwrap().play_count, 1);
        assert_eq!(h.stat(&tref(1)).unwrap().skip_count, 1);
        assert_eq!(h.stat(&tref(2)).unwrap().play_count, 1);
    }

    #[test]
    fn prune_before_drops_old_events_and_rebuilds() {
        let mut h = History::from_events(vec![
            play(1, 1000, 100_000, PlayFlags::COMPLETED),
            play(1, 5000, 100_000, PlayFlags::COMPLETED),
            play(2, 9000, 100_000, PlayFlags::COMPLETED),
            play(5, 0, 1000, 0), // unknown timestamp: survives any cutoff
        ]);
        let dropped = h.prune_before(5000);
        assert_eq!(dropped, 1);
        assert_eq!(h.len(), 3);
        assert_eq!(h.stat(&tref(1)).unwrap().play_count, 1);
        assert_eq!(h.stat(&tref(1)).unwrap().first_played, 5000);
        assert_eq!(h.stat(&tref(2)).unwrap().play_count, 1);
        assert!(h.stat(&tref(5)).is_some());
    }
}
