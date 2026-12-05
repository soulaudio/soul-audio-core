//! The opt-in serde surface: a JSON round-trip and additive forward-compat.
#![cfg(feature = "serde")]

use soul_audio_history::{PlayEvent, PlayFlags, TrackRef};

fn ev(uid: u32, key: Option<u64>) -> PlayEvent {
    PlayEvent {
        track: TrackRef {
            source_uid: 0x00ab_cdef_0123_4567,
            uid,
        },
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
    let minimal =
        r#"{"track":"00abcdef01234567:7","started_at":1623758400,"ms_played":180000,"flags":1}"#;
    let back: PlayEvent = serde_json::from_str(minimal).unwrap();
    assert_eq!(back, e);
}
