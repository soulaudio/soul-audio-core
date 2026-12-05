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
        && listened_secs >= core::cmp::min(track_len_secs.div_ceil(2), SCROBBLE_CAP_SECS)
}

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
