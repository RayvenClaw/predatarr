//! Converting MPEG-4 part 2 (XviD, DivX) video to H.264 for the player (docs/specs/streaming.md §17).
//! The pictures of one segment are decoded from the keyframe before it and encoded again; the first
//! picture of the segment is an IDR picture, so a segment stands alone.

use std::sync::{Arc, OnceLock};

use bytes::Bytes;
use tokio::sync::Semaphore;

use super::avc;
use crate::codec::h264enc::{EncoderConfig, H264Encoder};
use crate::codec::mpeg4::Mpeg4Decoder;
use crate::codec::{Frame, MAX_PIXELS};

/// Target length of a segment of converted video.
pub const SEGMENT_MS: u64 = 4000;
/// The fixed quantiser of the output (§17.2).
pub const QP: u8 = 26;
/// Frame rates above this are refused.
pub const MAX_FPS: u32 = 60;
/// The most source pictures decoded for one segment (a long GOP plus the segment itself).
pub const MAX_DECODED: usize = 1500;
/// Pictures the decoder holds back (B-frame reordering) beyond the last one wanted.
const LAG: usize = 4;

/// Why a video cannot be converted, or a segment of it could not be.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum ConvertError {
    #[error("{0}")]
    Unsupported(&'static str),
    #[error("the video could not be decoded: {0}")]
    Decode(String),
    #[error("the video could not be encoded: {0}")]
    Encode(String),
}

/// How many conversions run at once: half the cores, at least one, at most eight (§17.4).
fn jobs() -> &'static Semaphore {
    static JOBS: OnceLock<Semaphore> = OnceLock::new();
    JOBS.get_or_init(|| {
        let cores = std::thread::available_parallelism().map_or(2, usize::from);
        Semaphore::new((cores / 2).clamp(1, 8))
    })
}

/// What is known about a stream to be converted once its first keyframe was decoded.
#[derive(Debug, Clone)]
pub struct Prepared {
    pub width: u32,
    pub height: u32,
    /// The `avcC` record of the output.
    pub avcc: Vec<u8>,
    config: Arc<Vec<u8>>,
    fps_num: u32,
    fps_den: u32,
}

impl Prepared {
    /// Looks at the first keyframe: its size decides the output's, and the encoder's parameter sets
    /// become the `avcC` record. `config` is the codec's own configuration (the AVI stream-format
    /// extra data), `fps` the frame rate as numerator and denominator.
    pub fn new(config: &[u8], first_key: &[u8], fps_num: u32, fps_den: u32) -> Result<Prepared, ConvertError> {
        if fps_num == 0 || fps_den == 0 || fps_num.checked_div(fps_den).is_none_or(|f| f > MAX_FPS) {
            return Err(ConvertError::Unsupported("a frame rate above 60 pictures per second"));
        }
        let mut dec = Mpeg4Decoder::with_config(config).map_err(|e| ConvertError::Decode(e.to_string()))?;
        let mut frames = dec.decode(first_key).map_err(|e| ConvertError::Decode(e.to_string()))?;
        frames.extend(dec.flush());
        let f = frames.first().ok_or(ConvertError::Decode("no picture in the first keyframe".into()))?;
        let (width, height) = (f.width, f.height);
        if width.checked_mul(height).is_none_or(|p| p > MAX_PIXELS) {
            return Err(ConvertError::Unsupported("a picture larger than 1920x1088"));
        }
        let enc = encoder(width, height, fps_num, fps_den)?;
        let avcc = avc::build_avcc(&[enc.sps()], &[enc.pps()])
            .ok_or_else(|| ConvertError::Encode("the parameter sets are not valid".into()))?;
        Ok(Prepared { width, height, avcc, config: Arc::new(config.to_vec()), fps_num, fps_den })
    }
}

fn encoder(width: u32, height: u32, fps_num: u32, fps_den: u32) -> Result<H264Encoder, ConvertError> {
    H264Encoder::new(&EncoderConfig { width, height, fps_num, fps_den, qp: QP })
        .map_err(|e| ConvertError::Encode(e.to_string()))
}

/// The decoded pictures a segment needs. The ones before it are only counted: a file of tiny skipped
/// pictures decodes each to a full copy, gigabytes for a few kilobytes of input.
struct Wanted<T> {
    skip: usize,
    seen: usize,
    frames: Vec<T>,
}

impl<T> Wanted<T> {
    fn add(&mut self, pictures: impl IntoIterator<Item = T>) {
        for picture in pictures {
            if self.seen >= self.skip {
                self.frames.push(picture);
            }
            self.seen = self.seen.saturating_add(1);
        }
    }
}

/// Decodes `packets` (the first is a keyframe) and encodes the pictures `skip .. skip + take` as
/// H.264, each as a length-prefixed access unit; the first is an IDR picture. Pictures the decoder
/// could not produce repeat the last one, so there are always `take`.
fn convert_blocking(
    p: &Prepared,
    packets: &[Bytes],
    skip: usize,
    take: usize,
    at_end: bool,
) -> Result<Vec<Vec<u8>>, ConvertError> {
    let want = skip.saturating_add(take);
    let mut dec = Mpeg4Decoder::with_config(&p.config).map_err(|e| ConvertError::Decode(e.to_string()))?;
    let mut wanted = Wanted { skip, seen: 0, frames: Vec::with_capacity(take.min(MAX_DECODED)) };
    for packet in packets {
        // A damaged picture is skipped: the decoder repeats the last one for the next packet.
        if let Ok(out) = dec.decode(packet) {
            wanted.add(out);
        }
        if wanted.seen >= want {
            break;
        }
    }
    if wanted.seen < want && at_end {
        wanted.add(dec.flush());
    }
    let frames = wanted.frames;
    let mut enc = encoder(p.width, p.height, p.fps_num, p.fps_den)?;
    let mut out = Vec::with_capacity(take);
    let mut last: Option<&Frame> = None;
    for k in 0..take {
        let frame = frames.get(k).or(last).ok_or(ConvertError::Decode("no picture decoded".into()))?;
        if frame.width != p.width || frame.height != p.height || !frame.is_consistent() {
            return Err(ConvertError::Decode("the picture size changed".into()));
        }
        last = Some(frame);
        let e = enc.encode(frame, k == 0).map_err(|e| ConvertError::Encode(e.to_string()))?;
        out.push(e.avcc);
    }
    Ok(out)
}

/// The pictures `skip .. skip + take` of the stream that starts at `packets[0]` (a keyframe), as H.264.
/// Runs on the blocking pool and waits for a free conversion slot first.
pub async fn convert(
    p: &Prepared,
    packets: Vec<Bytes>,
    skip: usize,
    take: usize,
    at_end: bool,
) -> Result<Vec<Vec<u8>>, ConvertError> {
    if packets.len() > MAX_DECODED || take == 0 || take > MAX_DECODED {
        return Err(ConvertError::Unsupported("a segment with too many pictures"));
    }
    let slot = jobs().acquire().await.map_err(|_| ConvertError::Encode("shutting down".into()))?;
    let p = p.clone();
    crate::panics::blocking(move || {
        // Held by the work: a client that leaves does not stop it, so the slot must not free up.
        let _slot = slot;
        convert_blocking(&p, &packets, skip, take, at_end)
    })
    .await
    .ok_or_else(|| ConvertError::Encode("the conversion failed".into()))?
}

/// How many extra packets to feed past the last wanted picture so reordered ones come out.
pub fn lag() -> usize {
    LAG
}

#[cfg(test)]
mod tests {
    use super::Wanted;

    #[test]
    fn pictures_before_the_segment_are_counted_not_kept() {
        let mut w = Wanted { skip: 3, seen: 0, frames: Vec::new() };
        w.add([0, 1]);
        w.add([2, 3]);
        w.add([4]);
        assert_eq!((w.seen, w.frames), (5, vec![3, 4]));
    }
}
