# soul-audio-history Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** A new `no_std` core crate `soul-audio-history` that records timestamped play events and answers listening-statistics queries (recently played, time-capsule, play counts, top tracks, totals), reusable by the desktop app and the DAP firmware.

**Architecture:** An append-only event log (`Vec<PlayEvent>`) is the source of truth; a per-track aggregate (`BTreeMap<TrackRef, TrackStat>`) is rebuilt in memory on load, never persisted. Events are keyed by the durable `soul_audio_catalog::TrackRef` (no denormalized strings). The crate is pure: it reads no clock and touches no filesystem; the std head supplies timestamps and owns IO. A compact fixed-width binary codec is the on-disk format; serde (JSON) is an opt-in export surface.

**Tech Stack:** Rust 2024, `no_std` + `alloc`, optional `serde`. Single dependency: `soul-audio-catalog` (for `TrackRef`). Mirrors `soul-audio-playlist`.

## Global Constraints

- Work in the core worktree `D:/dev/soulaudio/core-history` on branch `feat/history`. All paths below are relative to it.
- `no_std` + `alloc`. Crate header exactly: `#![cfg_attr(not(test), no_std)]`, `#![forbid(unsafe_code)]`, `#![deny(unconditional_recursion)]`, `extern crate alloc;`.
- Only one normal dependency: `soul-audio-catalog = { path = "../soul-audio-catalog" }`. `serde` is optional, OFF by default, and pulls `soul-audio-catalog/serde`.
- Edition/rust-version/license via `.workspace`; `[lints] workspace = true`.
- Hand-rolled error enums implementing `core::error::Error`. NO `thiserror`. NO `postcard`.
- Timestamps are caller-supplied integers (Unix seconds, `u64`, `0` = unknown). NO `Clock` trait, NO `SystemTime` anywhere in this crate.
- `TrackRef` comes from `soul_audio_catalog::TrackRef` (fields `source_uid: u64`, `uid: u32`; derives `Ord`; serde-as-string behind its `serde` feature).
- NO em dashes (U+2014) or en dashes (U+2013) anywhere: code, comments, doc comments, the commit messages. Use ordinary punctuation (comma, colon, parentheses, or a plain hyphen with spaces).
- Conventional Commits. No AI / co-author / attribution trailers. Never `--no-verify`.
- Must pass `cargo xtask verify` (fmt-check, `clippy --all-targets -D warnings`, rustdoc `-D warnings`, full `cargo test`, and the `thumbv7em-none-eabihf` cross-builds) and the `architecture-tests` gates.
- Environment: if the `D:` drive is low on space, prefix cargo with `CARGO_TARGET_DIR=/e/cargo-target/core-history` (the shell is Git Bash). The steps below write plain `cargo`; add that prefix if a build fails with "no space on device".
- Spec: `docs/superpowers/specs/2026-12-05-play-history-stats-core-design.md`.

**Deviation from spec (noted):** the spec's `audio_key: Option<HexU64>` becomes `audio_key: Option<u64>` here, because `HexU64` lives in `soul-audio-playlist` and this crate must depend only on `soul-audio-catalog`. It is an additive, rarely-set content-fallback field; the binary codec stores `0` as "none".

## File Structure

- Create `crates/soul-audio-history/Cargo.toml` - crate manifest (mirrors playlist).
- Create `crates/soul-audio-history/src/lib.rs` - crate docs, header, module decls, re-exports.
- Create `crates/soul-audio-history/src/scrobble.rs` - the Last.fm `qualifies()` threshold + constants.
- Create `crates/soul-audio-history/src/model.rs` - `PlayEvent`, `PlayFlags`, `TrackStat`, `History` (record/load/prune + the aggregate index).
- Create `crates/soul-audio-history/src/stats.rs` - `TimeWindow`, `Totals`, and the query methods on `History`.
- Create `crates/soul-audio-history/src/codec.rs` - `CodecError`, fixed-width binary encode/decode + header.
- Modify `Cargo.toml` (workspace root) - add the crate to `members` and `default-members`.
- Modify `crates/architecture-tests/tests/tiers.rs:49` region - add the MANIFEST line.
- Modify `xtask/src/gate.rs:43` region - add to `SHARED_CRATES`.
- Modify `xtask/src/main.rs:333` region - add the thumbv7em cross-build block.
- Modify `docs/ARCHITECTURE.md:124` - append the crate to the T1 row.

---

### Task 1: Crate scaffold + gate wiring

Produces a compiling, classified, cross-building empty crate. Deliverable: `architecture-tests` passes (the crate is tier-classified) and the crate cross-builds `no_std`.

**Interfaces:**
- Consumes: nothing.
- Produces: the crate `soul-audio-history` (empty `lib.rs`), wired into the workspace, tiers MANIFEST (`NoStdAlloc`), `gate.rs` SHARED_CRATES, the xtask cross-build, and ARCHITECTURE §3.

- [ ] **Step 1: Create the crate manifest**

Create `crates/soul-audio-history/Cargo.toml`:

```toml
[package]
name = "soul-audio-history"
version = "0.1.0"
edition.workspace = true
rust-version.workspace = true
license.workspace = true
description = "Portable no_std play-history and listening-statistics engine: an append-only play-event log keyed by durable TrackRef, with recently-played, time-capsule, play-count, top, and totals queries. Shared by the desktop host (soul-player-ng) and the DAP firmware (soul-listener)."

[lints]
workspace = true

[features]
default = []
# Opt-in (de)serialization for JSON export/interop. Off by default so the
# no-default (DAP) surface stays within the T1 external set.
serde = ["dep:serde", "soul-audio-catalog/serde"]

[dependencies]
# The shared durable TrackRef (no_std kernel crate; no new external deps).
soul-audio-catalog = { path = "../soul-audio-catalog" }

[dependencies.serde]
version = "1"
optional = true
default-features = false
features = ["derive", "alloc"]

[dev-dependencies]
# Test-only: exercise the serde round-trips through a concrete JSON serializer.
serde_json = "1"
```

- [ ] **Step 2: Create the empty lib with the no_std header**

Create `crates/soul-audio-history/src/lib.rs`:

```rust
//! Portable **play-history + listening-statistics** engine, shared by the
//! desktop host (`soul-player-ng`) and the DAP firmware (`soul-listener`).
//!
//! An append-only log of [`PlayEvent`]s (a durable [`TrackRef`] plus a
//! caller-supplied Unix timestamp) is the source of truth; a per-track
//! aggregate ([`TrackStat`]) is rebuilt in memory on load, never persisted.
//! The engine is pure: it reads no clock and touches no filesystem, so the
//! same code runs on the desktop (which stamps `SystemTime::now`) and the DAP
//! (which supplies its RTC). [`scrobble::qualifies`] is the shared capture
//! rule (the Last.fm threshold) so every head records the same plays.
//!
//! This crate is `no_std` + `alloc`. The optional `serde` feature derives
//! JSON (de)serialization for export/interop; the primary on-disk format is
//! the compact fixed-width [`codec`] binary log.
#![cfg_attr(not(test), no_std)]
#![forbid(unsafe_code)]
#![deny(unconditional_recursion)]

extern crate alloc;

pub mod codec;
mod model;
pub mod scrobble;
mod stats;

pub use model::{History, PlayEvent, PlayFlags, TrackStat};
pub use stats::{TimeWindow, Totals};

// Re-export the durable key so consumers do not also have to depend on the
// catalog crate just to build a `PlayEvent`.
pub use soul_audio_catalog::TrackRef;
```

Create placeholder modules so it compiles. `crates/soul-audio-history/src/scrobble.rs`:

```rust
//! The capture-time "what counts as a play" rule (filled in Task 2).
```

`crates/soul-audio-history/src/model.rs`:

```rust
//! The event log + aggregate (filled in Task 3).
use soul_audio_catalog::TrackRef;

/// One recorded play.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PlayEvent {
    pub track: TrackRef,
    pub started_at: u64,
    pub ms_played: u32,
    pub flags: PlayFlags,
    pub audio_key: Option<u64>,
}

/// 1-byte bitflags on a play.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub struct PlayFlags(pub u8);

/// Per-track aggregate projection.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub struct TrackStat {
    pub play_count: u32,
    pub skip_count: u32,
    pub first_played: u64,
    pub last_played: u64,
    pub total_ms: u64,
}

/// The event log + in-memory aggregate index.
#[derive(Clone, Debug, Default)]
pub struct History;
```

`crates/soul-audio-history/src/stats.rs`:

```rust
//! Statistics queries (filled in Tasks 4 and 5).

/// A half-open time window over `started_at` (Unix seconds).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TimeWindow {
    pub from: u64,
    pub to: u64,
}

/// Listening totals in a window.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub struct Totals {
    pub plays: u32,
    pub listened_ms: u64,
    pub distinct_tracks: u32,
}
```

`crates/soul-audio-history/src/codec.rs`:

```rust
//! The compact fixed-width binary log codec (filled in Task 6).
```

- [ ] **Step 3: Add the crate to the workspace**

In the root `Cargo.toml`, add `"crates/soul-audio-history",` to BOTH the `members` list and the `default-members` list (keep them alphabetical-ish next to `soul-audio-eq`/`soul-audio-playlist`).

- [ ] **Step 4: Classify the crate in the tier manifest**

In `crates/architecture-tests/tests/tiers.rs`, in the `MANIFEST` array, directly after the `soul-audio-playlist` line (currently line 49), add:

```rust
    ("soul-audio-history", Tier::NoStdAlloc), // play-history + listening stats log; optional serde; DAP-reusable
```

- [ ] **Step 5: Add the crate to the shared-crates gate**

In `xtask/src/gate.rs`, in the `SHARED_CRATES` array, directly after `"soul-audio-playlist",` (line 43) add:

```rust
    "soul-audio-history",
```

- [ ] **Step 6: Add the thumbv7em cross-build**

In `xtask/src/main.rs`, directly after the `soul-audio-playlist` serde cross-build block (the `run(&[...])` ending at line 333), add:

```rust
    // The play-history + statistics model the DAP reuses for its own history
    // UI. Same split as `soul-audio-playlist` above: the pure no_std model,
    // then with the optional serde export surface.
    run(&[
        "build",
        "-p",
        "soul-audio-history",
        "--target",
        "thumbv7em-none-eabihf",
        "--no-default-features",
    ])?;
    run(&[
        "build",
        "-p",
        "soul-audio-history",
        "--target",
        "thumbv7em-none-eabihf",
        "--no-default-features",
        "--features",
        "serde",
    ])?;
```

- [ ] **Step 7: Document the crate in ARCHITECTURE §3**

In `docs/ARCHITECTURE.md`, on the `**T1 - no_std + alloc**` table row (line 124), append to the examples cell, after the `soul-audio-playlist (...)` entry:

```
, `soul-audio-history` (play-history + listening-statistics log; DAP-reusable)
```

- [ ] **Step 8: Verify it classifies and cross-builds**

Run: `cargo test -p architecture-tests --test tiers`
Expected: PASS (including `every_crate_is_classified` and `dependencies_flow_downward_only`).

Run: `cargo build -p soul-audio-history`
Expected: compiles clean.

Run: `rustup target add thumbv7em-none-eabihf` (idempotent), then
`cargo build -p soul-audio-history --target thumbv7em-none-eabihf --no-default-features`
Expected: cross-builds clean (proves no `std` dependency crept in).

- [ ] **Step 9: Commit**

```bash
git add crates/soul-audio-history Cargo.toml crates/architecture-tests/tests/tiers.rs xtask/src/gate.rs xtask/src/main.rs docs/ARCHITECTURE.md
git commit -m "feat(history): scaffold soul-audio-history crate (NoStdAlloc, gated)"
```

---

### Task 2: The scrobble threshold (`scrobble::qualifies`)

**Interfaces:**
- Consumes: nothing.
- Produces: `pub const SCROBBLE_MIN_TRACK_SECS: u32`, `pub const SCROBBLE_CAP_SECS: u32`, `pub fn qualifies(track_len_secs: u32, listened_secs: u32) -> bool`.

- [ ] **Step 1: Write the failing test**

Append to `crates/soul-audio-history/src/scrobble.rs`:

```rust
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn applies_the_lastfm_threshold() {
        // Tracks of 30 s or less never count.
        assert!(!qualifies(20, 20));
        assert!(!qualifies(30, 30));
        // A normal track counts at half its length.
        assert!(!qualifies(200, 99));
        assert!(qualifies(200, 100));
        // The 4-minute cap: a long track counts at 240 s even though that is
        // well under half.
        assert!(!qualifies(3600, 239));
        assert!(qualifies(3600, 240));
        // Just over the 30 s floor.
        assert!(qualifies(31, 16));
        assert!(!qualifies(31, 15));
    }
}
```

- [ ] **Step 2: Run it to see it fail**

Run: `cargo test -p soul-audio-history scrobble`
Expected: FAIL to compile ("cannot find function `qualifies`").

- [ ] **Step 3: Implement `qualifies`**

Replace the body of `crates/soul-audio-history/src/scrobble.rs` (keep the `//!` line and the `#[cfg(test)]` module) with:

```rust
//! The capture-time "what counts as a play" rule: the de-facto Last.fm
//! threshold, shared by every head so the log records identical plays
//! everywhere. Pure, clock-free: the head measures how long a track was
//! actually heard and asks this.

/// Tracks of this length or shorter never count (previews, interludes).
pub const SCROBBLE_MIN_TRACK_SECS: u32 = 30;
/// The listen-time cap: a long track counts after this many seconds even if
/// that is under half its length (4 minutes, the Last.fm rule).
pub const SCROBBLE_CAP_SECS: u32 = 240;

/// Whether a listen qualifies as a play: the track is longer than 30 seconds
/// AND it was played for at least half its length, or 4 minutes, whichever
/// comes first.
#[must_use]
pub fn qualifies(track_len_secs: u32, listened_secs: u32) -> bool {
    track_len_secs > SCROBBLE_MIN_TRACK_SECS
        && listened_secs >= core::cmp::min(track_len_secs / 2, SCROBBLE_CAP_SECS)
}
```

- [ ] **Step 4: Run it to see it pass**

Run: `cargo test -p soul-audio-history scrobble`
Expected: PASS (1 test).

- [ ] **Step 5: Commit**

```bash
git add crates/soul-audio-history/src/scrobble.rs
git commit -m "feat(history): add the Last.fm scrobble threshold helper"
```

---

### Task 3: The event log + aggregate index (`model`)

**Interfaces:**
- Consumes: `soul_audio_catalog::TrackRef`.
- Produces:
  - `PlayEvent { track: TrackRef, started_at: u64, ms_played: u32, flags: PlayFlags, audio_key: Option<u64> }`
  - `PlayFlags(pub u8)` with assoc consts `COMPLETED`/`SKIPPED`/`CHOSEN_BY_USER` and methods `completed()`/`skipped()`/`chosen_by_user()`.
  - `TrackStat { play_count, skip_count, first_played, last_played, total_ms }`.
  - `History` with `new()`, `from_events(Vec<PlayEvent>) -> Self`, `record(&mut self, PlayEvent)`, `events(&self) -> &[PlayEvent]`, `len`, `is_empty`, `stat(&self, &TrackRef) -> Option<&TrackStat>`, `prune_before(&mut self, u64) -> usize`.

- [ ] **Step 1: Write the failing test**

Append to `crates/soul-audio-history/src/model.rs`:

```rust
#[cfg(test)]
mod tests {
    use super::*;
    use alloc::vec;

    fn tref(uid: u32) -> TrackRef {
        TrackRef { source_uid: 0x00ab_cdef_0123_4567, uid }
    }
    fn play(uid: u32, at: u64, ms: u32, flags: u8) -> PlayEvent {
        PlayEvent { track: tref(uid), started_at: at, ms_played: ms, flags: PlayFlags(flags), audio_key: None }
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
        ]);
        let dropped = h.prune_before(5000);
        assert_eq!(dropped, 1);
        assert_eq!(h.len(), 2);
        assert_eq!(h.stat(&tref(1)).unwrap().play_count, 1);
        assert_eq!(h.stat(&tref(1)).unwrap().first_played, 5000);
        assert_eq!(h.stat(&tref(2)).unwrap().play_count, 1);
    }
}
```

- [ ] **Step 2: Run it to see it fail**

Run: `cargo test -p soul-audio-history model`
Expected: FAIL to compile (`History::new`, `record`, `stat` etc. not defined; `PlayFlags::COMPLETED` not defined).

- [ ] **Step 3: Implement the model**

Replace `crates/soul-audio-history/src/model.rs` (keep the `#[cfg(test)]` module appended above) with:

```rust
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
    #[cfg_attr(feature = "serde", serde(default, skip_serializing_if = "Option::is_none"))]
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
    /// For a storage-bounded device; the default is to keep everything.
    /// Returns the number of events dropped.
    pub fn prune_before(&mut self, cutoff: u64) -> usize {
        let before = self.events.len();
        self.events.retain(|e| e.started_at >= cutoff);
        self.index.clear();
        let kept = core::mem::take(&mut self.events);
        for ev in kept {
            self.record(ev);
        }
        before - self.events.len()
    }
}
```

- [ ] **Step 4: Run it to see it pass**

Run: `cargo test -p soul-audio-history model`
Expected: PASS (4 tests).

- [ ] **Step 5: Commit**

```bash
git add crates/soul-audio-history/src/model.rs
git commit -m "feat(history): add the play-event log and per-track aggregate"
```

---

### Task 4: History-view queries (`recently_played`, `played_around`)

**Interfaces:**
- Consumes: `History`, `PlayEvent` (Task 3).
- Produces (methods on `History`): `recently_played(&self, limit: usize) -> Vec<&PlayEvent>`, `played_around(&self, month: u8, day: u8, window_days: u8) -> Vec<&PlayEvent>`.

- [ ] **Step 1: Write the failing test**

Append to `crates/soul-audio-history/src/stats.rs`:

```rust
#[cfg(test)]
mod tests {
    use super::*;
    use crate::{History, PlayEvent, PlayFlags, TrackRef};
    use alloc::vec;

    fn tref(uid: u32) -> TrackRef {
        TrackRef { source_uid: 1, uid }
    }
    fn play(uid: u32, at: u64, ms: u32, flags: u8) -> PlayEvent {
        PlayEvent { track: tref(uid), started_at: at, ms_played: ms, flags: PlayFlags(flags), audio_key: None }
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
    }

    #[test]
    fn played_around_selects_the_same_calendar_day_across_years() {
        let h = History::from_events(vec![
            play(1, JUN15_2021, 1000, 0),            // on the day
            play(2, JUN15_2021 + 2 * DAY, 1000, 0),  // +2 days: inside a 3-day window
            play(3, JUN15_2021 + 10 * DAY, 1000, 0), // +10 days: outside
            play(4, JUN15_2021 - 365 * DAY, 1000, 0),// ~a year earlier, same date-ish
        ]);
        let got: alloc::vec::Vec<u32> =
            h.played_around(6, 15, 3).iter().map(|e| e.track.uid).collect();
        // Newest-first; tracks 1 and 2 are within +/-3 days of Jun 15.
        assert!(got.contains(&1));
        assert!(got.contains(&2));
        assert!(!got.contains(&3));
        // Events with started_at == 0 (unknown) are never matched.
        let h2 = History::from_events(vec![play(9, 0, 1000, 0)]);
        assert!(h2.played_around(1, 1, 5).is_empty());
    }
}
```

- [ ] **Step 2: Run it to see it fail**

Run: `cargo test -p soul-audio-history stats::tests`
Expected: FAIL to compile (`recently_played`, `played_around` not found).

- [ ] **Step 3: Implement the two queries + the date helpers**

Append to `crates/soul-audio-history/src/stats.rs` (above the `#[cfg(test)]` module), adding the imports at the top of the file as well:

```rust
use alloc::vec::Vec;

use crate::History;
use crate::model::PlayEvent;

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
}
```

- [ ] **Step 4: Run it to see it pass**

Run: `cargo test -p soul-audio-history stats::tests`
Expected: PASS (2 tests).

- [ ] **Step 5: Commit**

```bash
git add crates/soul-audio-history/src/stats.rs
git commit -m "feat(history): add recently-played and time-capsule queries"
```

---

### Task 5: Statistics queries (`play_count`, `top_tracks`, `totals`, `skip_rate`, windowing)

**Interfaces:**
- Consumes: `History`, `TimeWindow`, `Totals`, the Task 4 helpers.
- Produces (methods on `History`): `play_count(&self, &TrackRef) -> u32`, `top_tracks(&self, TimeWindow, usize) -> Vec<(TrackRef, u32)>`, `totals(&self, TimeWindow) -> Totals`, `skip_rate(&self, TimeWindow) -> f32`; plus `TimeWindow::ALL`, `TimeWindow::contains`.

- [ ] **Step 1: Write the failing test**

Append to the `#[cfg(test)] mod tests` in `crates/soul-audio-history/src/stats.rs` (inside the existing module):

```rust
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
            play(1, 900, 1000, 0),           // outside the window below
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
        let empty = TimeWindow { from: 10_000, to: 20_000 };
        assert_eq!(h.totals(empty), Totals::default());
        assert_eq!(h.skip_rate(empty), 0.0);
    }
```

- [ ] **Step 2: Run it to see it fail**

Run: `cargo test -p soul-audio-history stats::tests`
Expected: FAIL to compile (`play_count`, `top_tracks`, `totals`, `skip_rate`, `TimeWindow::ALL` not found).

- [ ] **Step 3: Implement the statistics**

Add to `TimeWindow` and `History` in `crates/soul-audio-history/src/stats.rs`. First, extend the `TimeWindow` struct's area by adding an `impl` block (place it right after the `pub struct TimeWindow` definition near the top):

```rust
impl TimeWindow {
    /// Every event.
    pub const ALL: TimeWindow = TimeWindow { from: 0, to: u64::MAX };

    /// Whether `t` (Unix seconds) falls in `[from, to)`.
    #[must_use]
    pub fn contains(self, t: u64) -> bool {
        t >= self.from && t < self.to
    }
}
```

Then add these methods to the `impl History` block (next to the Task 4 queries), and add `use alloc::collections::BTreeMap;` to the file's imports:

```rust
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
```

- [ ] **Step 4: Run it to see it pass**

Run: `cargo test -p soul-audio-history stats::tests`
Expected: PASS (5 tests total in the module).

- [ ] **Step 5: Commit**

```bash
git add crates/soul-audio-history/src/stats.rs
git commit -m "feat(history): add play-count, top-tracks, totals, and skip-rate stats"
```

---

### Task 6: The binary log codec (`codec`)

**Interfaces:**
- Consumes: `PlayEvent`, `PlayFlags`, `TrackRef` (Task 3).
- Produces: `pub const HISTORY_MAGIC: [u8; 4]`, `pub const RECORD_LEN: usize`, `pub enum CodecError { Truncated, BadMagic, UnknownVersion }` (impl `Display` + `core::error::Error`), `pub fn write_header(out: &mut Vec<u8>)`, `pub fn read_header(bytes: &[u8]) -> Result<usize, CodecError>`, `pub fn encode_event(ev: &PlayEvent, out: &mut [u8]) -> Result<usize, CodecError>`, `pub fn decode_events(body: &[u8]) -> Vec<PlayEvent>`.

- [ ] **Step 1: Write the failing test**

Append to `crates/soul-audio-history/src/codec.rs`:

```rust
#[cfg(test)]
mod tests {
    use super::*;
    use crate::{PlayEvent, PlayFlags, TrackRef};
    use alloc::vec;
    use alloc::vec::Vec;

    fn ev(uid: u32, at: u64, ms: u32, flags: u8, key: Option<u64>) -> PlayEvent {
        PlayEvent { track: TrackRef { source_uid: 0xdead_beef_0000_0001, uid }, started_at: at, ms_played: ms, flags: PlayFlags(flags), audio_key: key }
    }

    #[test]
    fn header_round_trips_and_rejects_bad_input() {
        let mut buf = Vec::new();
        write_header(&mut buf);
        assert_eq!(buf.len(), HEADER_LEN);
        assert_eq!(read_header(&buf).unwrap(), HEADER_LEN);
        assert_eq!(read_header(b"xx").unwrap_err(), CodecError::Truncated);
        assert_eq!(read_header(b"NOPE!").unwrap_err(), CodecError::BadMagic);
        let mut wrong = buf.clone();
        wrong[4] = 9;
        assert_eq!(read_header(&wrong).unwrap_err(), CodecError::UnknownVersion);
    }

    #[test]
    fn events_round_trip_including_audio_key() {
        let events = vec![
            ev(1, 1_623_758_400, 180_000, PlayFlags::COMPLETED, None),
            ev(2, 1_623_844_800, 60_000, PlayFlags::SKIPPED, Some(0x0123_4567_89ab_cdef)),
        ];
        let mut bytes = Vec::new();
        write_header(&mut bytes);
        let mut rec = [0u8; RECORD_LEN];
        for e in &events {
            let n = encode_event(e, &mut rec).unwrap();
            assert_eq!(n, RECORD_LEN);
            bytes.extend_from_slice(&rec);
        }
        let body = read_header(&bytes).unwrap();
        let got = decode_events(&bytes[body..]);
        assert_eq!(got, events);
    }

    #[test]
    fn a_truncated_trailing_record_is_dropped_not_fatal() {
        let e = ev(1, 100, 1000, 0, None);
        let mut rec = [0u8; RECORD_LEN];
        encode_event(&e, &mut rec).unwrap();
        let mut body = Vec::new();
        body.extend_from_slice(&rec);
        body.extend_from_slice(&rec[..RECORD_LEN - 3]); // a half-written crash tail
        let got = decode_events(&body);
        assert_eq!(got, vec![e]);
    }

    #[test]
    fn encode_into_too_small_a_buffer_errors() {
        let e = ev(1, 100, 1000, 0, None);
        let mut small = [0u8; RECORD_LEN - 1];
        assert_eq!(encode_event(&e, &mut small).unwrap_err(), CodecError::Truncated);
    }
}
```

- [ ] **Step 2: Run it to see it fail**

Run: `cargo test -p soul-audio-history codec`
Expected: FAIL to compile.

- [ ] **Step 3: Implement the codec**

Replace `crates/soul-audio-history/src/codec.rs` (keep the `#[cfg(test)]` module) with:

```rust
//! The compact, fixed-width, little-endian binary log format: a 5-byte header
//! (magic + version) followed by `RECORD_LEN`-byte event records. Append is
//! O(1) (the std head seeks to the end and writes one record). A trailing
//! partial record (a crash mid-append) is dropped on read, not fatal.
//!
//! This module is pure bytes <-> events; the file handle and atomic rewrite
//! live in the std head.

use alloc::vec::Vec;
use core::fmt;

use crate::model::{PlayEvent, PlayFlags};
use soul_audio_catalog::TrackRef;

/// File magic: "SAH" + format generation.
pub const HISTORY_MAGIC: [u8; 4] = *b"SAH1";
/// Header length: magic (4) + version (1).
pub const HEADER_LEN: usize = 5;
/// The on-disk format version this build writes and reads.
pub const FORMAT_VERSION: u8 = 1;
/// One event record: source_uid(8) + uid(4) + started_at(8) + ms_played(4)
/// + flags(1) + audio_key(8, `0` = none).
pub const RECORD_LEN: usize = 8 + 4 + 8 + 4 + 1 + 8;

/// Why a history buffer could not be read.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CodecError {
    /// The buffer is shorter than the header, or an output buffer is too small.
    Truncated,
    /// The leading bytes are not [`HISTORY_MAGIC`].
    BadMagic,
    /// The header version is not one this build understands.
    UnknownVersion,
}

impl fmt::Display for CodecError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            CodecError::Truncated => "the history buffer is truncated",
            CodecError::BadMagic => "not a history log (bad magic)",
            CodecError::UnknownVersion => "unknown history format version",
        })
    }
}

impl core::error::Error for CodecError {}

/// Write the file header to `out`.
pub fn write_header(out: &mut Vec<u8>) {
    out.extend_from_slice(&HISTORY_MAGIC);
    out.push(FORMAT_VERSION);
}

/// Validate the header and return the offset at which the event body begins.
///
/// # Errors
/// [`CodecError::Truncated`] if shorter than the header, [`CodecError::BadMagic`]
/// on the wrong magic, [`CodecError::UnknownVersion`] on a newer format.
pub fn read_header(bytes: &[u8]) -> Result<usize, CodecError> {
    if bytes.len() < HEADER_LEN {
        return Err(CodecError::Truncated);
    }
    if bytes[0..4] != HISTORY_MAGIC {
        return Err(CodecError::BadMagic);
    }
    if bytes[4] != FORMAT_VERSION {
        return Err(CodecError::UnknownVersion);
    }
    Ok(HEADER_LEN)
}

/// Encode one event into `out` (which must be at least [`RECORD_LEN`]).
/// Returns the number of bytes written ([`RECORD_LEN`]).
///
/// # Errors
/// [`CodecError::Truncated`] if `out` is too small.
pub fn encode_event(ev: &PlayEvent, out: &mut [u8]) -> Result<usize, CodecError> {
    if out.len() < RECORD_LEN {
        return Err(CodecError::Truncated);
    }
    out[0..8].copy_from_slice(&ev.track.source_uid.to_le_bytes());
    out[8..12].copy_from_slice(&ev.track.uid.to_le_bytes());
    out[12..20].copy_from_slice(&ev.started_at.to_le_bytes());
    out[20..24].copy_from_slice(&ev.ms_played.to_le_bytes());
    out[24] = ev.flags.0;
    out[25..33].copy_from_slice(&ev.audio_key.unwrap_or(0).to_le_bytes());
    Ok(RECORD_LEN)
}

/// Decode an event body (the bytes after [`read_header`]) into events. A
/// trailing partial record is dropped (crash-safety), not an error.
#[must_use]
pub fn decode_events(body: &[u8]) -> Vec<PlayEvent> {
    let mut out = Vec::with_capacity(body.len() / RECORD_LEN);
    for rec in body.chunks_exact(RECORD_LEN) {
        let source_uid = u64::from_le_bytes(rec[0..8].try_into().unwrap_or([0; 8]));
        let uid = u32::from_le_bytes(rec[8..12].try_into().unwrap_or([0; 4]));
        let started_at = u64::from_le_bytes(rec[12..20].try_into().unwrap_or([0; 8]));
        let ms_played = u32::from_le_bytes(rec[20..24].try_into().unwrap_or([0; 4]));
        let flags = PlayFlags(rec[24]);
        let key = u64::from_le_bytes(rec[25..33].try_into().unwrap_or([0; 8]));
        out.push(PlayEvent {
            track: TrackRef { source_uid, uid },
            started_at,
            ms_played,
            flags,
            audio_key: if key == 0 { None } else { Some(key) },
        });
    }
    out
}
```

- [ ] **Step 4: Run it to see it pass**

Run: `cargo test -p soul-audio-history codec`
Expected: PASS (4 tests).

- [ ] **Step 5: Commit**

```bash
git add crates/soul-audio-history/src/codec.rs
git commit -m "feat(history): add the compact binary log codec"
```

---

### Task 7: serde export round-trip + full verify

Closes out the crate: proves the opt-in serde surface round-trips and is additively forward-compatible, then runs the full gate.

**Interfaces:**
- Consumes: everything.
- Produces: no new API, a serde test behind the feature, and a green `cargo xtask verify`.

- [ ] **Step 1: Write the failing serde test**

Create `crates/soul-audio-history/tests/serde_export.rs`:

```rust
//! The opt-in serde surface: a JSON round-trip and additive forward-compat.
#![cfg(feature = "serde")]

use soul_audio_history::{PlayEvent, PlayFlags, TrackRef};

fn ev(uid: u32, key: Option<u64>) -> PlayEvent {
    PlayEvent {
        track: TrackRef { source_uid: 0x00ab_cdef_0123_4567, uid },
        started_at: 1_623_758_400,
        ms_played: 180_000,
        flags: PlayFlags(PlayFlags::COMPLETED),
        audio_key: key,
    }
}

#[test]
fn play_event_json_round_trips() {
    let e = ev(42, Some(0x0123));
    let json = serde_json::to_string(&e).unwrap();
    // The durable key serializes as the TrackRef string form.
    assert!(json.contains("00abcdef01234567:42"));
    let back: PlayEvent = serde_json::from_str(&json).unwrap();
    assert_eq!(back, e);
}

#[test]
fn absent_audio_key_is_omitted_and_defaults_back() {
    let e = ev(7, None);
    let json = serde_json::to_string(&e).unwrap();
    assert!(!json.contains("audio_key"));
    // A document written without the field reads back with `None` (additive
    // forward-compat for any future optional fields).
    let minimal = r#"{"track":"00abcdef01234567:7","started_at":1623758400,"ms_played":180000,"flags":1}"#;
    let back: PlayEvent = serde_json::from_str(minimal).unwrap();
    assert_eq!(back, e);
}
```

- [ ] **Step 2: Run it to see it fail (then pass)**

Run: `cargo test -p soul-audio-history --features serde --test serde_export`
Expected: this should actually PASS already (the derives + `TrackRef`'s string serde + the `#[serde(default)]` on `audio_key` were added in Task 3). If it FAILS to compile, the Task 3 derives are missing; add `#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]` to `PlayEvent`/`PlayFlags` and `#[cfg_attr(feature = "serde", serde(default, skip_serializing_if = "Option::is_none"))]` to `audio_key`, then rerun. Expected after: PASS (2 tests).

- [ ] **Step 3: Run clippy on the crate**

Run: `cargo clippy -p soul-audio-history --all-targets --all-features -- -D warnings`
Expected: no warnings. Fix any (common: add `#[must_use]`, prefer `map_or`, avoid `as` casts clippy flags with `#[allow]` only if genuinely necessary and commented).

- [ ] **Step 4: Run the full gate**

Run: `cargo xtask verify`
Expected: `ci: OK` / green. This runs fmt-check, clippy `-D warnings`, rustdoc `-D warnings`, the full test suite, the architecture-tests, and the `thumbv7em-none-eabihf` cross-builds (both feature configs) for `soul-audio-history`. Fix anything it flags.

- [ ] **Step 5: Commit**

```bash
git add crates/soul-audio-history/tests/serde_export.rs
git commit -m "test(history): cover the serde export round-trip and forward-compat"
```

---

## Self-review notes

- **Spec coverage:** D1 hybrid (Task 3 log + index), D2 narrow TrackRef events (Task 3), D3 threshold (Task 2), D4 clock-free (no clock anywhere; timestamps are parameters), D5 no_std/alloc/serde-optional (Task 1), D6 binary codec + JSON export (Tasks 6, 7), D7 persist-only-log / derived index (Task 3 `from_events`/`prune_before`), D8 TrackRef-only so rollup keys upgrade later (Task 3). Queries: recently_played + played_around (Task 4), play_count/top_tracks/totals/skip_rate (Task 5). Gates: all wiring in Task 1 + verified Task 7.
- **Out of scope (SP2):** the `HistoryPersister` trait + file IO, the `Library` facade delegates (artist/album/genre rollup via the catalog), and the capture point. Those are the SP2 spec. This crate deliberately exposes only track-level queries; the entity rollup is the std head's job.
- **Deferred (noted in the plan):** `audio_key` is `Option<u64>` not `HexU64` (dependency-minimal); delta-encoded timestamps (the codec is fixed-width for v1 simplicity); monthly partitioning / compaction (unneeded at this scale).
