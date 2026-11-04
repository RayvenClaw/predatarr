//! Codecs written in Rust for the cases where repackaging cannot help: MPEG-4 part 2 (XviD, DivX) is
//! decoded and re-encoded as H.264, and AC-3, E-AC-3, MP3 and DTS sound is decoded and written as FLAC, so that a
//! browser can play them (docs/specs/streaming.md §17, §21, §23, §26, §28). The input is untrusted, so the module
//! forbids `unsafe` and the constructs that panic on bad input.
#![forbid(unsafe_code)]
#![deny(clippy::unwrap_used, clippy::expect_used, clippy::indexing_slicing, clippy::arithmetic_side_effects)]

pub mod mpeg4;

/// The largest picture (in pixels) that is converted; larger streams are refused.
pub const MAX_PIXELS: u32 = 1920 * 1088;

pub mod ac3;
pub mod dts;
pub mod eac3;
pub mod flac;
pub mod h264enc;
pub mod mp3;

/// One decoded picture: 8-bit I420 without padding. `y` is `width * height` bytes, `u` and `v` are
/// `(width / 2) * (height / 2)` each; `width` and `height` are even.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Frame {
    pub width: u32,
    pub height: u32,
    pub y: Vec<u8>,
    pub u: Vec<u8>,
    pub v: Vec<u8>,
}

impl Frame {
    /// A mid-grey picture, for tests and for concealing a lost picture before the first one.
    pub fn grey(width: u32, height: u32) -> Option<Frame> {
        if width == 0
            || height == 0
            || !width.is_multiple_of(2)
            || !height.is_multiple_of(2)
            || width.checked_mul(height)? > MAX_PIXELS
        {
            return None;
        }
        let luma = usize::try_from(width.checked_mul(height)?).ok()?;
        let chroma = luma / 4;
        Some(Frame { width, height, y: vec![128; luma], u: vec![128; chroma], v: vec![128; chroma] })
    }

    /// Whether the planes have the sizes the fields promise.
    pub fn is_consistent(&self) -> bool {
        let (Ok(w), Ok(h)) = (usize::try_from(self.width), usize::try_from(self.height)) else { return false };
        w.checked_mul(h) == Some(self.y.len())
            && self.u.len() == self.y.len() / 4
            && self.v.len() == self.u.len()
            && w.is_multiple_of(2)
            && h.is_multiple_of(2)
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used, clippy::indexing_slicing, clippy::arithmetic_side_effects)]
mod tests {
    use super::*;

    #[test]
    fn a_grey_frame_has_consistent_planes_and_odd_sizes_are_refused() {
        let f = Frame::grey(64, 48).unwrap();
        assert!(f.is_consistent());
        assert_eq!((f.y.len(), f.u.len(), f.v.len()), (3072, 768, 768));
        assert!(Frame::grey(63, 48).is_none());
        assert!(Frame::grey(0, 48).is_none());
        assert!(Frame::grey(4096, 4096).is_none());
    }
}
