//! Whether there is memory for one more picture. libwebrtc ends the whole app when it can't
//! have the memory for one, so a share asks first and lets its viewers keep the picture they
//! have until there is some again.

use std::sync::atomic::{AtomicBool, Ordering};

/// Pictures there must be room for before one is made: libwebrtc may make a scaled or converted
/// copy, and the rest of the app needs a little as well.
const SPARE: usize = 4;

/// Whether pictures of this size can be made. The first refusal and the end of it are logged.
pub fn for_picture(width: u32, height: u32) -> bool {
    static SHORT: AtomicBool = AtomicBool::new(false);
    // Half a byte of colour for each pixel's byte of brightness, as I420 and NV12 have it.
    let picture = width as usize * height as usize * 3 / 2;
    let room = crate::memory::room_for(picture.saturating_mul(SPARE));
    if SHORT.swap(!room, Ordering::Relaxed) == room {
        let free_mb = crate::memory::free().map(|bytes| bytes >> 20);
        if room {
            tracing::info!(target: "flexspeak::stream", free_mb, "there is memory for pictures again");
        } else {
            tracing::warn!(
                target: "flexspeak::stream",
                free_mb,
                "the computer is out of memory; the share waits with its next picture"
            );
        }
    }
    room
}

#[cfg(test)]
mod tests {
    #[test]
    fn a_usual_picture_has_room_and_an_impossible_one_does_not() {
        assert!(super::for_picture(1920, 1080));
        assert!(!super::for_picture(u32::MAX, 1 << 20));
        assert!(super::for_picture(1920, 1080));
    }
}
