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
