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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{PlayEvent, PlayFlags, TrackRef};
    use alloc::vec;
    use alloc::vec::Vec;

    fn ev(uid: u32, at: u64, ms: u32, flags: u8, key: Option<u64>) -> PlayEvent {
        PlayEvent {
            track: TrackRef {
                source_uid: 0xdead_beef_0000_0001,
                uid,
            },
            started_at: at,
            ms_played: ms,
            flags: PlayFlags(flags),
            audio_key: key,
        }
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
            ev(
                2,
                1_623_844_800,
                60_000,
                PlayFlags::SKIPPED,
                Some(0x0123_4567_89ab_cdef),
            ),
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
        assert_eq!(
            encode_event(&e, &mut small).unwrap_err(),
            CodecError::Truncated
        );
    }
}
