//! Clusters to frames: `SimpleBlock` and `BlockGroup/Block`, with Xiph, EBML and fixed-size lacing
//! and header stripping. Frames are slices of the cluster buffer (no copy) unless a header must be
//! put back in front.

use bytes::Bytes;

/// What a cluster may cost beyond its own bytes: its frames' bookkeeping and the stripped headers
/// put back, at most this many times its size. Laced empty blocks and a long stripped header would
/// otherwise turn a megabyte of file into gigabytes of frames.
const MAX_GROWTH: usize = 2;
/// Allowance for the smallest clusters, where bookkeeping can exceed the data honestly.
const GROWTH_FLOOR: usize = 64 << 10;

use super::ebml::{self, children, read_head, read_vint, uint};
use super::mkv::MkvError;

/// What to extract for one track.
#[derive(Debug, Clone)]
pub struct TrackRule {
    pub number: u64,
    /// Bytes to prepend to every frame (header stripping).
    pub strip: Option<Vec<u8>>,
    /// Frame duration in timecode units, used to space the frames of a laced block.
    pub frame_units: Option<u64>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Frame {
    pub track: u64,
    /// Absolute time in timecode units.
    pub time: i64,
    pub keyframe: bool,
    /// From `BlockDuration`, when the block has one.
    pub duration: Option<u64>,
    pub data: Bytes,
}

/// Parses one complete cluster element (header included) and returns the frames of the tracks in
/// `rules`, in file order.
pub fn parse_cluster(cluster: &Bytes, rules: &[TrackRule]) -> Result<Vec<Frame>, MkvError> {
    parse(cluster, rules, false).map(|(frames, _)| frames)
}

/// Like [`parse_cluster`], but a cluster that is damaged after its timecode (an article nobody had,
/// read as zeros) gives the frames before the damage, with `true`: one bad block no longer fails the
/// segment for good, which is a player stuck on the same segment. Nothing readable up front is still
/// an error.
pub fn parse_cluster_salvage(cluster: &Bytes, rules: &[TrackRule]) -> Result<(Vec<Frame>, bool), MkvError> {
    parse(cluster, rules, true)
}

/// The frames that are whole in `start`, the first bytes of a cluster.
pub fn parse_cluster_start(start: &Bytes, rules: &[TrackRule]) -> Result<Vec<Frame>, MkvError> {
    parse_body(start, start.len(), rules, true).map(|(frames, _)| frames)
}

fn parse(cluster: &Bytes, rules: &[TrackRule], salvage: bool) -> Result<(Vec<Frame>, bool), MkvError> {
    parse_body(cluster, usize::MAX, rules, salvage)
}

/// Parses a cluster of which the first `have` bytes are there at most.
fn parse_body(
    cluster: &Bytes,
    have: usize,
    rules: &[TrackRule],
    salvage: bool,
) -> Result<(Vec<Frame>, bool), MkvError> {
    let head = read_head(cluster)?;
    if head.id != ebml::CLUSTER {
        return Err(MkvError::Corrupt("not a cluster"));
    }
    let size = usize::try_from(head.size.ok_or(MkvError::Unsupported("cluster of unknown size"))?)
        .map_err(|_| MkvError::Corrupt("cluster size"))?;
    let end = head.head_len.checked_add(size).ok_or(MkvError::Corrupt("cluster size"))?.min(have);
    let body = cluster.get(head.head_len..end).ok_or(MkvError::Corrupt("cluster is cut short"))?;

    let budget = cluster.len().saturating_mul(MAX_GROWTH).saturating_add(GROWTH_FLOOR);
    let mut copied = 0usize;
    let mut base: i64 = 0;
    let mut out = Vec::new();
    let mut damaged = false;
    let mut timed = false;
    for el in children(body) {
        let el = match el {
            Ok(el) => el,
            Err(_) if salvage && timed => {
                damaged = true;
                break;
            }
            Err(e) => return Err(e.into()),
        };
        match el.id {
            ebml::TIMECODE => {
                timed = true;
                base = i64::try_from(uint(el.body).ok_or(MkvError::Corrupt("cluster timecode"))?)
                    .map_err(|_| MkvError::Corrupt("cluster timecode"))?
            }
            ebml::SIMPLE_BLOCK => match parse_block(cluster, el.body, base, None, None, rules, &mut out) {
                Ok(n) => copied = copied.saturating_add(n),
                Err(_) if salvage && timed => damaged = true,
                Err(e) => return Err(e),
            },
            ebml::BLOCK_GROUP => {
                let mut block = None;
                let mut duration = None;
                let mut has_reference = false;
                let mut group_damaged = false;
                for g in children(el.body) {
                    let g = match g {
                        Ok(g) => g,
                        Err(_) if salvage && timed => {
                            group_damaged = true;
                            break;
                        }
                        Err(e) => return Err(e.into()),
                    };
                    match g.id {
                        ebml::BLOCK => block = Some(g.body),
                        ebml::BLOCK_DURATION => duration = uint(g.body),
                        0xFB => has_reference = true, // ReferenceBlock
                        _ => {}
                    }
                }
                if let Some(b) = block {
                    // A block that references no other is a keyframe.
                    let keyframe = Some(!has_reference);
                    match parse_block(cluster, b, base, keyframe, duration, rules, &mut out) {
                        Ok(n) => copied = copied.saturating_add(n),
                        Err(_) if salvage && timed => damaged = true,
                        Err(e) => return Err(e),
                    }
                }
                damaged |= group_damaged;
            }
            _ => {}
        }
        if out.len().saturating_mul(size_of::<Frame>()).saturating_add(copied) > budget {
            return Err(MkvError::Unsupported("a cluster that expands too far"));
        }
    }
    // Every cluster has a timecode: one without lost its size to a gap (zeros read as "empty").
    Ok((out, damaged || !timed))
}

/// `keyframe`: `Some` for a `Block` inside a group; a `SimpleBlock` carries the flag itself.
/// Returns the bytes copied rather than sliced out of the cluster.
fn parse_block(
    cluster: &Bytes,
    block: &[u8],
    base: i64,
    keyframe: Option<bool>,
    duration: Option<u64>,
    rules: &[TrackRule],
    out: &mut Vec<Frame>,
) -> Result<usize, MkvError> {
    let (track, n) = read_vint(block)?;
    let Some(rule) = rules.iter().find(|r| r.number == track) else { return Ok(0) };
    let rest = block.get(n..).ok_or(MkvError::Corrupt("block is cut short"))?;
    let rel = rest.get(..2).ok_or(MkvError::Corrupt("block is cut short"))?;
    let rel = i16::from_be_bytes([rel.first().copied().unwrap_or(0), rel.get(1).copied().unwrap_or(0)]);
    let flags = *rest.get(2).ok_or(MkvError::Corrupt("block is cut short"))?;
    let payload = rest.get(3..).ok_or(MkvError::Corrupt("block is cut short"))?;
    let key = keyframe.unwrap_or(flags & 0x80 != 0);
    let time = base.checked_add(i64::from(rel)).ok_or(MkvError::Corrupt("block time"))?;
    let frames = split_lacing((flags >> 1) & 0x3, payload)?;
    let mut copied = 0usize;
    for (i, f) in frames.into_iter().enumerate() {
        let part = payload.get(f.0..f.1).ok_or(MkvError::Corrupt("lace sizes"))?;
        let data = match &rule.strip {
            Some(prefix) => {
                copied = copied.saturating_add(prefix.len()).saturating_add(part.len());
                Bytes::from([prefix.as_slice(), part].concat())
            }
            None => cluster.slice_ref(part),
        };
        let step = rule
            .frame_units
            .unwrap_or(0)
            .checked_mul(i as u64)
            .and_then(|s| i64::try_from(s).ok())
            .ok_or(MkvError::Corrupt("block time"))?;
        out.push(Frame {
            track,
            time: time.checked_add(step).ok_or(MkvError::Corrupt("block time"))?,
            // Only the first frame of a laced block can be a keyframe.
            keyframe: key && i == 0,
            duration: if i == 0 { duration } else { None },
            data,
        });
    }
    Ok(copied)
}

/// The `(start, end)` of each frame in `payload` for lacing mode 0 (none), 1 (Xiph), 2 (fixed),
/// 3 (EBML).
fn split_lacing(mode: u8, payload: &[u8]) -> Result<Vec<(usize, usize)>, MkvError> {
    if mode == 0 {
        return Ok(vec![(0, payload.len())]);
    }
    let bad = MkvError::Corrupt("lace sizes");
    let count = usize::from(*payload.first().ok_or(bad.clone())?).saturating_add(1);
    let mut pos = 1usize;
    let mut sizes: Vec<usize> = Vec::with_capacity(count);
    match mode {
        1 => {
            for _ in 1..count {
                let mut size = 0usize;
                loop {
                    let b = *payload.get(pos).ok_or(bad.clone())?;
                    pos = pos.saturating_add(1);
                    size = size.checked_add(usize::from(b)).ok_or(bad.clone())?;
                    if b != 255 {
                        break;
                    }
                }
                sizes.push(size);
            }
        }
        2 => {
            let total = payload.len().saturating_sub(pos);
            if total.checked_rem(count) != Some(0) {
                return Err(bad);
            }
            let each = total.checked_div(count).ok_or(bad.clone())?;
            sizes = vec![each; count.saturating_sub(1)];
        }
        _ => {
            let (first, n) = read_vint(payload.get(pos..).ok_or(bad.clone())?)?;
            pos = pos.saturating_add(n);
            let mut prev = i64::try_from(first).map_err(|_| bad.clone())?;
            if count > 1 {
                sizes.push(usize::try_from(prev).map_err(|_| bad.clone())?);
            }
            for _ in 2..count {
                let (raw, n) = read_vint(payload.get(pos..).ok_or(bad.clone())?)?;
                pos = pos.saturating_add(n);
                // Signed: subtract the bias 2^(7n-1) - 1.
                let shift = (n as u32).saturating_mul(7).saturating_sub(1);
                let bias = 1i64.checked_shl(shift).and_then(|v| v.checked_sub(1)).ok_or(bad.clone())?;
                prev = prev
                    .checked_add(i64::try_from(raw).map_err(|_| bad.clone())?.checked_sub(bias).ok_or(bad.clone())?)
                    .ok_or(bad.clone())?;
                sizes.push(usize::try_from(prev).map_err(|_| bad.clone())?);
            }
        }
    }
    let used: usize = sizes.iter().try_fold(0usize, |a, &s| a.checked_add(s)).ok_or(bad.clone())?;
    let last = payload.len().saturating_sub(pos).checked_sub(used).ok_or(bad)?;
    sizes.push(last);
    let mut out = Vec::with_capacity(sizes.len());
    let mut at = pos;
    for s in sizes {
        let end = at.checked_add(s).ok_or(MkvError::Corrupt("lace sizes"))?;
        out.push((at, end));
        at = end;
    }
    Ok(out)
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used, clippy::indexing_slicing, clippy::arithmetic_side_effects)]
mod tests {
    use super::*;
    use crate::remux::ebml::tests::{el, size_bytes, uint_el};

    fn simple_block(track: u8, rel: i16, flags: u8, payload: &[u8]) -> Vec<u8> {
        let mut b = vec![0x80 | track];
        b.extend(rel.to_be_bytes());
        b.push(flags);
        b.extend_from_slice(payload);
        el(ebml::SIMPLE_BLOCK, &b)
    }

    fn cluster(time: u64, children: &[Vec<u8>]) -> Bytes {
        let mut body = uint_el(ebml::TIMECODE, time);
        for c in children {
            body.extend_from_slice(c);
        }
        Bytes::from(el(ebml::CLUSTER, &body))
    }

    fn rule(n: u64) -> TrackRule {
        TrackRule { number: n, strip: None, frame_units: Some(20) }
    }

    #[test]
    fn simple_blocks_in_file_order_with_times_and_keyframes() {
        let c = cluster(
            1000,
            &[
                simple_block(1, 0, 0x80, b"KEY"),
                simple_block(2, 5, 0x80, b"AUDIO"),
                simple_block(1, -3, 0x00, b"delta"),
            ],
        );
        let f = parse_cluster(&c, &[rule(1), rule(2)]).unwrap();
        assert_eq!(f.len(), 3);
        assert_eq!((f[0].track, f[0].time, f[0].keyframe, &f[0].data[..]), (1, 1000, true, &b"KEY"[..]));
        assert_eq!((f[1].track, f[1].time), (2, 1005));
        assert_eq!((f[2].time, f[2].keyframe), (997, false));
        // Other tracks are skipped.
        assert_eq!(parse_cluster(&c, &[rule(2)]).unwrap().len(), 1);
    }

    #[test]
    fn a_block_group_is_a_keyframe_unless_it_references_another_block() {
        let mut key = vec![0x81, 0, 0, 0];
        key.extend_from_slice(b"I");
        let mut delta = key.clone();
        delta[3] = 0;
        let g1 = el(ebml::BLOCK_GROUP, &[el(ebml::BLOCK, &key), uint_el(ebml::BLOCK_DURATION, 40)].concat());
        let g2 = el(ebml::BLOCK_GROUP, &[el(ebml::BLOCK, &delta), el(0xFB, &[0x7F])].concat());
        let f = parse_cluster(&cluster(0, &[g1, g2]), &[rule(1)]).unwrap();
        assert_eq!((f[0].keyframe, f[0].duration), (true, Some(40)));
        assert_eq!((f[1].keyframe, f[1].duration), (false, None));
    }

    #[test]
    fn xiph_lacing() {
        // 3 frames: sizes 2, 300 (255 + 45), rest 1.
        let mut p = vec![2u8, 2, 255, 45];
        p.extend_from_slice(b"ab");
        p.extend(vec![b'x'; 300]);
        p.push(b'z');
        let f = parse_cluster(&cluster(0, &[simple_block(1, 0, 0x80 | 0x02, &p)]), &[rule(1)]).unwrap();
        assert_eq!(f.iter().map(|x| x.data.len()).collect::<Vec<_>>(), vec![2, 300, 1]);
        assert_eq!(f.iter().map(|x| x.time).collect::<Vec<_>>(), vec![0, 20, 40]);
        assert_eq!(f.iter().map(|x| x.keyframe).collect::<Vec<_>>(), vec![true, false, false]);
    }

    #[test]
    fn fixed_size_lacing() {
        let mut p = vec![3u8];
        p.extend_from_slice(b"aabbccdd"); // 4 frames of 2 bytes
        let f = parse_cluster(&cluster(0, &[simple_block(1, 0, 0x04, &p)]), &[rule(1)]).unwrap();
        assert_eq!(
            f.iter().map(|x| x.data.to_vec()).collect::<Vec<_>>(),
            vec![b"aa".to_vec(), b"bb".to_vec(), b"cc".to_vec(), b"dd".to_vec()]
        );
        let mut odd = vec![1u8];
        odd.extend_from_slice(b"abc");
        assert!(parse_cluster(&cluster(0, &[simple_block(1, 0, 0x04, &odd)]), &[rule(1)]).is_err());
    }

    #[test]
    fn a_gap_in_a_cluster_keeps_the_frames_before_it() {
        let mut body = uint_el(ebml::TIMECODE, 500);
        body.extend(simple_block(1, 0, 0x80, b"KEY"));
        body.extend(simple_block(1, 20, 0x00, b"delta"));
        body.extend(vec![0u8; 300]); // an article nobody had
        let c = Bytes::from(el(ebml::CLUSTER, &body));
        assert!(parse_cluster(&c, &[rule(1)]).is_err());
        let (f, damaged) = parse_cluster_salvage(&c, &[rule(1)]).unwrap();
        assert!(damaged);
        assert_eq!(f.iter().map(|x| x.time).collect::<Vec<_>>(), vec![500, 520]);
        // A whole cluster is not damaged, and one with nothing readable up front is still an error.
        assert!(!parse_cluster_salvage(&cluster(0, &[simple_block(1, 0, 0x80, b"K")]), &[rule(1)]).unwrap().1);
        assert!(parse_cluster_salvage(&Bytes::from(el(ebml::CLUSTER, &[0u8; 40])), &[rule(1)]).is_err());
    }

    #[test]
    fn ebml_lacing_with_signed_differences() {
        // 4 frames: sizes 100, 90 (-10), 95 (+5), rest.
        let mut p = vec![3u8];
        p.extend(size_bytes(100));
        p.push(0x80 | (63 - 10)); // -10 in a 1-byte signed vint (bias 63)
        p.push(0x80 | (63 + 5));
        for s in [100usize, 90, 95, 7] {
            p.extend(vec![b'q'; s]);
        }
        let f = parse_cluster(&cluster(0, &[simple_block(1, 0, 0x06, &p)]), &[rule(1)]).unwrap();
        assert_eq!(f.iter().map(|x| x.data.len()).collect::<Vec<_>>(), vec![100, 90, 95, 7]);
    }

    #[test]
    fn broken_lacing_is_an_error() {
        for (mode, p) in [(1u8, vec![2u8, 200]), (3, vec![2, 0x85]), (1, vec![]), (3, vec![5, 0x80, 0x80])] {
            let r = parse_cluster(&cluster(0, &[simple_block(1, 0, mode << 1, &p)]), &[rule(1)]);
            assert!(r.is_err(), "mode {mode} {p:?}");
        }
        // Sizes that add up past the payload.
        let p = vec![1u8, 200, b'a'];
        assert!(parse_cluster(&cluster(0, &[simple_block(1, 0, 0x02, &p)]), &[rule(1)]).is_err());
    }

    #[test]
    fn header_stripping_puts_the_bytes_back() {
        let r = TrackRule { number: 1, strip: Some(vec![9, 9]), frame_units: None };
        let f = parse_cluster(&cluster(0, &[simple_block(1, 0, 0x80, b"rest")]), &[r]).unwrap();
        assert_eq!(&f[0].data[..], &[9, 9, b'r', b'e', b's', b't']);
    }

    #[test]
    fn a_cluster_cannot_expand_without_limit() {
        // Empty blocks, each repeating a stripped header.
        let r = TrackRule { number: 1, strip: Some(vec![9; 4096]), frame_units: None };
        let blocks = vec![simple_block(1, 0, 0, b""); 100_000];
        assert_eq!(
            parse_cluster(&cluster(0, &blocks), &[r]),
            Err(MkvError::Unsupported("a cluster that expands too far"))
        );
        // 256 empty frames from every laced block, without any stripping.
        let blocks = vec![simple_block(1, 0, 0b100, &[255]); 100_000];
        let c = cluster(0, &blocks);
        assert_eq!(parse_cluster(&c, &[rule(1)]), Err(MkvError::Unsupported("a cluster that expands too far")));
        // The other track's blocks cost nothing.
        assert_eq!(parse_cluster(&c, &[rule(2)]), Ok(Vec::new()));
    }

    #[test]
    fn small_frames_stay_within_the_budget() {
        // Five seconds of 20 ms audio frames of 40 bytes, with a short stripped header.
        let r = TrackRule { number: 1, strip: Some(vec![0x0F, 0xFF]), frame_units: None };
        let c = cluster(0, &vec![simple_block(1, 0, 0x80, &[7; 40]); 250]);
        assert_eq!(parse_cluster(&c, &[r]).unwrap().len(), 250);
    }

    #[test]
    fn bad_clusters_are_errors_not_panics() {
        assert!(parse_cluster(&Bytes::from_static(b""), &[]).is_err());
        assert!(parse_cluster(&Bytes::from(el(ebml::SEGMENT, b"x")), &[]).is_err());
        let c = cluster(0, &[simple_block(1, 0, 0x80, b"data")]);
        for cut in 0..c.len() {
            let _ = parse_cluster(&c.slice(..cut), &[rule(1)]);
        }
        let mut s = 9u64;
        for _ in 0..500 {
            s ^= s << 13;
            s ^= s >> 7;
            s ^= s << 17;
            let mut raw = c.to_vec();
            let at = (s % raw.len() as u64) as usize;
            raw[at] ^= (s >> 30) as u8 | 1;
            let _ = parse_cluster(&Bytes::from(raw), &[rule(1)]);
        }
    }
}
