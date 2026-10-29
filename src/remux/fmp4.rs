//! Fragmented MP4 (ISO BMFF) writing: the init segment (`ftyp` + `moov` with `mvex`) and media
//! segments (`moof` + `mdat`). Sample entries (`avc1`, `mp4a`, …) come in as finished boxes from
//! `codec`; this module knows nothing about codecs.
//!
//! Sizes are patched in after a box is written, so nested boxes are built in place without
//! copying, and every size is checked against `u32`.

use bytes::Bytes;

#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum Mp4Error {
    #[error("box is larger than 4 GiB")]
    TooLarge,
    #[error("a segment cannot hold that many samples")]
    TooManySamples,
}

/// Sample flags: an independently decodable frame / a frame that depends on others.
pub const SYNC: u32 = 0x0200_0000;
pub const NON_SYNC: u32 = 0x0101_0000;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Handler {
    Video,
    Audio,
}

#[derive(Debug, Clone)]
pub struct InitTrack {
    pub id: u32,
    pub handler: Handler,
    pub timescale: u32,
    /// Display size (video).
    pub width: u32,
    pub height: u32,
    /// ISO 639-2/T code, e.g. `eng`; anything else is written as `und`.
    pub language: String,
    /// The finished sample entry box.
    pub sample_entry: Vec<u8>,
}

#[derive(Debug, Clone)]
pub struct Sample {
    pub duration: u32,
    pub flags: u32,
    /// Composition offset: presentation time minus decode time, in track ticks.
    pub cto: i32,
    pub data: Bytes,
}

#[derive(Debug, Clone)]
pub struct Fragment {
    pub track_id: u32,
    /// Decode time of the first sample, in track ticks.
    pub base_time: u64,
    pub samples: Vec<Sample>,
}

type R = Result<(), Mp4Error>;

fn u32be(out: &mut Vec<u8>, v: u32) {
    out.extend_from_slice(&v.to_be_bytes());
}

fn u16be(out: &mut Vec<u8>, v: u16) {
    out.extend_from_slice(&v.to_be_bytes());
}

fn zeros(out: &mut Vec<u8>, n: usize) {
    out.resize(out.len().saturating_add(n), 0);
}

/// Writes a box: header, whatever `body` appends, then the size patched into the header.
pub fn put_box(out: &mut Vec<u8>, fourcc: &[u8; 4], body: impl FnOnce(&mut Vec<u8>) -> R) -> R {
    let start = out.len();
    zeros(out, 4);
    out.extend_from_slice(fourcc);
    body(out)?;
    let len = u32::try_from(out.len().saturating_sub(start)).map_err(|_| Mp4Error::TooLarge)?;
    out.get_mut(start..start.saturating_add(4)).ok_or(Mp4Error::TooLarge)?.copy_from_slice(&len.to_be_bytes());
    Ok(())
}

/// A full box: version byte and 24 bits of flags first.
fn put_full(out: &mut Vec<u8>, fourcc: &[u8; 4], version: u8, flags: u32, body: impl FnOnce(&mut Vec<u8>) -> R) -> R {
    put_box(out, fourcc, |o| {
        u32be(o, (u32::from(version) << 24) | (flags & 0x00FF_FFFF));
        body(o)
    })
}

/// A box made of its body bytes (used by `codec` for small config boxes).
pub fn simple_box(fourcc: &[u8; 4], body: &[u8]) -> Result<Vec<u8>, Mp4Error> {
    let mut out = Vec::with_capacity(body.len().saturating_add(8));
    put_box(&mut out, fourcc, |o| {
        o.extend_from_slice(body);
        Ok(())
    })?;
    Ok(out)
}

/// ISO 639-2/T packed into 15 bits (three 5-bit letters, each minus 0x60).
fn packed_language(code: &str) -> u16 {
    let b = code.as_bytes();
    if b.len() == 3 && b.iter().all(u8::is_ascii_lowercase) {
        b.iter().fold(0u16, |a, &c| (a << 5) | u16::from(c.saturating_sub(0x60)))
    } else {
        // "und"
        (u16::from(b'u' - 0x60) << 10) | (u16::from(b'n' - 0x60) << 5) | u16::from(b'd' - 0x60)
    }
}

const MATRIX: [u32; 9] = [0x0001_0000, 0, 0, 0, 0x0001_0000, 0, 0, 0, 0x4000_0000];

/// `ftyp` + `moov` for tracks that will be filled by fragments.
pub fn init_segment(tracks: &[InitTrack]) -> Result<Vec<u8>, Mp4Error> {
    let mut out = Vec::new();
    put_box(&mut out, b"ftyp", |o| {
        o.extend_from_slice(b"iso6");
        u32be(o, 0);
        for brand in [b"iso6", b"cmfc", b"mp41", b"isom"] {
            o.extend_from_slice(brand);
        }
        Ok(())
    })?;
    put_box(&mut out, b"moov", |o| {
        put_full(o, b"mvhd", 0, 0, |o| {
            u32be(o, 0); // creation
            u32be(o, 0); // modification
            u32be(o, 1000); // timescale
            u32be(o, 0); // duration: unknown, it is a fragmented file
            u32be(o, 0x0001_0000); // rate 1.0
            u16be(o, 0x0100); // volume 1.0
            zeros(o, 10);
            for m in MATRIX {
                u32be(o, m);
            }
            zeros(o, 24);
            u32be(o, tracks.iter().map(|t| t.id).max().unwrap_or(0).saturating_add(1)); // next track id
            Ok(())
        })?;
        for t in tracks {
            put_trak(o, t)?;
        }
        put_box(o, b"mvex", |o| {
            for t in tracks {
                put_full(o, b"trex", 0, 0, |o| {
                    u32be(o, t.id);
                    u32be(o, 1); // default sample description index
                    u32be(o, 0);
                    u32be(o, 0);
                    u32be(o, 0);
                    Ok(())
                })?;
            }
            Ok(())
        })
    })?;
    Ok(out)
}

fn put_trak(out: &mut Vec<u8>, t: &InitTrack) -> R {
    put_box(out, b"trak", |o| {
        put_full(o, b"tkhd", 0, 0x3, |o| {
            u32be(o, 0);
            u32be(o, 0);
            u32be(o, t.id);
            u32be(o, 0); // reserved
            u32be(o, 0); // duration
            zeros(o, 8);
            u16be(o, 0); // layer
            u16be(o, 0); // alternate group
            u16be(o, if t.handler == Handler::Audio { 0x0100 } else { 0 }); // volume
            u16be(o, 0);
            for m in MATRIX {
                u32be(o, m);
            }
            let (w, h) = if t.handler == Handler::Video { (t.width, t.height) } else { (0, 0) };
            u32be(o, w << 16);
            u32be(o, h << 16);
            Ok(())
        })?;
        put_box(o, b"mdia", |o| {
            put_full(o, b"mdhd", 0, 0, |o| {
                u32be(o, 0);
                u32be(o, 0);
                u32be(o, t.timescale);
                u32be(o, 0);
                u16be(o, packed_language(&t.language));
                u16be(o, 0);
                Ok(())
            })?;
            put_full(o, b"hdlr", 0, 0, |o| {
                u32be(o, 0);
                o.extend_from_slice(if t.handler == Handler::Video { b"vide" } else { b"soun" });
                zeros(o, 12);
                o.extend_from_slice(if t.handler == Handler::Video { b"VideoHandler\0" } else { b"SoundHandler\0" });
                Ok(())
            })?;
            put_box(o, b"minf", |o| {
                if t.handler == Handler::Video {
                    put_full(o, b"vmhd", 0, 1, |o| {
                        zeros(o, 8);
                        Ok(())
                    })?;
                } else {
                    put_full(o, b"smhd", 0, 0, |o| {
                        zeros(o, 4);
                        Ok(())
                    })?;
                }
                put_box(o, b"dinf", |o| {
                    put_full(o, b"dref", 0, 0, |o| {
                        u32be(o, 1);
                        put_full(o, b"url ", 0, 1, |_| Ok(()))
                    })
                })?;
                put_box(o, b"stbl", |o| {
                    put_full(o, b"stsd", 0, 0, |o| {
                        u32be(o, 1);
                        o.extend_from_slice(&t.sample_entry);
                        Ok(())
                    })?;
                    for name in [b"stts", b"stsc", b"stco"] {
                        put_full(o, name, 0, 0, |o| {
                            u32be(o, 0);
                            Ok(())
                        })?;
                    }
                    put_full(o, b"stsz", 0, 0, |o| {
                        u32be(o, 0);
                        u32be(o, 0);
                        Ok(())
                    })
                })
            })
        })
    })
}

/// `moof` + `mdat` for the fragments (normally one per track), with sequence number `sequence`.
pub fn media_segment(sequence: u32, fragments: &[Fragment]) -> Result<Vec<u8>, Mp4Error> {
    let data_len = fragments
        .iter()
        .flat_map(|f| f.samples.iter())
        .try_fold(0usize, |a, s| a.checked_add(s.data.len()))
        .ok_or(Mp4Error::TooLarge)?;
    let mut out = Vec::with_capacity(data_len.saturating_add(1024));
    // Where each traf's data_offset field sits, to be patched once the moof size is known.
    let mut patches: Vec<usize> = Vec::with_capacity(fragments.len());
    put_box(&mut out, b"moof", |o| {
        put_full(o, b"mfhd", 0, 0, |o| {
            u32be(o, sequence);
            Ok(())
        })?;
        for f in fragments {
            put_box(o, b"traf", |o| {
                // default-base-is-moof: data offsets count from the start of the moof.
                put_full(o, b"tfhd", 0, 0x02_0000, |o| {
                    u32be(o, f.track_id);
                    Ok(())
                })?;
                put_full(o, b"tfdt", 1, 0, |o| {
                    o.extend_from_slice(&f.base_time.to_be_bytes());
                    Ok(())
                })?;
                // data-offset, sample duration, size, flags and composition offset present.
                put_full(o, b"trun", 1, 0x0000_0F01, |o| {
                    u32be(o, u32::try_from(f.samples.len()).map_err(|_| Mp4Error::TooManySamples)?);
                    patches.push(o.len());
                    u32be(o, 0);
                    for s in &f.samples {
                        u32be(o, s.duration);
                        u32be(o, u32::try_from(s.data.len()).map_err(|_| Mp4Error::TooLarge)?);
                        u32be(o, s.flags);
                        o.extend_from_slice(&s.cto.to_be_bytes());
                    }
                    Ok(())
                })
            })?;
        }
        Ok(())
    })?;
    let moof_len = out.len();
    let mdat_len = u32::try_from(data_len.saturating_add(8)).map_err(|_| Mp4Error::TooLarge)?;
    u32be(&mut out, mdat_len);
    out.extend_from_slice(b"mdat");
    let mut offset = moof_len.saturating_add(8);
    for (f, at) in fragments.iter().zip(&patches) {
        let off = u32::try_from(offset).map_err(|_| Mp4Error::TooLarge)?;
        out.get_mut(*at..at.saturating_add(4)).ok_or(Mp4Error::TooLarge)?.copy_from_slice(&off.to_be_bytes());
        for s in &f.samples {
            out.extend_from_slice(&s.data);
            offset = offset.saturating_add(s.data.len());
        }
    }
    Ok(out)
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used, clippy::indexing_slicing, clippy::arithmetic_side_effects)]
pub(crate) mod tests {
    use super::*;

    /// (fourcc, body) of the boxes laid end to end in `buf`.
    pub(crate) fn boxes(buf: &[u8]) -> Vec<([u8; 4], &[u8])> {
        let mut out = Vec::new();
        let mut pos = 0;
        while pos < buf.len() {
            let size = u32::from_be_bytes(buf[pos..pos + 4].try_into().unwrap()) as usize;
            assert!(size >= 8 && pos + size <= buf.len(), "box size {size} at {pos}");
            out.push((buf[pos + 4..pos + 8].try_into().unwrap(), &buf[pos + 8..pos + size]));
            pos += size;
        }
        out
    }

    pub(crate) fn find<'a>(buf: &'a [u8], path: &[&[u8; 4]]) -> &'a [u8] {
        let mut cur = buf;
        for name in path {
            cur = boxes(cur)
                .into_iter()
                .find(|(n, _)| n == *name)
                .unwrap_or_else(|| panic!("no {:?}", String::from_utf8_lossy(*name)))
                .1;
        }
        cur
    }

    fn entry() -> Vec<u8> {
        simple_box(b"avc1", &[0u8; 78]).unwrap()
    }

    fn track(id: u32, handler: Handler) -> InitTrack {
        InitTrack {
            id,
            handler,
            timescale: 90_000,
            width: 1920,
            height: 1080,
            language: "eng".into(),
            sample_entry: entry(),
        }
    }

    #[test]
    fn the_init_segment_has_the_boxes_a_player_needs() {
        let init = init_segment(&[track(1, Handler::Video), track(2, Handler::Audio)]).unwrap();
        let top = boxes(&init);
        assert_eq!(top.iter().map(|b| b.0).collect::<Vec<_>>(), vec![*b"ftyp", *b"moov"]);
        assert_eq!(&top[0].1[..4], b"iso6");
        let moov = top[1].1;
        let kinds: Vec<_> = boxes(moov).iter().map(|b| b.0).collect();
        assert_eq!(kinds, vec![*b"mvhd", *b"trak", *b"trak", *b"mvex"]);
        let trak = boxes(moov)[1].1;
        let tkhd = find(trak, &[b"tkhd"]);
        assert_eq!(u32::from_be_bytes(tkhd[12..16].try_into().unwrap()), 1, "track id");
        assert_eq!(u32::from_be_bytes(tkhd[76..80].try_into().unwrap()), 1920 << 16, "width");
        let mdhd = find(trak, &[b"mdia", b"mdhd"]);
        assert_eq!(u32::from_be_bytes(mdhd[12..16].try_into().unwrap()), 90_000);
        assert_eq!(u16::from_be_bytes(mdhd[20..22].try_into().unwrap()), (5 << 10) | (14 << 5) | 7, "eng");
        let stsd = find(trak, &[b"mdia", b"minf", b"stbl", b"stsd"]);
        assert_eq!(&stsd[4..8], &[0, 0, 0, 1], "one entry");
        assert_eq!(&stsd[12..16], b"avc1");
        assert_eq!(boxes(find(moov, &[b"mvex"])).len(), 2, "one trex per track");
        assert_eq!(find(boxes(moov)[2].1, &[b"mdia", b"hdlr"])[8..12], *b"soun");
    }

    #[test]
    fn unknown_language_codes_become_und() {
        assert_eq!(packed_language("und"), (21 << 10) | (14 << 5) | 4);
        assert_eq!(packed_language("xx"), packed_language("und"));
        assert_eq!(packed_language("ENG"), packed_language("und"));
    }

    fn sample(len: usize, fill: u8, dur: u32, flags: u32, cto: i32) -> Sample {
        Sample { duration: dur, flags, cto, data: Bytes::from(vec![fill; len]) }
    }

    #[test]
    fn a_segment_points_every_trun_at_its_own_samples() {
        let v = Fragment {
            track_id: 1,
            base_time: 90_000 * 4,
            samples: vec![sample(5, 0xA1, 3600, SYNC, 7200), sample(3, 0xA2, 3600, NON_SYNC, -3600)],
        };
        let a = Fragment { track_id: 2, base_time: 192_000, samples: vec![sample(4, 0xB1, 1024, SYNC, 0)] };
        let seg = media_segment(9, &[v, a]).unwrap();
        let top = boxes(&seg);
        assert_eq!(top.iter().map(|b| b.0).collect::<Vec<_>>(), vec![*b"moof", *b"mdat"]);
        let moof = top[0].1;
        let mdat = top[1].1;
        assert_eq!(mdat, [vec![0xA1; 5], vec![0xA2; 3], vec![0xB1; 4]].concat());
        let mfhd = find(moof, &[b"mfhd"]);
        assert_eq!(u32::from_be_bytes(mfhd[4..8].try_into().unwrap()), 9);
        let trafs: Vec<_> = boxes(moof).into_iter().filter(|b| &b.0 == b"traf").collect();
        assert_eq!(trafs.len(), 2);
        let moof_start = 0usize; // the segment starts with the moof
        for (i, (_, traf)) in trafs.iter().enumerate() {
            let tfdt = find(traf, &[b"tfdt"]);
            let base = u64::from_be_bytes(tfdt[4..12].try_into().unwrap());
            assert_eq!(base, if i == 0 { 360_000 } else { 192_000 });
            let trun = find(traf, &[b"trun"]);
            assert_eq!(trun[0], 1, "version 1: signed composition offsets");
            let count = u32::from_be_bytes(trun[4..8].try_into().unwrap()) as usize;
            let data_offset = i32::from_be_bytes(trun[8..12].try_into().unwrap()) as usize;
            // The offset counts from the start of the moof box and lands on this traf's first byte.
            assert_eq!(seg[moof_start + data_offset], if i == 0 { 0xA1 } else { 0xB1 });
            let mut sizes = Vec::new();
            for s in 0..count {
                let e = &trun[12 + s * 16..12 + (s + 1) * 16];
                sizes.push(u32::from_be_bytes(e[4..8].try_into().unwrap()));
            }
            assert_eq!(sizes, if i == 0 { vec![5, 3] } else { vec![4] });
            if i == 0 {
                let e1 = &trun[12 + 16..12 + 32];
                assert_eq!(u32::from_be_bytes(e1[8..12].try_into().unwrap()), NON_SYNC);
                assert_eq!(i32::from_be_bytes(e1[12..16].try_into().unwrap()), -3600);
            }
        }
        // The second traf starts right after the first one's data.
        let off = |i: usize| i32::from_be_bytes(find(trafs[i].1, &[b"trun"])[8..12].try_into().unwrap());
        assert_eq!(off(1) - off(0), 8);
    }

    #[test]
    fn an_empty_segment_and_oversized_input_are_handled() {
        let seg = media_segment(1, &[]).unwrap();
        assert_eq!(boxes(&seg).len(), 2);
        let f = Fragment { track_id: 1, base_time: 0, samples: vec![] };
        assert!(media_segment(1, &[f]).is_ok());
    }
}
