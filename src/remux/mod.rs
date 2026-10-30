//! Turns a Matroska file into HLS with fragmented MP4 segments, copying the compressed video and
//! audio unchanged (docs/specs/streaming.md §8). The input is untrusted, so the module forbids
//! `unsafe` and the constructs that panic on bad input.
#![forbid(unsafe_code)]
#![deny(clippy::unwrap_used, clippy::expect_used, clippy::indexing_slicing, clippy::arithmetic_side_effects)]

pub mod blocks;
pub mod codec;
pub mod ebml;
pub mod fmp4;
pub mod mkv;
pub mod mp4;
pub mod mp4stream;
pub mod playlist;
pub mod segmenter;
pub mod ts;
pub mod tscodec;
pub mod tsstream;
pub mod vtt;

/// The real Matroska files the tests run against (tests/fixtures/mkv/README).
#[cfg(test)]
pub(crate) mod fixtures {
    pub const H264: &[u8] = include_bytes!("../../tests/fixtures/mkv/h264_aac_ac3_srt.mkv");
    pub const HEVC: &[u8] = include_bytes!("../../tests/fixtures/mkv/hevc_opus.mkv");
    pub const AV1: &[u8] = include_bytes!("../../tests/fixtures/mkv/av1_flac.mkv");
    pub const MP4_H264_FS: &[u8] = include_bytes!("../../tests/fixtures/mp4/h264_aac_faststart.mp4");
    pub const MP4_H264_END: &[u8] = include_bytes!("../../tests/fixtures/mp4/h264_aac_ac3_moovend.mp4");
    pub const MP4_HEVC: &[u8] = include_bytes!("../../tests/fixtures/mp4/hevc_eac3.mp4");
    pub const MP4_AV1: &[u8] = include_bytes!("../../tests/fixtures/mp4/av1_opus.mp4");
    pub const MOV_H264: &[u8] = include_bytes!("../../tests/fixtures/mp4/h264_aac.mov");
}
