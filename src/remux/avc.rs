//! H.264 elementary-stream helpers for containers that carry Annex B data and no configuration
//! (AVI): NAL splitting, conversion to length-prefixed samples, parsing of the SPS and PPS fields
//! the player needs, building `avcC`, and the picture order count of a slice. AVI stores no
//! presentation times, so the display order has to come from the stream itself.

/// Bit reader over RBSP data (emulation prevention already removed).
pub struct Bits<'a> {
    data: &'a [u8],
    pos: usize,
}

impl<'a> Bits<'a> {
    pub fn new(data: &'a [u8]) -> Self {
        Bits { data, pos: 0 }
    }

    pub fn bit(&mut self) -> Option<u32> {
        let byte = *self.data.get(self.pos / 8)?;
        let shift = 7usize.saturating_sub(self.pos % 8);
        self.pos = self.pos.checked_add(1)?;
        Some(u32::from((byte >> shift) & 1))
    }

    pub fn u(&mut self, n: u32) -> Option<u32> {
        if n > 32 {
            return None;
        }
        let mut v = 0u32;
        for _ in 0..n {
            v = v.checked_shl(1)? | self.bit()?;
        }
        Some(v)
    }

    /// Unsigned Exp-Golomb.
    pub fn ue(&mut self) -> Option<u32> {
        let mut zeros = 0u32;
        while self.bit()? == 0 {
            zeros = zeros.checked_add(1)?;
            if zeros > 31 {
                return None;
            }
        }
        let rest = self.u(zeros)?;
        1u32.checked_shl(zeros)?.checked_sub(1)?.checked_add(rest)
    }

    /// Signed Exp-Golomb.
    pub fn se(&mut self) -> Option<i32> {
        let k = self.ue()?;
        let half = i32::try_from(k.div_ceil(2)).ok()?;
        Some(if k % 2 == 1 { half } else { half.checked_neg()? })
    }
}

/// The RBSP of a NAL unit (after its one-byte header): emulation prevention bytes removed.
pub fn unescape(nal_payload: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(nal_payload.len());
    let mut zeros = 0u8;
    for &b in nal_payload {
        if zeros >= 2 && b == 3 {
            zeros = 0;
            continue;
        }
        zeros = if b == 0 { zeros.saturating_add(1) } else { 0 };
        out.push(b);
    }
    out
}

/// Whether `data` starts with an Annex B start code.
pub fn is_annexb(data: &[u8]) -> bool {
    data.starts_with(&[0, 0, 1]) || data.starts_with(&[0, 0, 0, 1])
}

/// The NAL units of an Annex B byte stream, header byte included, without start codes or the
/// trailing zero bytes that belong to the next start code.
pub fn split_annexb(data: &[u8]) -> Vec<&[u8]> {
    let mut starts: Vec<usize> = Vec::new();
    let mut i = 0usize;
    while i.saturating_add(3) <= data.len() {
        if data.get(i..i.saturating_add(3)) == Some(&[0, 0, 1]) {
            starts.push(i.saturating_add(3));
            i = i.saturating_add(3);
        } else {
            i = i.saturating_add(1);
        }
    }
    let mut out = Vec::with_capacity(starts.len());
    for (k, &s) in starts.iter().enumerate() {
        let mut end = match starts.get(k.saturating_add(1)) {
            Some(&next) => next.saturating_sub(3),
            None => data.len(),
        };
        while end > s && data.get(end.saturating_sub(1)) == Some(&0) {
            end = end.saturating_sub(1);
        }
        if let Some(nal) = data.get(s..end).filter(|n| !n.is_empty()) {
            out.push(nal);
        }
    }
    out
}

pub fn nal_type(nal: &[u8]) -> u8 {
    nal.first().map_or(0, |b| b & 0x1F)
}

/// The NAL units of a sample whose NALs are prefixed by `len_size`-byte big-endian lengths. A length
/// that runs past the data ends the walk.
pub fn split_length_prefixed(data: &[u8], len_size: usize) -> Vec<&[u8]> {
    let mut out = Vec::new();
    let mut at = 0usize;
    while let Some(head) = at.checked_add(len_size).and_then(|e| data.get(at..e)) {
        let n = head.iter().fold(0usize, |a, b| a.saturating_mul(256).saturating_add(usize::from(*b)));
        let start = at.saturating_add(len_size);
        let Some(nal) = start.checked_add(n).and_then(|e| data.get(start..e)).filter(|x| !x.is_empty()) else { break };
        out.push(nal);
        at = start.saturating_add(n);
    }
    out
}

/// Annex B access unit to a length-prefixed (4 bytes) sample. Parameter sets, access unit
/// delimiters and end-of-sequence units are left out: the configuration carries them.
pub fn to_length_prefixed(annexb: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(annexb.len());
    for nal in split_annexb(annexb) {
        if matches!(nal_type(nal), 7..=11) {
            continue;
        }
        out.extend_from_slice(&u32::try_from(nal.len()).unwrap_or(u32::MAX).to_be_bytes());
        out.extend_from_slice(nal);
    }
    out
}

#[derive(Debug, Clone, Default)]
pub struct Sps {
    pub id: u32,
    pub profile_idc: u8,
    pub constraints: u8,
    pub level_idc: u8,
    pub chroma_format_idc: u32,
    pub bit_depth_luma_minus8: u32,
    pub bit_depth_chroma_minus8: u32,
    pub log2_max_frame_num: u32,
    pub poc_type: u32,
    pub log2_max_poc_lsb: u32,
    pub frame_mbs_only: bool,
    /// Coded size in pixels, cropping applied.
    pub width: u32,
    pub height: u32,
}

fn skip_scaling_list(b: &mut Bits<'_>, size: u32) -> Option<()> {
    let (mut last, mut next) = (8i32, 8i32);
    for _ in 0..size {
        if next != 0 {
            let delta = b.se()?;
            next = last.checked_add(delta)?.checked_add(256)? % 256;
        }
        last = if next == 0 { last } else { next };
    }
    Some(())
}

/// Parses an SPS NAL (header byte included).
pub fn parse_sps(nal: &[u8]) -> Option<Sps> {
    let head = nal.get(..4)?;
    let rbsp = unescape(nal.get(1..)?);
    let mut b = Bits::new(&rbsp);
    let profile_idc = u8::try_from(b.u(8)?).ok()?;
    let constraints = u8::try_from(b.u(8)?).ok()?;
    let level_idc = u8::try_from(b.u(8)?).ok()?;
    let _ = head;
    let id = b.ue()?;
    let mut s = Sps { id, profile_idc, constraints, level_idc, chroma_format_idc: 1, ..Sps::default() };
    if matches!(profile_idc, 100 | 110 | 122 | 244 | 44 | 83 | 86 | 118 | 128 | 138 | 139 | 134 | 135) {
        s.chroma_format_idc = b.ue()?;
        if s.chroma_format_idc == 3 {
            b.bit()?; // separate colour plane
        }
        s.bit_depth_luma_minus8 = b.ue()?;
        s.bit_depth_chroma_minus8 = b.ue()?;
        b.bit()?; // qpprime y zero transform bypass
        if b.bit()? == 1 {
            let lists = if s.chroma_format_idc == 3 { 12 } else { 8 };
            for i in 0..lists {
                if b.bit()? == 1 {
                    skip_scaling_list(&mut b, if i < 6 { 16 } else { 64 })?;
                }
            }
        }
    }
    s.log2_max_frame_num = b.ue()?.checked_add(4)?;
    s.poc_type = b.ue()?;
    match s.poc_type {
        0 => s.log2_max_poc_lsb = b.ue()?.checked_add(4)?,
        1 => {
            b.bit()?;
            b.se()?;
            b.se()?;
            let n = b.ue()?;
            for _ in 0..n.min(255) {
                b.se()?;
            }
        }
        _ => {}
    }
    b.ue()?; // max num ref frames
    b.bit()?; // gaps in frame num
    let width_mbs = b.ue()?.checked_add(1)?;
    let height_units = b.ue()?.checked_add(1)?;
    s.frame_mbs_only = b.bit()? == 1;
    if !s.frame_mbs_only {
        b.bit()?; // mb adaptive frame field
    }
    b.bit()?; // direct 8x8 inference
    let (mut crop_l, mut crop_r, mut crop_t, mut crop_b) = (0u32, 0u32, 0u32, 0u32);
    if b.bit()? == 1 {
        crop_l = b.ue()?;
        crop_r = b.ue()?;
        crop_t = b.ue()?;
        crop_b = b.ue()?;
    }
    let (unit_x, unit_y) = match s.chroma_format_idc {
        0 | 3 => (1u32, 1u32),
        2 => (2, 1),
        _ => (2, 2),
    };
    let unit_y = unit_y.checked_mul(if s.frame_mbs_only { 1 } else { 2 })?;
    s.width = width_mbs.checked_mul(16)?.checked_sub(unit_x.checked_mul(crop_l.checked_add(crop_r)?)?)?;
    s.height = height_units
        .checked_mul(if s.frame_mbs_only { 16 } else { 32 })?
        .checked_sub(unit_y.checked_mul(crop_t.checked_add(crop_b)?)?)?;
    Some(s)
}

#[derive(Debug, Clone, Copy, Default)]
pub struct Pps {
    pub sps_id: u32,
    pub bottom_field_pic_order_in_frame_present: bool,
}

/// Parses a PPS NAL (header byte included): the id and what a slice header depends on.
pub fn parse_pps(nal: &[u8]) -> Option<(u32, Pps)> {
    let rbsp = unescape(nal.get(1..)?);
    let mut b = Bits::new(&rbsp);
    let id = b.ue()?;
    let sps_id = b.ue()?;
    b.bit()?; // entropy coding mode
    let bottom = b.bit()? == 1;
    Some((id, Pps { sps_id, bottom_field_pic_order_in_frame_present: bottom }))
}

/// The `avcC` record for these parameter sets (each NAL with its header byte).
pub fn build_avcc(sps: &[&[u8]], pps: &[&[u8]]) -> Option<Vec<u8>> {
    let first = parse_sps(sps.first()?)?;
    let mut out = vec![1, first.profile_idc, first.constraints, first.level_idc, 0xFF];
    out.push(0xE0 | u8::try_from(sps.len().min(31)).ok()?);
    for s in sps.iter().take(31) {
        out.extend_from_slice(&u16::try_from(s.len()).ok()?.to_be_bytes());
        out.extend_from_slice(s);
    }
    out.push(u8::try_from(pps.len().min(255)).ok()?);
    for p in pps.iter().take(255) {
        out.extend_from_slice(&u16::try_from(p.len()).ok()?.to_be_bytes());
        out.extend_from_slice(p);
    }
    if matches!(first.profile_idc, 100 | 110 | 122 | 144) {
        out.push(0xFC | u8::try_from(first.chroma_format_idc.min(3)).ok()?);
        out.push(0xF8 | u8::try_from(first.bit_depth_luma_minus8.min(7)).ok()?);
        out.push(0xF8 | u8::try_from(first.bit_depth_chroma_minus8.min(7)).ok()?);
        out.push(0);
    }
    Some(out)
}

/// The SPS and PPS NAL units (header byte included) of an `avcC` record.
pub fn avcc_parameter_sets(avcc: &[u8]) -> (Vec<&[u8]>, Vec<&[u8]>) {
    fn sets(mut rest: &[u8], n: usize) -> (Vec<&[u8]>, &[u8]) {
        let mut out = Vec::new();
        for _ in 0..n {
            let Some(len) = rest.get(..2).and_then(|l| Some(usize::from(u16::from_be_bytes(l.try_into().ok()?))))
            else {
                break;
            };
            let Some(nal) = rest.get(2..2usize.saturating_add(len)) else { break };
            out.push(nal);
            rest = rest.get(2usize.saturating_add(len)..).unwrap_or_default();
        }
        (out, rest)
    }
    let n_sps = usize::from(avcc.get(5).copied().unwrap_or(0) & 0x1F);
    let (spses, rest) = sets(avcc.get(6..).unwrap_or_default(), n_sps);
    let n_pps = usize::from(rest.first().copied().unwrap_or(0));
    let (ppses, _) = sets(rest.get(1..).unwrap_or_default(), n_pps);
    (spses, ppses)
}

/// What the picture order count of a frame needs from its first slice.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SliceInfo {
    pub idr: bool,
    /// `nal_ref_idc != 0`: the picture can be referenced.
    pub reference: bool,
    pub poc_lsb: u32,
}

/// The first slice of an access unit: IDR/reference flags and the picture order count LSB.
/// `None` when the stream uses another order count type (output order = decode order then) or the
/// slice cannot be read.
pub fn slice_info(
    access_unit_annexb: &[u8],
    spses: &std::collections::HashMap<u32, Sps>,
    ppses: &std::collections::HashMap<u32, Pps>,
) -> Option<SliceInfo> {
    let nal = split_annexb(access_unit_annexb).into_iter().find(|n| matches!(nal_type(n), 1 | 5))?;
    slice_info_nal(nal, spses, ppses)
}

pub fn slice_info_nal(
    nal: &[u8],
    spses: &std::collections::HashMap<u32, Sps>,
    ppses: &std::collections::HashMap<u32, Pps>,
) -> Option<SliceInfo> {
    let idr = nal_type(nal) == 5;
    let reference = (nal.first()? >> 5) & 3 != 0;
    let rbsp = unescape(nal.get(1..)?);
    let mut b = Bits::new(&rbsp);
    b.ue()?; // first_mb_in_slice
    b.ue()?; // slice_type
    let pps = ppses.get(&b.ue()?)?;
    let sps = spses.get(&pps.sps_id)?;
    if sps.poc_type != 0 {
        return None;
    }
    b.u(sps.log2_max_frame_num)?; // frame_num
    let mut field = false;
    if !sps.frame_mbs_only {
        field = b.bit()? == 1;
        if field {
            b.bit()?; // bottom field
        }
    }
    if idr {
        b.ue()?; // idr_pic_id
    }
    let poc_lsb = b.u(sps.log2_max_poc_lsb)?;
    let _ = (field, pps.bottom_field_pic_order_in_frame_present);
    Some(SliceInfo { idr, reference, poc_lsb })
}

/// Display order of consecutive access units of one coded video sequence: for each, its rank among
/// them by picture order count. Frames whose slice cannot be read (another order count type) keep
/// their decode position, which is correct for streams without B-frames.
pub fn display_ranks(slices: &[Option<SliceInfo>], log2_max_poc_lsb: u32) -> Vec<usize> {
    // An IDR picture starts a new coded video sequence whose counts restart, so each is ranked alone.
    let mut ranks = Vec::with_capacity(slices.len());
    let mut start = 0usize;
    while start < slices.len() {
        let end = (start.saturating_add(1)..slices.len())
            .find(|&i| slices.get(i).is_some_and(|s| s.is_some_and(|s| s.idr)))
            .unwrap_or(slices.len());
        let group = slices.get(start..end).unwrap_or_default();
        ranks.extend(group_ranks(group, log2_max_poc_lsb).into_iter().map(|r| r.saturating_add(start)));
        start = end;
    }
    ranks
}

fn group_ranks(slices: &[Option<SliceInfo>], log2_max_poc_lsb: u32) -> Vec<usize> {
    let max_lsb = 1i64.checked_shl(log2_max_poc_lsb).unwrap_or(1 << 16);
    let (mut prev_msb, mut prev_lsb) = (0i64, 0i64);
    let mut pocs: Vec<i64> = Vec::with_capacity(slices.len());
    for (i, s) in slices.iter().enumerate() {
        let Some(s) = s else {
            pocs.push(i64::try_from(i).unwrap_or(0));
            continue;
        };
        let lsb = i64::from(s.poc_lsb);
        if i == 0 {
            prev_msb = 0;
            prev_lsb = if s.idr { 0 } else { lsb };
        }
        let msb = if lsb < prev_lsb && prev_lsb.saturating_sub(lsb) >= max_lsb / 2 {
            prev_msb.saturating_add(max_lsb)
        } else if lsb > prev_lsb && lsb.saturating_sub(prev_lsb) > max_lsb / 2 {
            prev_msb.saturating_sub(max_lsb)
        } else {
            prev_msb
        };
        pocs.push(msb.saturating_add(lsb));
        if s.reference {
            prev_msb = msb;
            prev_lsb = lsb;
        }
    }
    let mut order: Vec<usize> = (0..pocs.len()).collect();
    order.sort_by_key(|&i| (pocs.get(i).copied().unwrap_or(0), i));
    let mut ranks = vec![0usize; pocs.len()];
    for (rank, &i) in order.iter().enumerate() {
        if let Some(r) = ranks.get_mut(i) {
            *r = rank;
        }
    }
    ranks
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used, clippy::indexing_slicing, clippy::arithmetic_side_effects)]
mod tests {
    use super::*;

    /// An Exp-Golomb writer for building test data.
    struct W(Vec<u8>, u32);

    impl W {
        fn new() -> Self {
            W(Vec::new(), 0)
        }
        fn bit(&mut self, b: u32) {
            if self.1.is_multiple_of(8) {
                self.0.push(0);
            }
            let last = self.0.len() - 1;
            self.0[last] |= (b as u8 & 1) << (7 - self.1 % 8);
            self.1 += 1;
        }
        fn u(&mut self, v: u32, n: u32) {
            for i in (0..n).rev() {
                self.bit((v >> i) & 1);
            }
        }
        fn ue(&mut self, v: u32) {
            let x = v + 1;
            let len = 32 - x.leading_zeros();
            self.u(0, len - 1);
            self.u(x, len);
        }
    }

    #[test]
    fn exp_golomb_round_trips() {
        let mut w = W::new();
        for v in [0, 1, 2, 3, 7, 8, 255, 1000] {
            w.ue(v);
        }
        let mut r = Bits::new(&w.0);
        for v in [0, 1, 2, 3, 7, 8, 255, 1000] {
            assert_eq!(r.ue(), Some(v));
        }
        assert_eq!(Bits::new(&[0, 0, 0, 0]).ue(), None, "no terminating one bit");
        assert_eq!(Bits::new(&[]).bit(), None);
    }

    #[test]
    fn annexb_splitting_and_conversion() {
        let au = [0, 0, 0, 1, 0x09, 0xF0, 0, 0, 1, 0x67, 1, 2, 3, 0, 0, 0, 1, 0x68, 9, 0, 0, 1, 0x65, 0xAA, 0xBB, 0];
        let nals = split_annexb(&au);
        assert_eq!(nals.iter().map(|n| nal_type(n)).collect::<Vec<_>>(), vec![9, 7, 8, 5]);
        assert_eq!(nals[1], &[0x67, 1, 2, 3]);
        assert_eq!(nals[3], &[0x65, 0xAA, 0xBB], "trailing zeros belong to the next start code");
        // Parameter sets and delimiters are dropped; the slice gets a 4-byte length.
        assert_eq!(to_length_prefixed(&au), vec![0, 0, 0, 3, 0x65, 0xAA, 0xBB]);
        assert!(is_annexb(&au) && !is_annexb(&[0, 0, 0, 3, 1]));
        assert_eq!(unescape(&[0, 0, 3, 1, 0, 0, 3, 0]), vec![0, 0, 1, 0, 0, 0]);
    }

    #[test]
    fn display_order_from_picture_order_counts() {
        // I P B B in decode order with POC LSBs 0 6 2 4 (frame POC steps of 2): display I B B P.
        let s = |lsb, idr, reference| Some(SliceInfo { idr, reference, poc_lsb: lsb });
        let slices = [s(0, true, true), s(6, false, true), s(2, false, false), s(4, false, false)];
        assert_eq!(display_ranks(&slices, 8), vec![0, 3, 1, 2]);
        // The LSB wraps: 250, 254, then 2 (= 258) and 4 (= 260) in an 8-bit counter.
        let wrap = [s(250, false, true), s(254, false, true), s(2, false, true), s(4, false, true)];
        assert_eq!(display_ranks(&wrap, 8), vec![0, 1, 2, 3]);
        // Unreadable slices keep the decode order.
        assert_eq!(display_ranks(&[None, None, None], 8), vec![0, 1, 2]);
        // A second IDR restarts the counts: its group is ranked on its own.
        let two = [s(0, true, true), s(4, false, true), s(2, false, false), s(0, true, true), s(2, false, true)];
        assert_eq!(display_ranks(&two, 8), vec![0, 2, 1, 3, 4]);
    }

    #[test]
    fn an_sps_and_a_pps_are_read_and_avcc_is_built() {
        // profile 100, level 30, sps id 0, chroma 1, 8-bit, no scaling, log2_max_frame_num 4,
        // poc type 0 with 8 lsb bits, 1 ref frame, frame_mbs_only.
        let mut w = W::new();
        w.u(100, 8);
        w.u(0, 8);
        w.u(30, 8);
        w.ue(0);
        w.ue(1);
        w.ue(0);
        w.ue(0);
        w.bit(0);
        w.bit(0);
        w.ue(0); // log2_max_frame_num_minus4
        w.ue(0); // poc type
        w.ue(4); // log2_max_poc_lsb_minus4
        w.ue(1);
        w.bit(0);
        w.ue(19);
        w.ue(11);
        w.bit(1); // frame_mbs_only
        w.bit(1); // direct 8x8
        w.bit(1); // cropping
        w.ue(0);
        w.ue(0);
        w.ue(0);
        w.ue(6); // 6 rows of 2 pixels
        let mut sps = vec![0x67];
        sps.extend(&w.0);
        let s = parse_sps(&sps).unwrap();
        assert_eq!(
            (s.profile_idc, s.level_idc, s.log2_max_frame_num, s.poc_type, s.log2_max_poc_lsb, s.frame_mbs_only),
            (100, 30, 4, 0, 8, true)
        );
        let mut p = W::new();
        p.ue(3);
        p.ue(0);
        p.bit(1);
        p.bit(1);
        let mut pps = vec![0x68];
        pps.extend(&p.0);
        assert_eq!(parse_pps(&pps).unwrap().0, 3);
        let avcc = build_avcc(&[&sps], &[&pps]).unwrap();
        assert_eq!(&avcc[..5], &[1, 100, 0, 30, 0xFF]);
        assert_eq!(avcc[5], 0xE1);
        assert!(parse_sps(&[0x67, 1]).is_none());
    }
}
