# Spec - `soul-audio-history`: play-history + listening-statistics engine (core)

Date: 2026-12-05.

This is **sub-project 1 of 3** in the "Home redesign + statistics" program. The whole
program adds a durable listening-history + statistics foundation and a new responsive
Home page that surfaces it. Because the history must be reusable by the DAP firmware
(not just the desktop app), it lives in core. The three sub-projects, built in order:

- **SP1 (this spec) - core `soul-audio-history`:** a `no_std` play-event log +
  statistics engine. Ships as its own PR in `soul-audio-core`.
- **SP2 - app integration:** bump the app's core pin; wire the engine through
  `soul-audio-library` -> `soul-player-host`/`backend`; record a qualified play when the
  now-playing track advances; expose `State` accessors. Its own PR in `soul-player-ng`.
- **SP3 - Home bento redesign:** the responsive bento Home consuming the stats
  (Recently Played, Time Capsule) plus Genre + Random sections (no history needed). Its
  own PR in `soul-player-ng`.

SP2 and SP3 get their own specs. This spec designs SP1 fully and previews only the
interfaces SP2/SP3 consume, so SP1's API is shaped to serve them.

---

## Goal

A core crate `soul-audio-history` that records timestamped "a track was played" events
and answers the listening-statistics queries the Home page and the DAP need: recently
played, "played around this date N years ago" (Time Capsule), per-entity play counts,
top tracks/artists/albums/genres over a time window, and listening totals. `no_std` +
`alloc`, serde-optional, zero filesystem - modeled exactly on `soul-audio-playlist`.

## Background - why this is new work

A read-only audit of the app + data layer found **no play history of any kind** exists
today: no play count, no last-played, no played-at timestamp, no scrobble log anywhere
in `soul-player-backend`, `soul-player-host`, or the app config. `TrackView` carries
only album *release* dates, never listening dates. Playback never records a play. The
only "history" is `QueueState.history` - an ephemeral in-session projection of the
queue *behind* the cursor, reset per context, never persisted. So Recently Played and
Time Capsule have no backing data and require this engine as a prerequisite.

## Grounded in web research

Two research passes over how established tools model and store play history
(Last.fm, ListenBrainz, Navidrome/Subsonic, Maloja, Roon, foobar2000, MusicBee, Plex,
Jellyfin). Key findings that shaped the decisions below:

- **Hybrid is the universal best practice.** Keep a raw, timestamped, append-only event
  log as the source of truth, and treat per-track aggregates as a derived, rebuildable
  cache. Plex ships both (`metadata_item_views` log + `metadata_item_settings`
  aggregate); Jellyfin is migrating to it; **Navidrome started aggregate-only and then
  added an append-only `scrobbles` log** (PR #4770); ListenBrainz and Maloja are
  log-first with derived stats. Pure-aggregate tools (foobar `foo_playcount`, MusicBee)
  structurally cannot answer any time-windowed question.
- **Narrow event rows are "the single biggest storage win."** Store `timestamp + track
  reference` only; never duplicate artist/title/album strings per event - reference the
  track and resolve via the catalog. (Maloja's string-per-row TSV is the anti-pattern.)
- **Threshold = the Last.fm rule**, applied at *capture* time (not storage): a track is
  counted when it is **longer than 30 s** AND has been **played for at least half its
  duration, or 4 minutes, whichever comes first**. This is a debounce that keeps
  skips/previews out of the log and is the de-facto standard across every scrobbler and
  Subsonic server.
- **Storage is a non-issue.** Maloja measures ~100 B/scrobble verbose; a narrow binary
  row is ~20 B; an active listener logs ~4k-15k plays/year (heavy ~30k+) => **~0.4-3
  MB/year**, sub-MB with a compact format. Storage is never the reason to avoid the log.
- **"Now playing" (ephemeral) vs "scrobble" (persisted) are distinct.** The app already
  has now-playing; history records only the *persisted* play.

## How genre/artist identity already splits (affects rollup keys)

On `soul-audio-core` main today: genre **canonicalization/identity** is in core
(`soul-audio-import/genre_norm.rs` folds raw tags to a canonical key via
`matching_key`); multi-artist credits + VA detection are in core; **artist entity IDs**
are specced (`2026-12-05-genre-i18n-credits-entity-design.md`, sub-project 3) but **not
yet merged** (on `feat/artist-entity-ids`). The **display grouping** (library -> album /
artist / genre lists) stays app-side.

Because each event stores only the durable `TrackRef` (decision D2), the
artist/album/genre rollup is a **read-time** concern done in the std `Library` facade
via the catalog. So "top genres" rolls up on core's canonical genre key today, and "top
artists" rolls up on the credited-artist identity now and will transparently adopt
core's artist entity IDs the moment they merge - **with no data migration**, because the
stored events never change. SP1 does not block on artist-entity-ids.

---

## Design decisions (locked with the user)

- **D1 - Hybrid model.** Persist an append-only event log (source of truth). Rebuild a
  per-track aggregate projection **in memory on load**; do not persist it separately.
- **D2 - Narrow events, keyed by `TrackRef`.** No denormalized strings in an event.
  Artist/album/genre rollup resolves `TrackRef` -> entity via the catalog at read time.
- **D3 - Last.fm capture threshold**, exposed as a shared `qualifies()` helper + constants
  so the app and DAP apply the identical rule. The model itself is policy-free: it
  records whatever passed.
- **D4 - Clock-free.** The caller supplies `started_at` (Unix seconds). The `no_std`
  model never reads a clock; the std head stamps `SystemTime::now()`, the DAP supplies
  its RTC (or `0` = unknown, mirroring `PackedDate::UNKNOWN`).
- **D5 - `no_std` + `alloc`, serde-optional**, zero filesystem. File IO lives only in the
  std `Library` head, exactly as `soul-audio-playlist` works.
- **D6 - Compact binary append-log is the primary on-disk format** (~20 B/event, O(1)
  append, DAP-flash-friendly, matching core's custom-binary precedent); serde-JSON(L) is
  kept for export/interop only.
- **D7 - Persist only the log.** The aggregate is always derived, so it can never drift.
- **D8 - Rollup keys upgrade without migration** (genre canonical key now; artist
  entity-id when it lands), because events store only `TrackRef`.

---

## Crate: `soul-audio-history`

### Cargo.toml (mirrors `soul-audio-playlist`)

```toml
[package]
name = "soul-audio-history"
edition.workspace = true
rust-version.workspace = true
license.workspace = true

[lints]
workspace = true

[features]
default = []
serde = ["dep:serde", "soul-audio-catalog/serde"]

[dependencies]
soul-audio-catalog = { path = "../soul-audio-catalog" }   # TrackRef, HexU64

[dependencies.serde]
version = "1"
default-features = false
features = ["derive", "alloc"]
optional = true

[dev-dependencies]
serde_json = "1"
```

### `src/lib.rs` header (verbatim NoStdAlloc boilerplate)

```rust
#![cfg_attr(not(test), no_std)]
#![forbid(unsafe_code)]
#![deny(unconditional_recursion)]
extern crate alloc;
```

### Core types (`model.rs`)

Reuse `soul_audio_catalog::{TrackRef, HexU64}` as the durable identity (the same keys
`PlaylistEntry` uses). All new types derive `Clone, Debug, PartialEq`, and
`Serialize/Deserialize` behind the `serde` feature, with lenient/additive field handling
copied from the playlist model (unknown/malformed fields skipped, not fatal).

```rust
/// One recorded play. Narrow by design (D2): no artist/title strings - resolve via the
/// catalog at read time. ~25 bytes raw in the binary codec (~20 with delta-encoded
/// timestamps on the append log, since events are time-ordered).
pub struct PlayEvent {
    pub track: TrackRef,            // durable source_uid:uid (survives rescans)
    pub started_at: u64,            // Unix seconds, caller-supplied (0 = unknown)
    pub ms_played: u32,             // actual listened time (honest skip-rate / long-form)
    pub flags: PlayFlags,           // completed / skipped / chosen_by_user (1 byte)
    pub audio_key: Option<HexU64>,  // content fallback, like PlaylistEntry (rarely set)
}

/// 1-byte bitflags on a play.
pub struct PlayFlags(pub u8);
impl PlayFlags {
    pub const COMPLETED: u8      = 0b0000_0001; // reached end vs. moved on
    pub const SKIPPED: u8        = 0b0000_0010; // left before threshold (a "skip" note)
    pub const CHOSEN_BY_USER: u8 = 0b0000_0100; // explicit pick vs. autoplay/shuffle
    pub fn completed(self) -> bool;
    pub fn skipped(self) -> bool;
    pub fn chosen_by_user(self) -> bool;
}

/// The persisted log + an in-memory aggregate index rebuilt on load (D1/D7).
pub struct History {
    events: Vec<PlayEvent>,                 // append-only, time-ordered (source of truth)
    index: BTreeMap<TrackRef, TrackStat>,   // derived; NOT serialized
}

/// Per-track aggregate projection - the foobar/MusicBee fields, O(1) lookups.
/// Rebuildable by replaying `events`, so it can never drift.
pub struct TrackStat {
    pub play_count: u32,
    pub skip_count: u32,
    pub first_played: u64,
    pub last_played: u64,
    pub total_ms: u64,
}
```

### Threshold helper (`scrobble.rs`) - the Last.fm rule (D3)

```rust
pub const SCROBBLE_MIN_TRACK_SECS: u32 = 30;  // tracks <= 30 s never count
pub const SCROBBLE_CAP_SECS: u32 = 240;       // 4-minute cap

/// Whether a listen qualifies as a play: track longer than 30 s AND listened for at
/// least half its length, or 4 minutes, whichever comes first. Shared by app + DAP so
/// the capture rule is identical everywhere.
pub fn qualifies(track_len_secs: u32, listened_secs: u32) -> bool {
    track_len_secs > SCROBBLE_MIN_TRACK_SECS
        && listened_secs >= core::cmp::min(track_len_secs / 2, SCROBBLE_CAP_SECS)
}
```

### Recording API (`model.rs`)

The model is policy-free; the std head decides a play qualified (via `qualifies`) and
calls `record`. `record` appends to `events` and updates `index` incrementally.

```rust
impl History {
    pub fn new() -> Self;                         // empty
    pub fn from_events(events: Vec<PlayEvent>) -> Self;  // load path: build index
    pub fn record(&mut self, event: PlayEvent);   // append + update aggregate
    pub fn events(&self) -> &[PlayEvent];
    pub fn len(&self) -> usize;
    pub fn is_empty(&self) -> bool;
    /// Drop events strictly older than `cutoff` (DAP storage bound; default keeps all).
    pub fn prune_before(&mut self, cutoff_unix_secs: u64) -> usize;
}
```

### Statistics queries (`stats.rs`) - pure over the log + in-memory index

Track-level queries live in the crate (it only knows `TrackRef`). Entity rollups by
artist/album/genre are the std `Library` facade's job (it has the catalog, D2/D8); the
crate provides the windowing primitive the facade groups over.

```rust
/// A half-open time window over `started_at` (Unix secs). `TimeWindow::ALL` = everything.
pub struct TimeWindow { pub from: u64, pub to: u64 }

/// Most-recent-first, consecutive duplicates of the same track collapsed. O(events) tail.
pub fn recently_played(&self, limit: usize) -> Vec<&PlayEvent>;

/// The Time Capsule query: events whose month/day are within +/- `window_days` of the
/// given (month, day), across ALL years, most-recent-first. The caller derives month/day
/// from "today" and selects which prior year(s) to surface ("1 year ago", "3 years ago").
pub fn played_around(&self, month: u8, day: u8, window_days: u8) -> Vec<&PlayEvent>;

/// O(1) per-track aggregates from the index.
pub fn play_count(&self, track: &TrackRef) -> u32;
pub fn track_stat(&self, track: &TrackRef) -> Option<&TrackStat>;

/// Top tracks by play count within a window (the charts' track-level primitive).
pub fn top_tracks(&self, window: TimeWindow, limit: usize) -> Vec<(TrackRef, u32)>;

/// Every event in a window, for the facade to roll up by artist/album/genre.
pub fn events_in(&self, window: TimeWindow) -> impl Iterator<Item = &PlayEvent>;

/// Listening totals in a window: qualified plays, listening ms, distinct tracks.
pub fn totals(&self, window: TimeWindow) -> Totals;
pub struct Totals { pub plays: u32, pub listened_ms: u64, pub distinct_tracks: u32 }

/// Skip rate in a window (skips / (plays + skips)), for a future "skip insights" view.
pub fn skip_rate(&self, window: TimeWindow) -> f32;
```

### Binary append-codec (`codec.rs`) - D6 primary format

A compact, fixed-layout, little-endian append format. One event ≈ 25 bytes raw
(`TrackRef` = 12, `started_at` = 8, `ms_played` = 4, `flags` = 1, `audio_key`
present-flag + optional 8), or ≈ 20 bytes if `started_at` is stored as a varint delta
from the previous (time-ordered) event. A small file header carries a magic + format
version for forward-compat. Append is O(1) (seek to end, write one record); the std head
owns the file handle.

```rust
pub const HISTORY_MAGIC: [u8; 4] = *b"SAH1";

/// Serialize one event to a caller-provided buffer (append path). Returns bytes written.
pub fn encode_event(ev: &PlayEvent, out: &mut [u8]) -> Result<usize, CodecError>;
/// Parse a full log body (after the header) into events. Lenient: a trailing truncated
/// record (crash mid-append) is dropped, not fatal.
pub fn decode_events(bytes: &[u8]) -> Result<Vec<PlayEvent>, CodecError>;
/// The file header writer/reader (magic + version).
pub fn write_header(out: &mut Vec<u8>);
pub fn read_header(bytes: &[u8]) -> Result<usize, CodecError>; // returns body offset
```

serde-JSON(L) export (behind the `serde` feature) is for interop/backup only, mirroring
ListenBrainz/Maloja's one-listen-per-line export; it is not the hot path.

### Errors (`error.rs`)

Hand-rolled enums implementing `core::error::Error` (no `thiserror`, per core
convention): `CodecError { Truncated, BadMagic, UnknownVersion, Malformed }`.

---

## Persistence seam (std head - SP2 preview, not built in SP1)

The crate does no file IO. The std `Library` head owns an injected persister trait
modeled on `ScanStatePersister` (atomic temp-file write + fsync + rename; append for the
hot path):

```rust
pub trait HistoryPersister: Send + Sync {
    fn load(&self) -> std::io::Result<Vec<u8>>;        // whole log body (-> from_events)
    fn append(&self, record: &[u8]) -> std::io::Result<()>;  // one encoded event, O(1)
    fn rewrite(&self, full: &[u8]) -> std::io::Result<()>;   // atomic full rewrite (prune)
}
```

Load path: read bytes -> `decode_events` -> `History::from_events` (builds the aggregate
index in memory). Record path: `History::record` + `encode_event` + `persister.append`.
Prune/compaction: `prune_before` + re-encode + `persister.rewrite`. The config path lives
entirely in the app (SP2), never in the crate.

## `Library` facade integration (SP2 preview)

`soul-audio-history` becomes a dep of `soul-audio-library`; `Library`/`LibraryStore` gain
delegate methods that resolve `TrackRef`s under the repo lock exactly as `resolve_playlist`
does, rolling track-level results up to artist/album/genre via the catalog:

```rust
fn record_play(&self, event: PlayEvent);                 // append + persist
fn recently_played(&self, limit: usize) -> Vec<ResolvedPlay>;   // TrackRef -> live track
fn time_capsule(&self, today: (u8, u8), window_days: u8) -> Vec<ResolvedPlay>;
fn top_artists(&self, window: TimeWindow, limit: usize) -> Vec<(ArtistKey, u32)>;
fn top_albums(&self, window: TimeWindow, limit: usize) -> Vec<(AlbumKey, u32)>;
fn top_genres(&self, window: TimeWindow, limit: usize) -> Vec<(GenreKey, u32)>;
fn listening_totals(&self, window: TimeWindow) -> Totals;
```

(`ResolvedPlay` = a play whose `TrackRef` resolved to a current track view, or a
"missing/removed" marker - reusing the `RefHit` pattern so a deleted track degrades
gracefully rather than bloating events with strings.)

---

## Testing

All pure and deterministic - feed synthetic events, assert outputs; no clock, no IO.

- **Query correctness:** `recently_played` ordering + consecutive-dedup; `played_around`
  date-window selection across year boundaries; `top_tracks`/`totals` within a window;
  `play_count`/`track_stat` equal a from-scratch replay of the log (index-never-drifts
  invariant); `skip_rate`.
- **Threshold:** `qualifies` truth table - a 20 s track never counts; a 6-min track at
  3 min counts; a 60-min mix at 4 min counts; just-under boundaries reject.
- **Codec:** `encode`/`decode` round-trip for every field incl. `audio_key` present/absent;
  a truncated trailing record decodes the prefix and drops the tail (crash-safety); bad
  magic / unknown version rejected.
- **serde (feature on):** JSON round-trip; lenient-deserialize (unknown + malformed
  fields skipped, additive field absent round-trips byte-identical) - copied from the
  playlist model tests.
- **No-alloc read path:** a counting-allocator test asserting the DAP read/query path
  does not allocate beyond the result `Vec` (mirrors `architecture-tests/no_alloc.rs`).

## Gates checklist (must all pass before merge)

1. `crates/soul-audio-history` with `edition/rust-version/license.workspace` + `[lints] workspace = true`.
2. Add to **both** `members` and `default-members` in the root `Cargo.toml`.
3. `lib.rs` header exactly as above; `extern crate alloc`.
4. `[features] default = []; serde = ["dep:serde", "soul-audio-catalog/serde"]`; serde dep `default-features=false, features=["derive","alloc"]`; only normal dep `soul-audio-catalog`.
5. Add `("soul-audio-history", Tier::NoStdAlloc)` to `architecture-tests` `tiers.rs` MANIFEST + a line in `docs/ARCHITECTURE.md §3`.
6. Add `"soul-audio-history"` to `gate.rs` `SHARED_CRATES` (shared no_std feeding the DAP build).
7. Add `thumbv7em-none-eabihf` cross-build lines (`--no-default-features` and `--features serde`) to `xtask/src/main.rs::verify`, copying the playlist block.
8. Hand-rolled error enums (`core::error::Error`), not `thiserror`; timestamps are caller-supplied integers (no `Clock` trait).
9. `cargo xtask verify` green (fmt + clippy -D warnings + rustdoc + tests + the thumbv7em cross-builds); Conventional Commits; no em dashes; no AI/attribution trailers.

## Deferred / YAGNI (not in SP1)

- **Monthly partitioning / columnar compression** - unnecessary at sub-MB/year; one append
  file + in-memory aggregate is enough. `prune_before` covers the DAP's bound.
- **Old-event compaction to per-month summaries** - only if a device ever needs it.
- **Artist-entity-id rollup swap** - the facade adopts it when core merges artist entity
  IDs; no change to stored events (D8).
- **Skip-insights / listening-trends UI** - the data (`skip_rate`, `totals`) is there;
  surfacing is a later app concern.

## Out of scope (separate specs)

- **SP2** - app/host/backend wiring, the capture point (record on now-playing advance past
  threshold), the config path + `HistoryPersister` impl, `State` accessors.
- **SP3** - the responsive bento Home page (Recently Played, Time Capsule, Random, Genre,
  crate-digging), its layout, and the Random/Genre sections (which need no history).
