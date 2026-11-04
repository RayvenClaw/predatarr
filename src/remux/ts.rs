//! MPEG transport stream container (docs/specs/streaming.md §15.2): packet framing with resync,
//! PAT/PMT, and PES reassembly with PTS/DTS. Pure functions over a byte window, so the same code
//! reads the head of a file for the stream tables and any later window the segmenter fetches.
//! The elementary stream details (NAL units, audio frames) are in `tscodec`.

// Offsets below index a slice whose length bounds them, and timestamps are 33-bit: no overflow.
#![allow(clippy::arithmetic_side_effects)]

use super::tscodec as es;

const SYNC: u8 = 0x47;

/// Timestamps are 33 bits at 90 kHz.
pub const WRAP: i64 = 1 << 33;
pub const CLOCK: i64 = 90_000;

/// How transport packets are laid out in a file: `size` bytes per packet, the sync byte `skip`
/// bytes into each (4 for M2TS, whose packets start with a timestamp).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Layout {
    pub size: usize,
    pub skip: usize,
}

impl Layout {
    /// The offset of the first packet start in `data` (resynchronising past garbage), or `None`
    /// when no run of sync bytes is found.
    pub fn first_packet(&self, data: &[u8]) -> Option<usize> {
        (0..self.size.min(data.len())).find(|&s| self.run_at(data, s, 5))
    }

    fn run_at(&self, data: &[u8], start: usize, n: usize) -> bool {
        (0..n).all(|k| {
            let at = start.saturating_add(k.saturating_mul(self.size)).saturating_add(self.skip);
            at >= data.len() || data.get(at) == Some(&SYNC)
        })
    }
}

/// Recognises the packet layout from the first bytes of a file.
pub fn detect(data: &[u8]) -> Option<Layout> {
    [Layout { size: 188, skip: 0 }, Layout { size: 192, skip: 4 }, Layout { size: 204, skip: 0 }]
        .into_iter()
        .find(|l| l.first_packet(data).is_some())
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Codec {
    H264,
    Hevc,
    Aac,
    Ac3,
    Eac3,
    /// DTS (and DTS-HD, whose core is played).
    Dts,
    Mp3,
    /// A stream type predecessors of this module cannot copy into fMP4; the string names it.
    Unsupported(&'static str),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EsInfo {
    pub pid: u16,
    pub stream_type: u8,
    pub codec: Codec,
    pub language: Option<String>,
}

impl EsInfo {
    pub fn is_video(&self) -> bool {
        matches!(self.codec, Codec::H264 | Codec::Hevc) || matches!(self.stream_type, 0x01 | 0x02 | 0x10 | 0xEA)
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Tables {
    pub streams: Vec<EsInfo>,
}

fn classify(stream_type: u8, descriptors: &[u8]) -> Codec {
    let has = |tag: u8| walk_descriptors(descriptors).any(|(t, _)| t == tag);
    match stream_type {
        0x1B => Codec::H264,
        0x24 => Codec::Hevc,
        0x0F => Codec::Aac,
        0x11 => Codec::Unsupported("AAC in LATM"),
        0x03 | 0x04 => Codec::Mp3,
        0x81 => Codec::Ac3,
        0x87 | 0x84 | 0xA1 => Codec::Eac3,
        0x01 | 0x02 | 0x10 => Codec::Unsupported("MPEG-1/2/4 video"),
        0xEA => Codec::Unsupported("VC-1"),
        0x82 | 0x85 | 0x86 | 0xA2 => Codec::Dts,
        0x83 | 0x80 => Codec::Unsupported("TrueHD or LPCM"),
        0x06 if has(0x7A) => Codec::Eac3,
        0x06 if has(0x6A) => Codec::Ac3,
        0x06 if has(0x7B) => Codec::Dts,
        0x06 => Codec::Unsupported("private data"),
        _ => Codec::Unsupported("unknown stream type"),
    }
}

fn walk_descriptors(mut d: &[u8]) -> impl Iterator<Item = (u8, &[u8])> {
    std::iter::from_fn(move || {
        let tag = *d.first()?;
        let len = usize::from(*d.get(1)?);
        let body = d.get(2..2usize.checked_add(len)?)?;
        d = d.get(2 + len..).unwrap_or_default();
        Some((tag, body))
    })
}

fn pid_of(h: &[u8]) -> Option<u16> {
    Some(u16::from_be_bytes([*h.first()? & 0x1F, *h.get(1)?]))
}

/// One transport packet's parts.
struct Packet<'a> {
    pid: u16,
    start: bool,
    scrambled: bool,
    payload: &'a [u8],
}

fn packet(raw: &[u8]) -> Option<Packet<'_>> {
    let b1 = *raw.get(1)?;
    let b3 = *raw.get(3)?;
    if b1 & 0x80 != 0 {
        return None; // transport error indicator
    }
    let pid = pid_of(raw.get(1..3)?)?;
    let mut at = 4usize;
    if b3 & 0x20 != 0 {
        at = at.checked_add(1)?.checked_add(usize::from(*raw.get(4)?))?;
    }
    let payload = if b3 & 0x10 != 0 { raw.get(at..)? } else { &[] };
    Some(Packet { pid, start: b1 & 0x40 != 0, scrambled: b3 & 0xC0 != 0, payload })
}

/// Iterates the 188-byte transport packets of `data` as `(offset of packet start, packet bytes)`.
/// A packet whose sync byte is missing makes the iterator resynchronise on the next run of sync
/// bytes; bytes skipped that way are lost, the rest of the stream still reads.
pub fn packets(data: &[u8], layout: Layout) -> impl Iterator<Item = (usize, &[u8])> {
    let mut pos = layout.first_packet(data).unwrap_or(data.len());
    std::iter::from_fn(move || {
        loop {
            let end = pos.checked_add(layout.size)?;
            if end > data.len() {
                return None;
            }
            if data.get(pos.checked_add(layout.skip)?) == Some(&SYNC) {
                let raw = data.get(pos.checked_add(layout.skip)?..pos.checked_add(layout.skip)?.checked_add(188)?)?;
                let at = pos;
                pos = end;
                return Some((at, raw));
            }
            // Lost sync: look for the next place with a run of sync bytes.
            let rest = data.get(pos..)?;
            pos = pos.checked_add(layout.first_packet(rest.get(1..)?)?.checked_add(1)?)?;
        }
    })
}

/// Reads PAT and PMT from the head of a file. Returns the elementary streams of the first program
/// that has a PMT in the window, in PMT order.
pub fn read_tables(data: &[u8], layout: Layout) -> Option<Tables> {
    let mut pmt_pid: Option<u16> = None;
    let mut sections: Vec<(u16, Vec<u8>)> = Vec::new();
    for (_, raw) in packets(data, layout) {
        let Some(p) = packet(raw) else { continue };
        let want = p.pid == 0 || Some(p.pid) == pmt_pid;
        if !want || !p.start {
            continue;
        }
        let pointer = usize::from(*p.payload.first()?);
        let section = p.payload.get(1usize.checked_add(pointer)?..)?;
        if p.pid == 0 && pmt_pid.is_none() {
            // table_id 0, then 5 header bytes, then 4-byte entries: program number + PMT pid.
            let len = usize::from(u16::from_be_bytes([*section.get(1)? & 0x0F, *section.get(2)?]));
            let body = section.get(8..3usize.checked_add(len)?.checked_sub(4)?)?;
            for e in body.as_chunks::<4>().0 {
                let program = u16::from_be_bytes([*e.first()?, *e.get(1)?]);
                if program != 0 {
                    pmt_pid = pid_of(e.get(2..4)?);
                    break;
                }
            }
        } else if Some(p.pid) == pmt_pid && *section.first()? == 2 {
            sections.push((p.pid, section.to_vec()));
            break;
        }
    }
    let (_, s) = sections.into_iter().next()?;
    let len = usize::from(u16::from_be_bytes([*s.get(1)? & 0x0F, *s.get(2)?]));
    let end = 3usize.checked_add(len)?.checked_sub(4)?;
    let info_len = usize::from(u16::from_be_bytes([*s.get(10)? & 0x0F, *s.get(11)?]));
    let mut at = 12usize.checked_add(info_len)?;
    let mut streams = Vec::new();
    while at.checked_add(5)? <= end {
        let stream_type = *s.get(at)?;
        let pid = pid_of(s.get(at + 1..at + 3)?)?;
        let es_len = usize::from(u16::from_be_bytes([*s.get(at + 3)? & 0x0F, *s.get(at + 4)?]));
        let desc = s.get(at + 5..(at + 5).checked_add(es_len)?)?;
        let language = walk_descriptors(desc)
            .find(|(t, b)| *t == 0x0A && b.len() >= 3)
            .and_then(|(_, b)| std::str::from_utf8(b.get(..3)?).ok().map(str::to_owned))
            .filter(|l| l.is_ascii());
        streams.push(EsInfo { pid, stream_type, codec: classify(stream_type, desc), language });
        at = (at + 5).checked_add(es_len)?;
    }
    // Private-data streams without a descriptor (ffmpeg writes AAC that way in M2TS mode) are
    // identified by their first frame.
    let private: Vec<u16> = streams
        .iter()
        .filter(|s| s.stream_type == 0x06 && matches!(s.codec, Codec::Unsupported(_)))
        .map(|s| s.pid)
        .collect();
    if !private.is_empty() {
        let units = pes_units(data, layout, &private);
        for s in streams.iter_mut().filter(|s| private.contains(&s.pid)) {
            if let Some(p) = units.iter().find(|p| p.pid == s.pid) {
                s.codec = if !es::adts_frames(&p.payload).0.is_empty() {
                    Codec::Aac
                } else if !es::ac3_frames(&p.payload).0.is_empty() {
                    Codec::Ac3
                } else if !es::dts_units(&p.payload).0.is_empty() {
                    Codec::Dts
                } else if !es::mp3_frames(&p.payload).0.is_empty() {
                    Codec::Mp3
                } else {
                    s.codec
                };
            }
        }
    }
    Some(Tables { streams })
}

/// A PES packet: the access unit(s) of one elementary stream with their timestamps.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Pes {
    pub pid: u16,
    /// Offset in the window of the transport packet that starts this PES.
    pub pos: usize,
    /// Raw 33-bit timestamps (not unwrapped).
    pub pts: Option<u64>,
    pub dts: Option<u64>,
    pub payload: Vec<u8>,
    /// False for the last PES of a window: it may be cut off.
    pub complete: bool,
    pub scrambled: bool,
}

fn timestamp(b: &[u8]) -> Option<u64> {
    let v = |i: usize| b.get(i).copied().map(u64::from);
    Some(((v(0)? >> 1) & 7) << 30 | v(1)? << 22 | (v(2)? >> 1) << 15 | v(3)? << 7 | v(4)? >> 1)
}

fn parse_pes(pid: u16, pos: usize, buf: Vec<u8>, complete: bool, scrambled: bool) -> Option<Pes> {
    if buf.get(..3)? != [0, 0, 1] {
        return None;
    }
    let flags = *buf.get(7)? >> 6;
    let header = usize::from(*buf.get(8)?);
    let pts = (flags & 2 != 0).then(|| timestamp(buf.get(9..14)?)).flatten();
    let dts = if flags == 3 { timestamp(buf.get(14..19)?) } else { pts };
    let payload = buf.get(9usize.checked_add(header)?..)?.to_vec();
    Some(Pes { pid, pos, pts, dts, payload, complete, scrambled })
}

/// Reassembles the PES packets of `pids` in `data`. A PES counts as complete once the next one of
/// the same pid starts; the last of each pid is marked incomplete.
pub fn pes_units(data: &[u8], layout: Layout, pids: &[u16]) -> Vec<Pes> {
    struct Open {
        pos: usize,
        buf: Vec<u8>,
        scrambled: bool,
    }
    let mut open: Vec<(u16, Open)> = Vec::new();
    let mut out = Vec::new();
    let mut last_cc: Vec<(u16, u8)> = Vec::new();
    for (pos, raw) in packets(data, layout) {
        let Some(p) = packet(raw) else { continue };
        if !pids.contains(&p.pid) {
            continue;
        }
        // A continuity gap means packets were lost; the PES in progress is damaged.
        let cc = raw.get(3).map_or(0, |b| b & 0x0F);
        let has_payload = raw.get(3).is_some_and(|b| b & 0x10 != 0);
        let gap = match last_cc.iter_mut().find(|(q, _)| *q == p.pid) {
            Some((_, last)) => {
                let g = has_payload && cc != (*last + 1) & 0x0F && cc != *last;
                *last = cc;
                g
            }
            None => {
                last_cc.push((p.pid, cc));
                false
            }
        };
        let slot = open.iter().position(|(q, _)| *q == p.pid);
        if p.start {
            if let Some(i) = slot {
                let (pid, o) = open.swap_remove(i);
                if let Some(pes) = parse_pes(pid, o.pos, o.buf, !gap, o.scrambled) {
                    out.push(pes);
                }
            }
            open.push((p.pid, Open { pos, buf: p.payload.to_vec(), scrambled: p.scrambled }));
        } else if let Some(i) = slot {
            if gap {
                // Drop the damaged unit; nothing is kept until the next PES begins.
                open.swap_remove(i);
            } else if let Some((_, o)) = open.get_mut(i) {
                o.buf.extend_from_slice(p.payload);
                o.scrambled |= p.scrambled;
            }
        }
    }
    for (pid, o) in open {
        if let Some(pes) = parse_pes(pid, o.pos, o.buf, false, o.scrambled) {
            out.push(pes);
        }
    }
    out.sort_by_key(|p| p.pos);
    out
}

/// `raw` (33-bit) as the value congruent to it modulo 2^33 that lies closest to `reference`.
pub fn unwrap_near(reference: i64, raw: u64) -> i64 {
    let raw = i64::try_from(raw & (WRAP as u64 - 1)).unwrap_or(0);
    let k = (reference.saturating_sub(raw) + WRAP / 2).div_euclid(WRAP);
    raw.saturating_add(k.saturating_mul(WRAP))
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used, clippy::indexing_slicing, clippy::arithmetic_side_effects)]
mod tests {
    use super::*;

    macro_rules! fixture {
        ($name:literal) => {
            (
                $name,
                &include_bytes!(concat!("../../tests/fixtures/ts/", $name))[..],
                include_str!(concat!("../../tests/fixtures/ts/", $name, ".video-packets.csv")),
                include_str!(concat!("../../tests/fixtures/ts/", $name, ".audio0-packets.csv")),
            )
        };
    }

    fn fixtures() -> Vec<(&'static str, &'static [u8], &'static str, &'static str)> {
        vec![
            fixture!("h264_aac.ts"),
            fixture!("h264_aac.m2ts"),
            fixture!("hevc_ac3.ts"),
            fixture!("h264_mp3.ts"),
            fixture!("h264_aac_eac3.ts"),
            fixture!("h264_aac_offset.ts"),
            fixture!("h264_aac_wrap.ts"),
        ]
    }

    /// pts, dts, size, pos, key of ffprobe's packets.
    fn oracle(csv: &str) -> Vec<(i64, i64, usize, Option<usize>, bool)> {
        csv.lines()
            .filter(|l| !l.is_empty())
            .map(|l| {
                let f: Vec<&str> = l.split(',').collect();
                (
                    f[0].parse().unwrap_or(0),
                    f[1].parse().unwrap_or(0),
                    f[3].parse().unwrap(),
                    f[4].parse().ok(),
                    f[5].starts_with('K'),
                )
            })
            .collect()
    }

    /// The timestamps of consecutive PES units unwrapped into one increasing-ish sequence.
    fn unwrapped(pes: &[Pes], pick: impl Fn(&Pes) -> Option<u64>) -> Vec<i64> {
        let mut prev = None;
        pes.iter()
            .map(|p| {
                let raw = pick(p).unwrap_or(0);
                let v = unwrap_near(prev.unwrap_or(raw as i64), raw);
                prev = Some(v);
                v
            })
            .collect()
    }

    #[test]
    fn video_access_units_equal_ffprobes_packets() {
        for (name, data, vcsv, _) in fixtures() {
            let layout = detect(data).unwrap_or_else(|| panic!("{name}: no layout"));
            assert_eq!(layout.size, if name.ends_with("m2ts") { 192 } else { 188 }, "{name}");
            let tables = read_tables(data, layout).unwrap();
            let v = tables.streams.iter().find(|s| s.is_video()).unwrap();
            let pes = pes_units(data, layout, &[v.pid]);
            let want = oracle(vcsv);
            assert_eq!(pes.len(), want.len(), "{name}: access unit count");
            assert_eq!(
                pes.iter().map(|p| p.payload.len()).sum::<usize>(),
                want.iter().map(|w| w.2).sum::<usize>(),
                "{name}: total bytes"
            );
            let pts = unwrapped(&pes, |p| p.pts);
            let dts = unwrapped(&pes, |p| p.dts);
            let (p0, w0) = (pts[0], want[0].0);
            for (i, (p, w)) in pes.iter().zip(&want).enumerate() {
                if p.payload.len() != w.2 {
                    eprintln!("{name} au {i} size {} vs {}", p.payload.len(), w.2);
                }
                assert_eq!(Some(p.pos), w.3, "{name} au {i} pos");
                assert_eq!(pts[i] - p0, w.0 - w0, "{name} au {i} pts");
                assert_eq!(pts[i] - dts[i], w.0 - w.1, "{name} au {i} pts-dts");
                let nals = es::annexb_nals(&p.payload);
                let key = match v.codec {
                    Codec::Hevc => es::hevc_keyframe(&nals),
                    _ => es::avc_keyframe(&nals),
                };
                assert_eq!(key, w.4, "{name} au {i} keyframe");
            }
        }
    }

    #[test]
    fn audio_frames_equal_ffprobes_packets() {
        for (name, data, _, acsv) in fixtures() {
            let layout = detect(data).unwrap();
            let tables = read_tables(data, layout).unwrap();
            let a = tables.streams.iter().find(|s| !s.is_video()).unwrap();
            let pes = pes_units(data, layout, &[a.pid]);
            let want = oracle(acsv);
            let mut sizes = Vec::new();
            let mut pts = Vec::new();
            let raw = unwrapped(&pes, |p| p.pts);
            for (p, base) in pes.iter().zip(raw) {
                let (frames, fmt) = match a.codec {
                    Codec::Aac => es::adts_frames(&p.payload),
                    Codec::Ac3 => es::ac3_frames(&p.payload),
                    Codec::Eac3 => es::eac3_units(&p.payload),
                    Codec::Dts => es::dts_units(&p.payload),
                    Codec::Mp3 => {
                        let (f, m, _) = es::mp3_frames(&p.payload);
                        (f, m)
                    }
                    other => panic!("{name}: {other:?}"),
                };
                let rate = i64::from(fmt.map_or(48000, |f| f.rate));
                let mut t = 0i64;
                for f in frames {
                    sizes.push(f.data.len());
                    pts.push(base + t * CLOCK / rate);
                    t += i64::from(f.samples);
                }
            }
            assert_eq!(sizes.len(), want.len(), "{name}: audio frame count");
            for (i, w) in want.iter().enumerate() {
                let raw_size = if a.codec == Codec::Aac { w.2 - 7 } else { w.2 };
                assert_eq!(sizes[i], raw_size, "{name} audio {i} size");
                let d = (pts[i] - pts[0]) - (w.0 - want[0].0);
                assert!(d.abs() <= 1, "{name} audio {i} pts off by {d}");
            }
        }
    }

    #[test]
    fn dts_streams_are_found_and_cut_into_core_frames() {
        let data = &include_bytes!("../../tests/fixtures/ts/h264_dts.ts")[..];
        let layout = detect(data).unwrap();
        let tables = read_tables(data, layout).unwrap();
        let a = tables.streams.iter().find(|s| !s.is_video()).unwrap();
        assert_eq!(a.codec, Codec::Dts);
        let mut frames = 0usize;
        for p in pes_units(data, layout, &[a.pid]) {
            let (units, fmt) = es::dts_units(&p.payload);
            assert!(
                units
                    .iter()
                    .all(|u| u.samples == 512 && u.data.len() == 1024 && u.data.starts_with(&[0x7F, 0xFE, 0x80, 0x01]))
            );
            if let Some(f) = fmt {
                assert_eq!((f.rate, f.channels), (48_000, 6));
            }
            frames += units.len();
        }
        assert!(frames > 500, "{frames} frames in six seconds");
        // A DTS-HD access unit: the extension substream behind the core is left out, and nothing shifts.
        let core = include_bytes!("../../tests/fixtures/dts/s51_48.dts");
        let first = &core[..1884];
        let mut unit = first.to_vec();
        unit.extend_from_slice(&[0x64, 0x58, 0x20, 0x25, 0x12, 0x01, 0xE0, 0x03, 0xE0]); // 32 bytes in all
        unit.resize(first.len() + 32, 0xAB);
        unit.extend_from_slice(&core[..1884]);
        let (units, _) = es::dts_units(&unit);
        assert_eq!(units.iter().map(|u| u.data.len()).collect::<Vec<_>>(), [1884, 1884]);
    }

    #[test]
    fn parameter_sets_and_audio_formats_match_ffprobe() {
        let pick = |name: &str| fixtures().into_iter().find(|f| f.0 == name).unwrap().1;
        for (name, hevc) in [("h264_aac.ts", false), ("hevc_ac3.ts", true)] {
            let data = pick(name);
            let l = detect(data).unwrap();
            let t = read_tables(data, l).unwrap();
            let v = t.streams.iter().find(|s| s.is_video()).unwrap();
            let first = pes_units(data, l, &[v.pid]).into_iter().next().unwrap();
            let nals = es::annexb_nals(&first.payload);
            if hevc {
                let by = |t: u8| nals.iter().copied().find(|n| es::hevc_type(n) == t).unwrap();
                let s = es::parse_hevc_sps(by(33)).unwrap();
                assert_eq!((s.width, s.height, s.level, s.profile_byte & 31), (256, 144, 60, 1), "{name}");
                let c = es::build_hvcc(Some(by(32)), by(33), by(34), &s).unwrap();
                assert_eq!(c.first(), Some(&1));
            } else {
                let by = |t: u8| nals.iter().copied().find(|n| es::avc_type(n) == t).unwrap();
                let s = es::parse_avc_sps(by(7)).unwrap();
                assert_eq!((s.width, s.height, s.level, s.profile), (256, 144, 12, 100), "{name}");
                let c = es::build_avcc(by(7), by(8), &s).unwrap();
                assert_eq!(c.get(..4), Some(&[1u8, 100, s.compat, 12][..]));
            }
            let a = t.streams.iter().find(|s| !s.is_video()).unwrap();
            let au = pes_units(data, l, &[a.pid]).into_iter().next().unwrap();
            let f = if hevc { es::ac3_frames(&au.payload).1 } else { es::adts_frames(&au.payload).1 }.unwrap();
            assert_eq!((f.rate, f.channels), (48000, 1), "{name}");
        }
    }

    #[test]
    fn tables_name_streams_and_languages() {
        let (_, data, _, _) = fixture!("h264_aac_eac3.ts");
        let t = read_tables(data, detect(data).unwrap()).unwrap();
        let kinds: Vec<_> = t.streams.iter().map(|s| (s.codec, s.language.as_deref())).collect();
        assert_eq!(kinds, [(Codec::H264, None), (Codec::Aac, Some("eng")), (Codec::Eac3, Some("deu"))]);
    }

    #[test]
    fn unwrap_crosses_the_33_bit_boundary_both_ways() {
        let top = (WRAP - 100) as u64;
        assert_eq!(unwrap_near(WRAP - 100, 50), WRAP + 50);
        assert_eq!(unwrap_near(WRAP + 50, top), WRAP - 100);
        assert_eq!(unwrap_near(5, 7), 7);
        assert_eq!(unwrap_near(5 * WRAP + 3, 4), 5 * WRAP + 4);
    }

    #[test]
    fn garbage_and_mutations_never_panic() {
        let (_, data, _, _) = fixture!("h264_aac.ts");
        let layout = detect(data).unwrap();
        let mut seed = 0x9E37_79B9_7F4A_7C15u64;
        let mut next = || {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            seed
        };
        for round in 0..40 {
            let mut d = data.get(..60_000).unwrap().to_vec();
            for _ in 0..(round * 20 + 1) {
                let at = (next() % d.len() as u64) as usize;
                d[at] = next() as u8;
            }
            if round % 5 == 0 {
                d.drain(..(next() % 400) as usize);
            }
            if round % 7 == 0 {
                d.truncate((next() % 50_000) as usize);
            }
            if let Some(l) = detect(&d) {
                let t = read_tables(&d, l);
                let pids: Vec<u16> = t.map(|t| t.streams.iter().map(|s| s.pid).collect()).unwrap_or_default();
                for p in pes_units(&d, l, &pids) {
                    let nals = es::annexb_nals(&p.payload);
                    let _ = es::avc_keyframe(&nals);
                    let _ = es::adts_frames(&p.payload);
                    let _ = es::ac3_frames(&p.payload);
                    let _ = es::eac3_units(&p.payload);
                    let _ = es::dts_units(&p.payload);
                    let _ = es::mp3_frames(&p.payload);
                    for n in nals {
                        let _ = es::parse_avc_sps(n);
                        let _ = es::parse_hevc_sps(n);
                    }
                }
            }
        }
        let _ = layout;
        // Pure noise and tiny inputs.
        for len in [0usize, 1, 3, 187, 188, 189, 400] {
            let d: Vec<u8> = (0..len).map(|_| next() as u8).collect();
            let _ = detect(&d).map(|l| pes_units(&d, l, &[0, 256]));
        }
    }
}
