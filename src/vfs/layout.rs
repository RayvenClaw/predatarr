//! Where a posted file's bytes live. Part `n` (1-based) covers
//! `[(n-1)·part_size, min(n·part_size, size))` of the decoded file; the size and part size come from
//! the first article's yEnc headers. The NZB's own `bytes` are the *encoded* sizes and are not used.

use crate::usenet::nzb::{MAX_SEGMENTS_PER_FILE, Segment};

use super::read::ReadError;

#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum LayoutError {
    #[error("file size or part size is zero")]
    Empty,
    #[error("file has too many parts")]
    TooManyParts,
    #[error("segment {0} is beyond the end of the file")]
    SegmentBeyondEnd(u32),
}

/// One piece of a read.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Span<'a> {
    /// 1-based part number.
    pub part: u32,
    /// Message id; `None` for a part the NZB does not list (a gap).
    pub id: Option<&'a str>,
    /// Offset of the first byte inside the part.
    pub part_off: u64,
    pub len: u64,
    /// Offset in the caller's buffer.
    pub dest: usize,
}

#[derive(Debug, Clone)]
pub struct FileLayout {
    size: u64,
    part_size: u64,
    parts: u32,
    /// Message id of part `n` at index `n-1`.
    ids: Vec<Option<String>>,
}

impl FileLayout {
    pub fn new(size: u64, part_size: u64, segments: &[Segment]) -> Result<Self, LayoutError> {
        if size == 0 || part_size == 0 {
            return Err(LayoutError::Empty);
        }
        let parts = size.div_ceil(part_size);
        if parts > MAX_SEGMENTS_PER_FILE as u64 {
            return Err(LayoutError::TooManyParts);
        }
        let parts = parts as u32;
        if let Some(s) = segments.iter().find(|s| s.number == 0 || s.number > parts) {
            return Err(LayoutError::SegmentBeyondEnd(s.number));
        }
        // As long as the NZB's list, not the size an article claims: one small article can claim
        // the most parts for every file of a release.
        let listed = segments.iter().map(|s| s.number as usize).max().unwrap_or(0);
        let mut ids: Vec<Option<String>> = vec![None; listed];
        for s in segments {
            if let Some(slot) = ids.get_mut((s.number as usize).saturating_sub(1)) {
                *slot = Some(s.id.clone());
            }
        }
        Ok(FileLayout { size, part_size, parts, ids })
    }

    pub fn size(&self) -> u64 {
        self.size
    }

    pub fn parts(&self) -> u32 {
        self.parts
    }

    pub fn part_size(&self) -> u64 {
        self.part_size
    }

    /// `(start, length)` of part `n`.
    pub fn part_range(&self, n: u32) -> Option<(u64, u64)> {
        if n == 0 || n > self.parts {
            return None;
        }
        let start = u64::from(n.saturating_sub(1)).checked_mul(self.part_size)?;
        let len = self.part_size.min(self.size.checked_sub(start)?);
        Some((start, len))
    }

    pub fn id(&self, n: u32) -> Option<&str> {
        self.ids.get((n as usize).checked_sub(1)?)?.as_deref()
    }

    /// The message ids of parts `from..=to` that exist, for readahead.
    pub fn ids_between(&self, from: u32, to: u32) -> impl Iterator<Item = (u32, &str)> {
        (from.max(1)..=to.min(self.parts)).filter_map(move |n| self.id(n).map(|id| (n, id)))
    }

    /// The part holding byte `off`.
    pub fn part_at(&self, off: u64) -> Option<u32> {
        if off >= self.size {
            return None;
        }
        u32::try_from(off.checked_div(self.part_size)?.checked_add(1)?).ok()
    }

    /// The spans that make up the read of `len` bytes at `off`, clamped to the file.
    pub fn plan(&self, off: u64, len: u64) -> Vec<Span<'_>> {
        let mut out = Vec::new();
        let mut pos = off;
        let mut left = len.min(self.size.saturating_sub(off));
        let mut dest = 0usize;
        while left > 0 {
            let Some(part) = self.part_at(pos) else { break };
            let Some((start, plen)) = self.part_range(part) else { break };
            let part_off = pos.saturating_sub(start);
            let take = plen.saturating_sub(part_off).min(left);
            if take == 0 {
                break;
            }
            out.push(Span { part, id: self.id(part), part_off, len: take, dest });
            pos = pos.saturating_add(take);
            left = left.saturating_sub(take);
            dest = dest.saturating_add(usize::try_from(take).unwrap_or(0));
        }
        out
    }

    /// Whether a fetched article fits where the layout says part `n` goes.
    pub fn check(&self, n: u32, begin: u64, data_len: usize) -> Result<(), ReadError> {
        let (start, len) = self.part_range(n).ok_or(ReadError::Corrupt("part number"))?;
        if begin != start || data_len as u64 != len {
            return Err(ReadError::Corrupt("article does not fit the layout"));
        }
        Ok(())
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used, clippy::indexing_slicing, clippy::arithmetic_side_effects)]
mod tests {
    use super::*;

    fn segs(numbers: &[u32]) -> Vec<Segment> {
        numbers.iter().map(|&n| Segment { number: n, bytes: 1, id: format!("s{n}@t") }).collect()
    }

    #[test]
    fn the_list_costs_what_the_nzb_lists_not_what_an_article_claims() {
        let l = FileLayout::new(100_000, 1, &segs(&[1])).unwrap();
        assert_eq!((l.parts(), l.ids.len()), (100_000, 1));
        assert_eq!((l.id(1), l.id(2), l.id(100_000)), (Some("s1@t"), None, None));
        assert_eq!(l.ids_between(1, 100_000).count(), 1);
    }

    #[test]
    fn part_ranges_cover_the_file_exactly() {
        let l = FileLayout::new(9500, 1000, &segs(&(1..=10).collect::<Vec<_>>())).unwrap();
        assert_eq!(l.parts(), 10);
        assert_eq!(l.part_range(1), Some((0, 1000)));
        assert_eq!(l.part_range(10), Some((9000, 500)));
        assert_eq!(l.part_range(0), None);
        assert_eq!(l.part_range(11), None);
        let total: u64 = (1..=10).map(|n| l.part_range(n).unwrap().1).sum();
        assert_eq!(total, 9500);
    }

    #[test]
    fn a_plan_covers_every_byte_once_in_order() {
        let l = FileLayout::new(9500, 1000, &segs(&[1, 2, 3, 4, 6, 7, 8, 9, 10])).unwrap();
        let mut s = 3u64;
        for _ in 0..2000 {
            s ^= s << 13;
            s ^= s >> 7;
            s ^= s << 17;
            let off = s % 10_000;
            let len = (s >> 24) % 3000;
            let spans = l.plan(off, len);
            let expect = len.min(9500u64.saturating_sub(off));
            assert_eq!(spans.iter().map(|x| x.len).sum::<u64>(), expect, "off {off} len {len}");
            let mut cursor = 0usize;
            let mut pos = off;
            for sp in &spans {
                assert_eq!(sp.dest, cursor);
                let (start, plen) = l.part_range(sp.part).unwrap();
                assert_eq!(start + sp.part_off, pos, "contiguous");
                assert!(sp.part_off + sp.len <= plen);
                cursor += sp.len as usize;
                pos += sp.len;
            }
        }
    }

    #[test]
    fn a_missing_segment_is_a_gap_span() {
        let l = FileLayout::new(3000, 1000, &segs(&[1, 3])).unwrap();
        let spans = l.plan(500, 2000);
        assert_eq!(
            spans.iter().map(|s| (s.part, s.id)).collect::<Vec<_>>(),
            vec![(1, Some("s1@t")), (2, None), (3, Some("s3@t"))]
        );
    }

    #[test]
    fn invalid_layouts_are_refused() {
        assert_eq!(FileLayout::new(0, 10, &[]).err(), Some(LayoutError::Empty));
        assert_eq!(FileLayout::new(10, 0, &[]).err(), Some(LayoutError::Empty));
        assert_eq!(FileLayout::new(100, 10, &segs(&[11])).err(), Some(LayoutError::SegmentBeyondEnd(11)));
        assert_eq!(FileLayout::new(100, 10, &segs(&[0])).err(), Some(LayoutError::SegmentBeyondEnd(0)));
        assert_eq!(FileLayout::new(u64::MAX, 1, &[]).err(), Some(LayoutError::TooManyParts));
    }

    #[test]
    fn articles_are_checked_against_the_layout() {
        let l = FileLayout::new(2500, 1000, &segs(&[1, 2, 3])).unwrap();
        assert!(l.check(2, 1000, 1000).is_ok());
        assert!(l.check(3, 2000, 500).is_ok());
        assert!(l.check(2, 999, 1000).is_err(), "wrong offset");
        assert!(l.check(2, 1000, 999).is_err(), "wrong length");
        assert!(l.check(4, 3000, 1).is_err(), "no such part");
    }
}
