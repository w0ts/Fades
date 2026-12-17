//! The buffer size a stream opens with: asked of the audio library, or set
//! by the app on the device itself (`Config::session_buffer`, the iPad's
//! audio session). The library holds an iPad to 256 frames and more, while
//! the session itself goes lower.

use cpal::BufferSize;

/// The smallest buffer offered when the app sets it on the device itself,
/// in the device's frames: the device may give more.
pub const SESSION_FLOOR: u32 = 64;

/// How the stream opens: the size asked of the library, the frames the
/// device runs at when known, and the range offered for the choice.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Choice {
    pub size: BufferSize,
    pub frames: Option<u32>,
    pub range: Option<(u32, u32)>,
}

/// `requested` frames (at the device's rate) on a device whose library
/// offers `range`; `session` sets the buffer on the device itself and
/// says what it got (called here, before the stream opens).
pub fn choose(
    range: Option<(u32, u32)>,
    requested: u32,
    session: Option<&dyn Fn(u32) -> u32>,
) -> Choice {
    if let Some(set) = session {
        let max = range.map_or(u32::MAX, |(_, max)| max);
        let got = set(requested.clamp(SESSION_FLOOR, max.max(SESSION_FLOOR)));
        return Choice {
            size: BufferSize::Default,
            frames: Some(got),
            range: range.map(|(_, max)| (SESSION_FLOOR, max.max(SESSION_FLOOR))),
        };
    }
    let size = range.map_or(BufferSize::Default, |(min, max)| {
        BufferSize::Fixed(requested.clamp(min, max))
    });
    let frames = match size {
        BufferSize::Fixed(n) => Some(n),
        BufferSize::Default => None,
    };
    Choice {
        size,
        frames,
        range,
    }
}

#[cfg(test)]
mod tests {
    use std::cell::Cell;

    use super::*;

    #[test]
    fn the_library_gets_the_size_within_its_range() {
        let c = choose(Some((256, 4096)), 128, None);
        assert_eq!(c.size, BufferSize::Fixed(256));
        assert_eq!((c.frames, c.range), (Some(256), Some((256, 4096))));
        let c = choose(None, 128, None);
        assert_eq!(
            (c.size, c.frames, c.range),
            (BufferSize::Default, None, None)
        );
    }

    #[test]
    fn a_session_sets_it_below_the_librarys_floor_and_says_what_it_got() {
        let asked = Cell::new(0);
        let set = |frames: u32| {
            asked.set(frames);
            frames.max(96)
        };
        let c = choose(Some((256, 4096)), 64, Some(&set));
        assert_eq!(asked.get(), 64);
        assert_eq!(c.size, BufferSize::Default, "the library leaves it alone");
        assert_eq!(c.frames, Some(96), "what the device gave");
        assert_eq!(c.range, Some((SESSION_FLOOR, 4096)));
        choose(Some((256, 4096)), 16, Some(&set));
        assert_eq!(asked.get(), SESSION_FLOOR, "never below the floor");
        choose(Some((256, 4096)), 9000, Some(&set));
        assert_eq!(asked.get(), 4096, "nor above the device's most");
    }
}
