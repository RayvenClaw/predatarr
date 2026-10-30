//! A Constrained Baseline H.264 encoder in safe Rust (docs/specs/streaming.md §17.2).
//!
//! CAVLC, one slice per picture, no B-frames, one reference frame, fixed quantiser. Intra 16x16 and
//! 4x4, P_Skip and P_L0_16x16 with quarter-sample motion, the deblocking filter. The encoder keeps
//! its own reconstruction exactly as a decoder produces it ([`H264Encoder::reconstruction`]), which
//! is what the tests compare ffmpeg's output with, byte for byte.
//!
//! The pixel loops index slices and do plain `i32` arithmetic on 8-bit video data whose sizes are
//! validated once in [`H264Encoder::new`] (even dimensions, at most [`MAX_PIXELS`]); every buffer
//! is allocated from those validated sizes, so the loops carry `allow`s for the two lints the rest
//! of `codec` denies. Property tests (odd sizes, every qp, random content, any IDR pattern) cover
//! the "never panics" requirement.
#![allow(clippy::arithmetic_side_effects, clippy::indexing_slicing)]

mod bits;
mod cavlc;
mod deblock;
mod inter;
mod intra;
mod xform;

use std::fmt;

use bits::{BitWriter, nal, se_len};
use cavlc::{Kind, ZIGZAG4, write_block};
use deblock::{MbInfo, Planes, deblock};
use inter::{Interp, Nbr, PAD_C, PAD_Y, Pad, REACH, mc_chroma, mc_luma, predict_mv, sad_at, sad16, skip_mv};
use intra::{Nb4, NbBlock, pred_chroma, pred4x4, pred16};
use xform::{
    chroma_qp, dequant_chroma_dc, dequant_luma_dc, forward4x4, quant_chroma_dc, quant_luma_dc, quant4x4, reconstruct4x4,
};

use super::{Frame, MAX_PIXELS};

/// What to encode.
#[derive(Debug, Clone)]
pub struct EncoderConfig {
    pub width: u32,
    pub height: u32,
    pub fps_num: u32,
    pub fps_den: u32,
    /// The quantiser, 0..=51; smaller is better quality and more bits.
    pub qp: u8,
}

/// Why encoding was refused.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum EncodeError {
    /// The configuration is not encodable (odd or oversized dimensions, qp above 51, no frame rate).
    BadConfig(&'static str),
    /// The frame does not match the configuration.
    BadFrame(&'static str),
}

impl fmt::Display for EncodeError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            EncodeError::BadConfig(m) => write!(f, "cannot encode this video: {m}"),
            EncodeError::BadFrame(m) => write!(f, "cannot encode this picture: {m}"),
        }
    }
}

impl std::error::Error for EncodeError {}

/// One encoded picture.
#[derive(Debug, Clone)]
pub struct Encoded {
    /// The slice NAL unit with a four-byte length prefix (the sample format of an `avc1` entry).
    pub avcc: Vec<u8>,
    pub idr: bool,
}

const BLK_XY: [(usize, usize); 16] = [
    (0, 0),
    (1, 0),
    (0, 1),
    (1, 1),
    (2, 0),
    (3, 0),
    (2, 1),
    (3, 1),
    (0, 2),
    (1, 2),
    (0, 3),
    (1, 3),
    (2, 2),
    (3, 2),
    (2, 3),
    (3, 3),
];

/// coded_block_pattern -> codeNum for chroma_format_idc 1 (Table 9-4), as codeNum -> cbp lists.
const INTRA_CBP: [u8; 48] = [
    47, 31, 15, 0, 23, 27, 29, 30, 7, 11, 13, 14, 39, 43, 45, 46, 16, 3, 5, 10, 12, 19, 21, 26, 28, 35, 37, 42, 44, 1,
    2, 4, 8, 17, 18, 20, 24, 6, 9, 22, 25, 32, 33, 34, 36, 40, 38, 41,
];
const INTER_CBP: [u8; 48] = [
    0, 16, 1, 2, 4, 8, 32, 3, 5, 10, 12, 15, 47, 7, 11, 13, 14, 6, 9, 31, 35, 37, 42, 44, 33, 34, 36, 40, 39, 43, 45,
    46, 17, 18, 20, 24, 19, 21, 26, 28, 23, 27, 29, 30, 22, 25, 38, 41,
];

fn cbp_code(table: &[u8; 48], cbp: u8) -> u32 {
    table.iter().position(|c| *c == cbp).unwrap_or(0) as u32
}

enum Kind16 {
    Skip,
    Inter { mv: (i32, i32), mvp: (i32, i32) },
    I16 { mode: u8 },
    I4 { modes: [u8; 16], pred: [u8; 16] },
}

/// Everything the bitstream needs about one macroblock.
struct MbData {
    kind: Kind16,
    chroma_mode: u8,
    /// Bit i set: the 8x8 luma block i has coefficients (Intra16x16: 0 or 15).
    cbp_l: u8,
    luma_dc: [i16; 16],
    /// Per 4x4 block (blkIdx order), coefficients in scan order (Intra16x16: index 0 unused).
    luma: [[i16; 16]; 16],
    cbp_c: u8,
    cdc: [[i16; 4]; 2],
    cac: [[[i16; 16]; 4]; 2],
}

impl MbData {
    fn new(kind: Kind16) -> Self {
        MbData {
            kind,
            chroma_mode: 0,
            cbp_l: 0,
            luma_dc: [0; 16],
            luma: [[0; 16]; 16],
            cbp_c: 0,
            cdc: [[0; 4]; 2],
            cac: [[[0; 16]; 4]; 2],
        }
    }
}

struct InterChoice {
    mv: (i32, i32),
    mvp: (i32, i32),
    skip: (i32, i32),
    skip_ok: bool,
    cost: i32,
}

/// How often each coding tool was used (diagnostics and the coverage test).
#[derive(Debug, Clone, Default)]
pub struct Stats {
    pub pictures: u32,
    pub idr_pictures: u32,
    pub mb_skip: u32,
    pub mb_inter: u32,
    pub mb_intra16: u32,
    pub mb_intra4: u32,
    /// Intra macroblocks inside P pictures.
    pub mb_intra_in_p: u32,
    pub intra16_modes: [u32; 4],
    pub intra4_modes: [u32; 9],
    pub chroma_modes: [u32; 4],
    /// Inter macroblocks (skipped ones included) by fractional position `4 * fx + fy`.
    pub mv_fraction: [u32; 16],
    /// Macroblocks whose motion vector points outside the picture.
    pub mv_outside: u32,
}

pub struct H264Encoder {
    cfg: EncoderConfig,
    mbw: usize,
    mbh: usize,
    pw: usize,
    ph: usize,
    sps: Vec<u8>,
    pps: Vec<u8>,
    qp: u8,
    qpc: u8,
    /// Lagrange multiplier times 16, for costs in sixteenths of a SAD unit.
    lam16: i32,
    src: Planes,
    cur: Planes,
    ref_y: Pad,
    ref_u: Pad,
    ref_v: Pad,
    have_ref: bool,
    frame_num: u32,
    idr_id: u32,
    intra: Vec<bool>,
    mvs: Vec<(i16, i16)>,
    nnz_y: Vec<u8>,
    nnz_c: [Vec<u8>; 2],
    i4mode: Vec<u8>,
    stats: Stats,
}

fn level_idc(mbs: u32, fps: f64) -> u8 {
    // (level_idc, max macroblocks per second, max frame size in macroblocks)
    const L: [(u8, f64, u32); 14] = [
        (10, 1485.0, 99),
        (11, 3000.0, 396),
        (12, 6000.0, 396),
        (13, 11880.0, 396),
        (20, 11880.0, 396),
        (21, 19800.0, 792),
        (22, 20250.0, 1620),
        (30, 40500.0, 1620),
        (31, 108000.0, 3600),
        (32, 216000.0, 5120),
        (40, 245760.0, 8192),
        (42, 522240.0, 8704),
        (50, 589824.0, 22080),
        (51, 983040.0, 36864),
    ];
    for (idc, rate, size) in L {
        if mbs <= size && f64::from(mbs) * fps <= rate {
            return idc;
        }
    }
    51
}

impl H264Encoder {
    pub fn new(cfg: &EncoderConfig) -> Result<Self, EncodeError> {
        let (w, h) = (cfg.width, cfg.height);
        if w == 0 || h == 0 || !w.is_multiple_of(2) || !h.is_multiple_of(2) {
            return Err(EncodeError::BadConfig("the size must be even and not zero"));
        }
        if w.checked_mul(h).is_none_or(|p| p > MAX_PIXELS) {
            return Err(EncodeError::BadConfig("the picture is too large"));
        }
        if cfg.fps_num == 0 || cfg.fps_den == 0 {
            return Err(EncodeError::BadConfig("no frame rate"));
        }
        if cfg.qp > 51 {
            return Err(EncodeError::BadConfig("qp is above 51"));
        }
        let (mbw, mbh) = (w.div_ceil(16) as usize, h.div_ceil(16) as usize);
        let (pw, ph) = (mbw * 16, mbh * 16);
        let fps = f64::from(cfg.fps_num) / f64::from(cfg.fps_den);
        let sps = build_sps(cfg, mbw, mbh, level_idc((mbw * mbh) as u32, fps));
        let pps = build_pps(cfg.qp);
        let planes = |_: ()| Planes {
            y: vec![0; pw * ph],
            u: vec![0; pw * ph / 4],
            v: vec![0; pw * ph / 4],
            ystride: pw,
            cstride: pw / 2,
        };
        let lam = (0.85f64 * 2f64.powf((f64::from(cfg.qp) - 12.0) / 3.0)).sqrt();
        let mbs = mbw * mbh;
        Ok(H264Encoder {
            cfg: cfg.clone(),
            mbw,
            mbh,
            pw,
            ph,
            sps,
            pps,
            qp: cfg.qp,
            qpc: chroma_qp(cfg.qp),
            lam16: ((lam * 16.0) as i32).max(8),
            src: planes(()),
            cur: planes(()),
            ref_y: Pad::new(pw, ph, PAD_Y),
            ref_u: Pad::new(pw / 2, ph / 2, PAD_C),
            ref_v: Pad::new(pw / 2, ph / 2, PAD_C),
            have_ref: false,
            frame_num: 0,
            idr_id: 0,
            intra: vec![false; mbs],
            mvs: vec![(0, 0); mbs],
            nnz_y: vec![0; mbs * 16],
            nnz_c: [vec![0; mbs * 4], vec![0; mbs * 4]],
            i4mode: vec![2; mbs * 16],
            stats: Stats::default(),
        })
    }

    /// Counters of the tools used so far.
    pub fn stats(&self) -> &Stats {
        &self.stats
    }

    /// The sequence parameter set, without a start code.
    pub fn sps(&self) -> &[u8] {
        &self.sps
    }

    /// The picture parameter set, without a start code.
    pub fn pps(&self) -> &[u8] {
        &self.pps
    }

    /// The picture a decoder outputs for the last encoded picture (deblocked, cropped).
    pub fn reconstruction(&self) -> Frame {
        let (w, h) = (self.cfg.width as usize, self.cfg.height as usize);
        // after `encode` the finished picture is the reference
        let mut f = Frame {
            width: self.cfg.width,
            height: self.cfg.height,
            y: vec![0; w * h],
            u: vec![0; w * h / 4],
            v: vec![0; w * h / 4],
        };
        for y in 0..h {
            f.y[y * w..y * w + w].copy_from_slice(self.ref_y.row(0, y as i32, w));
        }
        for y in 0..h / 2 {
            f.u[y * (w / 2)..(y + 1) * (w / 2)].copy_from_slice(self.ref_u.row(0, y as i32, w / 2));
            f.v[y * (w / 2)..(y + 1) * (w / 2)].copy_from_slice(self.ref_v.row(0, y as i32, w / 2));
        }
        f
    }

    /// Encodes one picture. The first picture, and every picture with `idr`, is an IDR picture.
    pub fn encode(&mut self, frame: &Frame, idr: bool) -> Result<Encoded, EncodeError> {
        if frame.width != self.cfg.width || frame.height != self.cfg.height {
            return Err(EncodeError::BadFrame("the size differs from the configuration"));
        }
        if !frame.is_consistent() {
            return Err(EncodeError::BadFrame("the planes do not match the size"));
        }
        let idr = idr || !self.have_ref;
        self.load_source(frame);
        if idr {
            self.frame_num = 0;
            self.idr_id = (self.idr_id + 1) & 0xFFFF;
        } else {
            self.frame_num = (self.frame_num + 1) & 15;
        }
        self.intra.fill(false);
        self.mvs.fill((0, 0));
        self.nnz_y.fill(0);
        self.nnz_c[0].fill(0);
        self.nnz_c[1].fill(0);
        self.i4mode.fill(2);

        let p = !idr;
        let mut w = BitWriter::new();
        // slice header
        w.ue(0);
        w.ue(if p { 0 } else { 2 });
        w.ue(0);
        w.put(self.frame_num, 4);
        if idr {
            w.ue(self.idr_id);
        }
        if p {
            w.put(0, 1); // num_ref_idx_active_override_flag
            w.put(0, 1); // ref_pic_list_modification_flag_l0
        }
        if idr {
            w.put(0, 2); // no_output_of_prior_pics_flag, long_term_reference_flag
        } else {
            w.put(0, 1); // adaptive_ref_pic_marking_mode_flag
        }
        w.se(0); // slice_qp_delta
        w.ue(0); // disable_deblocking_filter_idc
        w.se(0);
        w.se(0);

        let mut skip_run = 0u32;
        for mby in 0..self.mbh {
            for mbx in 0..self.mbw {
                self.code_mb(&mut w, mbx, mby, p, &mut skip_run);
            }
        }
        if p && skip_run > 0 {
            w.ue(skip_run);
        }
        w.trailing();
        let unit = nal(if idr { 3 } else { 2 }, if idr { 5 } else { 1 }, &w.into_bytes());
        let mut avcc = Vec::with_capacity(unit.len() + 4);
        avcc.extend_from_slice(&(unit.len() as u32).to_be_bytes());
        avcc.extend_from_slice(&unit);

        // The deblocking filter, then the picture becomes the reference.
        {
            let info =
                MbInfo { mbw: self.mbw, mbh: self.mbh, intra: &self.intra, mv: &self.mvs, nnz: &self.nnz_y_raster() };
            deblock(&mut self.cur, &info, self.qp, self.qpc);
        }
        self.ref_y.fill(&self.cur.y, self.pw, self.pw, self.ph);
        self.ref_u.fill(&self.cur.u, self.pw / 2, self.pw / 2, self.ph / 2);
        self.ref_v.fill(&self.cur.v, self.pw / 2, self.pw / 2, self.ph / 2);
        self.have_ref = true;
        self.stats.pictures += 1;
        self.stats.idr_pictures += u32::from(idr);
        Ok(Encoded { avcc, idr })
    }

    /// `nnz_y` is stored per macroblock (16 blocks in blkIdx order); the filter wants the picture's
    /// 4x4 blocks in raster order.
    fn nnz_y_raster(&self) -> Vec<u8> {
        let w4 = self.mbw * 4;
        let mut out = vec![0u8; self.mbw * self.mbh * 16];
        for mb in 0..self.mbw * self.mbh {
            let (mbx, mby) = (mb % self.mbw, mb / self.mbw);
            for (blk, &(bx, by)) in BLK_XY.iter().enumerate() {
                out[(mby * 4 + by) * w4 + mbx * 4 + bx] = self.nnz_y[mb * 16 + blk];
            }
        }
        out
    }

    fn load_source(&mut self, f: &Frame) {
        let (w, h) = (f.width as usize, f.height as usize);
        let (pw, ph) = (self.pw, self.ph);
        for y in 0..ph {
            let sy = y.min(h - 1);
            let row = &f.y[sy * w..sy * w + w];
            let dst = &mut self.src.y[y * pw..y * pw + pw];
            dst[..w].copy_from_slice(row);
            dst[w..].fill(row[w - 1]);
        }
        let (cw, ch, cpw, cph) = (w / 2, h / 2, pw / 2, ph / 2);
        for (plane, dstp) in [(&f.u, &mut self.src.u), (&f.v, &mut self.src.v)] {
            for y in 0..cph {
                let sy = y.min(ch - 1);
                let row = &plane[sy * cw..sy * cw + cw];
                let dst = &mut dstp[y * cpw..y * cpw + cpw];
                dst[..cw].copy_from_slice(row);
                dst[cw..].fill(row[cw - 1]);
            }
        }
    }

    // ---- neighbours -----------------------------------------------------------------------

    fn mb_nbr(&self, mb: Option<usize>) -> Nbr {
        match mb {
            Some(i) => {
                Nbr { available: true, inter: !self.intra[i], mv: (i32::from(self.mvs[i].0), i32::from(self.mvs[i].1)) }
            }
            None => Nbr { available: false, inter: false, mv: (0, 0) },
        }
    }

    fn nbrs(&self, mbx: usize, mby: usize) -> (Nbr, Nbr, Nbr) {
        let mb = mby * self.mbw + mbx;
        let a = (mbx > 0).then(|| mb - 1);
        let b = (mby > 0).then(|| mb - self.mbw);
        let c = if mby > 0 && mbx + 1 < self.mbw {
            Some(mb - self.mbw + 1)
        } else if mby > 0 && mbx > 0 {
            Some(mb - self.mbw - 1)
        } else {
            None
        };
        (self.mb_nbr(a), self.mb_nbr(b), self.mb_nbr(c))
    }

    fn nc_luma(&self, gx: usize, gy: usize) -> u32 {
        let at = |x: usize, y: usize| {
            let (mbx, mby) = (x / 4, y / 4);
            let blk = BLK_XY.iter().position(|&(bx, by)| bx == x % 4 && by == y % 4).unwrap_or(0);
            u32::from(self.nnz_y[(mby * self.mbw + mbx) * 16 + blk])
        };
        match (gx > 0, gy > 0) {
            (true, true) => (at(gx - 1, gy) + at(gx, gy - 1) + 1) >> 1,
            (true, false) => at(gx - 1, gy),
            (false, true) => at(gx, gy - 1),
            _ => 0,
        }
    }

    fn nc_chroma(&self, plane: usize, gx: usize, gy: usize) -> u32 {
        let w2 = self.mbw * 2;
        let at = |x: usize, y: usize| {
            let (mbx, mby) = (x / 2, y / 2);
            u32::from(self.nnz_c[plane][(mby * self.mbw + mbx) * 4 + (y % 2) * 2 + x % 2])
        };
        let _ = w2;
        match (gx > 0, gy > 0) {
            (true, true) => (at(gx - 1, gy) + at(gx, gy - 1) + 1) >> 1,
            (true, false) => at(gx - 1, gy),
            (false, true) => at(gx, gy - 1),
            _ => 0,
        }
    }

    fn nb4(&self, mbx: usize, mby: usize, blk: usize) -> Nb4 {
        let (bx, by) = BLK_XY[blk];
        let (x0, y0) = (mbx * 16 + bx * 4, mby * 16 + by * 4);
        let has_top = y0 > 0;
        let has_left = x0 > 0;
        let tr = match blk {
            3 | 7 | 11 | 13 | 15 => false,
            5 => mby > 0 && mbx + 1 < self.mbw,
            0 | 1 | 4 => mby > 0,
            _ => true,
        } && has_top;
        let ys = self.pw;
        let mut nb = Nb4 { top: [128; 8], left: [128; 4], corner: 128, has_top, has_left };
        if has_top {
            let row = (y0 - 1) * ys;
            nb.top[..4].copy_from_slice(&self.cur.y[row + x0..row + x0 + 4]);
            if tr {
                nb.top[4..].copy_from_slice(&self.cur.y[row + x0 + 4..row + x0 + 8]);
            } else {
                let v = nb.top[3];
                nb.top[4..].fill(v);
            }
        }
        if has_left {
            for i in 0..4 {
                nb.left[i] = self.cur.y[(y0 + i) * ys + x0 - 1];
            }
        }
        if has_top && has_left {
            nb.corner = self.cur.y[(y0 - 1) * ys + x0 - 1];
        }
        nb
    }

    fn nb16(&self, mbx: usize, mby: usize) -> NbBlock<16> {
        let (x0, y0, ys) = (mbx * 16, mby * 16, self.pw);
        let mut nb = NbBlock::<16> { top: [128; 16], left: [128; 16], corner: 128, has_top: y0 > 0, has_left: x0 > 0 };
        if nb.has_top {
            nb.top.copy_from_slice(&self.cur.y[(y0 - 1) * ys + x0..(y0 - 1) * ys + x0 + 16]);
        }
        if nb.has_left {
            for i in 0..16 {
                nb.left[i] = self.cur.y[(y0 + i) * ys + x0 - 1];
            }
        }
        if nb.has_top && nb.has_left {
            nb.corner = self.cur.y[(y0 - 1) * ys + x0 - 1];
        }
        nb
    }

    fn nb_chroma(&self, plane: usize, mbx: usize, mby: usize) -> NbBlock<8> {
        let buf = if plane == 0 { &self.cur.u } else { &self.cur.v };
        let (x0, y0, cs) = (mbx * 8, mby * 8, self.pw / 2);
        let mut nb = NbBlock::<8> { top: [128; 8], left: [128; 8], corner: 128, has_top: y0 > 0, has_left: x0 > 0 };
        if nb.has_top {
            nb.top.copy_from_slice(&buf[(y0 - 1) * cs + x0..(y0 - 1) * cs + x0 + 8]);
        }
        if nb.has_left {
            for i in 0..8 {
                nb.left[i] = buf[(y0 + i) * cs + x0 - 1];
            }
        }
        if nb.has_top && nb.has_left {
            nb.corner = buf[(y0 - 1) * cs + x0 - 1];
        }
        nb
    }

    fn pred_i4_mode(&self, mbx: usize, mby: usize, blk: usize) -> u8 {
        let (bx, by) = BLK_XY[blk];
        let (gx, gy) = (mbx * 4 + bx, mby * 4 + by);
        if gx == 0 || gy == 0 {
            return 2;
        }
        let at = |x: usize, y: usize| {
            let blk = BLK_XY.iter().position(|&(bx, by)| bx == x % 4 && by == y % 4).unwrap_or(0);
            self.i4mode[((y / 4) * self.mbw + x / 4) * 16 + blk]
        };
        at(gx - 1, gy).min(at(gx, gy - 1))
    }

    // ---- macroblock coding ----------------------------------------------------------------

    fn mv_ok(&self, mbx: usize, mby: usize, mv: (i32, i32)) -> bool {
        let x = (mbx * 16) as i32 + (mv.0 >> 2);
        let y = (mby * 16) as i32 + (mv.1 >> 2);
        x >= -REACH && x <= self.pw as i32 - 16 + REACH && y >= -REACH && y <= self.ph as i32 - 16 + REACH
    }

    fn mv_bits(mv: (i32, i32), mvp: (i32, i32)) -> i32 {
        (se_len(mv.0 - mvp.0) + se_len(mv.1 - mvp.1)) as i32
    }

    fn search_inter(&self, mbx: usize, mby: usize, sy: &[u8; 256]) -> InterChoice {
        let (a, b, c) = self.nbrs(mbx, mby);
        let mvp = predict_mv(a, b, c);
        let sk = skip_mv(a, b, mvp);
        let (bx, by) = ((mbx * 16) as i32, (mby * 16) as i32);
        let lam = self.lam16;
        let int_cost = |mv: (i32, i32)| -> i32 {
            sad_at(sy, &self.ref_y, bx + (mv.0 >> 2), by + (mv.1 >> 2)) as i32 * 16 + lam * Self::mv_bits(mv, mvp)
        };
        // The cost of the skip vector, exactly (it may be fractional).
        let skip_ok = self.mv_ok(mbx, mby, sk);
        let mut tmp = [0u8; 256];
        let skip_sad = if skip_ok {
            mc_luma(&self.ref_y, bx, by, sk.0, sk.1, &mut tmp);
            sad16(sy, &tmp)
        } else {
            u32::MAX / 32
        };
        let skip_cost = skip_sad as i32 * 16 + lam;
        let early = 256 * (3 + i32::from(self.qp) / 8);
        if skip_ok && (skip_sad as i32) < early {
            return InterChoice { mv: sk, mvp, skip: sk, skip_ok, cost: skip_cost };
        }

        // integer search from the best of a few starting points
        let round = |v: (i32, i32)| (((v.0 + 2) >> 2) << 2, ((v.1 + 2) >> 2) << 2);
        let mut starts = vec![(0, 0), round(mvp)];
        if skip_ok {
            starts.push(round(sk));
        }
        for n in [a, b] {
            if n.available && n.inter {
                starts.push(round(n.mv));
            }
        }
        let mut best = (0, 0);
        let mut best_cost = i32::MAX;
        for s in starts {
            if self.mv_ok(mbx, mby, s) {
                let c = int_cost(s);
                if c < best_cost {
                    best_cost = c;
                    best = s;
                }
            }
        }
        for pattern in [
            &[(8, 0), (-8, 0), (0, 8), (0, -8), (4, 4), (-4, 4), (4, -4), (-4, -4)][..],
            &[(4, 0), (-4, 0), (0, 4), (0, -4)][..],
        ] {
            for _ in 0..24 {
                let mut moved = false;
                let centre = best;
                for d in pattern {
                    let cand = (centre.0 + d.0, centre.1 + d.1);
                    if !self.mv_ok(mbx, mby, cand) {
                        continue;
                    }
                    let cst = int_cost(cand);
                    if cst < best_cost {
                        best_cost = cst;
                        best = cand;
                        moved = true;
                    }
                }
                if !moved {
                    break;
                }
            }
        }
        // sub-sample refinement
        let int_sad = sad_at(sy, &self.ref_y, bx + (best.0 >> 2), by + (best.1 >> 2)) as i32;
        let mut best_mv = best;
        if int_sad > 256 {
            let it = Interp::new(&self.ref_y, bx + (best.0 >> 2), by + (best.1 >> 2));
            let mut try_q = |centre: (i32, i32), step: i32, best_mv: &mut (i32, i32), best_cost: &mut i32| {
                let origin = best;
                for dy in [-step, 0, step] {
                    for dx in [-step, 0, step] {
                        if dx == 0 && dy == 0 {
                            continue;
                        }
                        let cand = (centre.0 + dx, centre.1 + dy);
                        let (qx, qy) = (cand.0 - origin.0, cand.1 - origin.1);
                        if !(-3..=3).contains(&qx) || !(-3..=3).contains(&qy) || !self.mv_ok(mbx, mby, cand) {
                            continue;
                        }
                        it.block(qx & 3, qy & 3, qx >> 2, qy >> 2, &mut tmp);
                        let cst = sad16(sy, &tmp) as i32 * 16 + lam * Self::mv_bits(cand, mvp);
                        if cst < *best_cost {
                            *best_cost = cst;
                            *best_mv = cand;
                        }
                    }
                }
            };
            try_q(best, 2, &mut best_mv, &mut best_cost);
            let half = best_mv;
            try_q(half, 1, &mut best_mv, &mut best_cost);
        }
        if skip_ok && skip_cost <= best_cost {
            return InterChoice { mv: sk, mvp, skip: sk, skip_ok, cost: skip_cost };
        }
        InterChoice { mv: best_mv, mvp, skip: sk, skip_ok, cost: best_cost }
    }

    fn code_mb(&mut self, w: &mut BitWriter, mbx: usize, mby: usize, p: bool, skip_run: &mut u32) {
        let mb = mby * self.mbw + mbx;
        let (pw, cw) = (self.pw, self.pw / 2);
        let mut sy = [0u8; 256];
        let mut su = [0u8; 64];
        let mut sv = [0u8; 64];
        for r in 0..16 {
            sy[r * 16..r * 16 + 16].copy_from_slice(&self.src.y[(mby * 16 + r) * pw + mbx * 16..][..16]);
        }
        for r in 0..8 {
            su[r * 8..r * 8 + 8].copy_from_slice(&self.src.u[(mby * 8 + r) * cw + mbx * 8..][..8]);
            sv[r * 8..r * 8 + 8].copy_from_slice(&self.src.v[(mby * 8 + r) * cw + mbx * 8..][..8]);
        }
        let lam = self.lam16;
        let inter = p.then(|| self.search_inter(mbx, mby, &sy));
        let inter_cost = inter.as_ref().map_or(i32::MAX, |c| c.cost);

        // Intra16x16 candidate (cheap): best mode by SAD.
        let nb = self.nb16(mbx, mby);
        let mut best16 = (2u8, i32::MAX);
        let mut pred = [0u8; 256];
        for mode in 0..4u8 {
            if !nb.allows(mode, false) {
                continue;
            }
            pred16(mode, &nb, &mut pred);
            let c = sad16(&sy, &pred) as i32 * 16 + lam * 2;
            if c < best16.1 {
                best16 = (mode, c);
            }
        }
        let cost16 = best16.1 + lam * 8;
        let intra_wanted = !p || cost16 < inter_cost.saturating_add(inter_cost / 2);

        enum Choice {
            Inter,
            I16(u8),
            I4,
        }
        let mut choice = Choice::Inter;
        let mut i4_done: Option<MbData> = None;
        if !p {
            choice = Choice::I16(best16.0);
        }
        if intra_wanted {
            if p && cost16 + lam * 8 < inter_cost {
                choice = Choice::I16(best16.0);
            }
            // The 4x4 trial costs a full coding pass: only for blocks that are not nearly flat.
            if best16.1 > 16 * 256 * 3 {
                let (data, cost4) = self.code_i4(mbx, mby, &sy, p);
                if cost4 + lam * 6 < cost16.min(if p { inter_cost } else { i32::MAX }) {
                    choice = Choice::I4;
                    i4_done = Some(data);
                }
            }
        }

        let (mut data, intra_mb) = match (choice, inter.as_ref(), i4_done) {
            (Choice::Inter, Some(c), _) => (self.code_inter(mbx, mby, &sy, &su, &sv, c), false),
            (Choice::I4, _, Some(d)) => (d, true),
            // (an I slice always chooses Intra16x16 or the 4x4 result above)
            (Choice::I16(mode), _, _) => (self.code_i16(mbx, mby, mode, &sy), true),
            (_, _, _) => (self.code_i16(mbx, mby, best16.0, &sy), true),
        };
        if intra_mb {
            let cm = self.code_intra_chroma(mbx, mby, &su, &sv, &mut data);
            let _ = cm;
        }
        self.intra[mb] = intra_mb;
        self.count(mbx, mby, &data, p);
        match data.kind {
            Kind16::Skip => {
                *skip_run += 1;
            }
            _ => self.write_mb(w, mbx, mby, &data, p, skip_run),
        }
    }

    fn count(&mut self, mbx: usize, mby: usize, d: &MbData, p: bool) {
        let s = &mut self.stats;
        s.chroma_modes[usize::from(d.chroma_mode.min(3))] +=
            u32::from(!matches!(d.kind, Kind16::Skip | Kind16::Inter { .. }));
        let inter_mv = match &d.kind {
            Kind16::Skip => {
                s.mb_skip += 1;
                Some(self.mvs[mby * self.mbw + mbx])
            }
            Kind16::Inter { mv, .. } => {
                s.mb_inter += 1;
                Some((mv.0 as i16, mv.1 as i16))
            }
            Kind16::I16 { mode } => {
                s.mb_intra16 += 1;
                s.intra16_modes[usize::from(*mode)] += 1;
                None
            }
            Kind16::I4 { modes, .. } => {
                s.mb_intra4 += 1;
                for m in modes {
                    s.intra4_modes[usize::from(*m)] += 1;
                }
                None
            }
        };
        match inter_mv {
            Some(mv) => {
                s.mv_fraction[((i32::from(mv.0) & 3) * 4 + (i32::from(mv.1) & 3)) as usize] += 1;
                let x = (mbx * 16) as i32 + (i32::from(mv.0) >> 2);
                let y = (mby * 16) as i32 + (i32::from(mv.1) >> 2);
                if x < 0 || y < 0 || x + 16 > self.pw as i32 || y + 16 > self.ph as i32 {
                    s.mv_outside += 1;
                }
            }
            None if p => s.mb_intra_in_p += 1,
            None => {}
        }
    }

    /// Chooses the chroma prediction mode, codes both chroma planes and stores the result.
    fn code_intra_chroma(&mut self, mbx: usize, mby: usize, su: &[u8; 64], sv: &[u8; 64], data: &mut MbData) -> u8 {
        let nbu = self.nb_chroma(0, mbx, mby);
        let nbv = self.nb_chroma(1, mbx, mby);
        let mut best = (0u8, i32::MAX);
        let (mut pu, mut pv) = ([0u8; 64], [0u8; 64]);
        for mode in 0..4u8 {
            if !nbu.allows(mode, true) {
                continue;
            }
            pred_chroma(mode, &nbu, &mut pu);
            pred_chroma(mode, &nbv, &mut pv);
            let sad = su.iter().zip(pu.iter()).map(|(a, b)| i32::from(a.abs_diff(*b))).sum::<i32>()
                + sv.iter().zip(pv.iter()).map(|(a, b)| i32::from(a.abs_diff(*b))).sum::<i32>();
            if sad < best.1 {
                best = (mode, sad);
            }
        }
        pred_chroma(best.0, &nbu, &mut pu);
        pred_chroma(best.0, &nbv, &mut pv);
        data.chroma_mode = best.0;
        self.code_chroma(mbx, mby, &pu, &pv, su, sv, true, data);
        best.0
    }

    // ---- luma ------------------------------------------------------------------------------

    fn code_inter(
        &mut self,
        mbx: usize,
        mby: usize,
        sy: &[u8; 256],
        su: &[u8; 64],
        sv: &[u8; 64],
        c: &InterChoice,
    ) -> MbData {
        let mb = mby * self.mbw + mbx;
        let (bx, by) = ((mbx * 16) as i32, (mby * 16) as i32);
        let mut pred = [0u8; 256];
        mc_luma(&self.ref_y, bx, by, c.mv.0, c.mv.1, &mut pred);
        let mut pu = [0u8; 64];
        let mut pv = [0u8; 64];
        mc_chroma(&self.ref_u, bx / 2, by / 2, c.mv.0, c.mv.1, &mut pu);
        mc_chroma(&self.ref_v, bx / 2, by / 2, c.mv.0, c.mv.1, &mut pv);
        let mut data = MbData::new(Kind16::Inter { mv: c.mv, mvp: c.mvp });
        self.luma_residual(mbx, mby, &pred, sy, false, &mut data);
        self.code_chroma(mbx, mby, &pu, &pv, su, sv, false, &mut data);
        self.mvs[mb] = (c.mv.0 as i16, c.mv.1 as i16);
        self.i4mode[mb * 16..mb * 16 + 16].fill(2);
        if c.skip_ok && c.mv == c.skip && data.cbp_l == 0 && data.cbp_c == 0 {
            data.kind = Kind16::Skip;
        }
        data
    }

    /// Transforms, quantises and reconstructs the luma of an inter macroblock (or of an Intra16x16
    /// one, whose DC is coded apart).
    fn luma_residual(
        &mut self,
        mbx: usize,
        mby: usize,
        pred: &[u8; 256],
        sy: &[u8; 256],
        intra16: bool,
        data: &mut MbData,
    ) {
        let mb = mby * self.mbw + mbx;
        let qp = self.qp;
        let mut raster = [[0i16; 16]; 16];
        let mut dcs = [0i32; 16];
        for (blk, &(bx, by)) in BLK_XY.iter().enumerate() {
            let mut res = [0i16; 16];
            for r in 0..4 {
                for c in 0..4 {
                    let i = (by * 4 + r) * 16 + bx * 4 + c;
                    res[r * 4 + c] = i16::from(sy[i]) - i16::from(pred[i]);
                }
            }
            let wc = forward4x4(&res);
            dcs[by * 4 + bx] = wc[0];
            raster[blk] = quant4x4(&wc, qp, intra16, intra16);
        }
        let mut dcz = [0i16; 16];
        let mut cbp = 0u8;
        if intra16 {
            dcz = quant_luma_dc(&dcs, qp, true);
            let any_ac = raster.iter().any(|b| b.iter().any(|v| *v != 0));
            cbp = if any_ac { 15 } else { 0 };
            if !any_ac {
                raster = [[0; 16]; 16];
            }
            for i in 0..16 {
                data.luma_dc[i] = dcz[ZIGZAG4[i]];
            }
        } else {
            for (blk, b) in raster.iter().enumerate() {
                if b.iter().any(|v| *v != 0) {
                    cbp |= 1 << (blk / 4);
                }
            }
        }
        data.cbp_l = cbp;
        let dcv = if intra16 { dequant_luma_dc(&dcz, qp) } else { [0; 16] };
        for (blk, &(bx, by)) in BLK_XY.iter().enumerate() {
            let coded = if intra16 { cbp != 0 } else { cbp & (1 << (blk / 4)) != 0 };
            let levels = if coded { raster[blk] } else { [0; 16] };
            let res = reconstruct4x4(&levels, qp, intra16.then(|| dcv[by * 4 + bx]));
            let mut out = [0u8; 16];
            for r in 0..4 {
                for c in 0..4 {
                    let i = (by * 4 + r) * 16 + bx * 4 + c;
                    out[r * 4 + c] = (i32::from(pred[i]) + i32::from(res[r * 4 + c])).clamp(0, 255) as u8;
                }
            }
            for r in 0..4 {
                let o = (mby * 16 + by * 4 + r) * self.pw + mbx * 16 + bx * 4;
                self.cur.y[o..o + 4].copy_from_slice(&out[r * 4..r * 4 + 4]);
            }
            let mut count = 0u8;
            for i in 0..16 {
                let v = levels[ZIGZAG4[i]];
                data.luma[blk][i] = v;
                if v != 0 && !(intra16 && i == 0) {
                    count += 1;
                }
            }
            self.nnz_y[mb * 16 + blk] = if coded { count } else { 0 };
        }
    }

    fn code_i16(&mut self, mbx: usize, mby: usize, mode: u8, sy: &[u8; 256]) -> MbData {
        let mb = mby * self.mbw + mbx;
        let nb = self.nb16(mbx, mby);
        let mut pred = [0u8; 256];
        pred16(mode, &nb, &mut pred);
        let mut data = MbData::new(Kind16::I16 { mode });
        self.luma_residual(mbx, mby, &pred, sy, true, &mut data);
        self.mvs[mb] = (0, 0);
        self.i4mode[mb * 16..mb * 16 + 16].fill(2);
        data
    }

    /// Codes the luma of a macroblock as sixteen Intra4x4 blocks; returns the data and the cost.
    fn code_i4(&mut self, mbx: usize, mby: usize, sy: &[u8; 256], p: bool) -> (MbData, i32) {
        let mb = mby * self.mbw + mbx;
        let qp = self.qp;
        let lam = self.lam16;
        let mut modes = [0u8; 16];
        let mut pred_modes = [0u8; 16];
        let mut data = MbData::new(Kind16::Skip);
        let mut total_cost = 0i32;
        let mut cbp = 0u8;
        let _ = p;
        for (blk, &(bx, by)) in BLK_XY.iter().enumerate() {
            let nb = self.nb4(mbx, mby, blk);
            let predicted = self.pred_i4_mode(mbx, mby, blk);
            let mut srcb = [0u8; 16];
            for r in 0..4 {
                for c in 0..4 {
                    srcb[r * 4 + c] = sy[(by * 4 + r) * 16 + bx * 4 + c];
                }
            }
            let mut best = (2u8, i32::MAX);
            let mut pb = [0u8; 16];
            for mode in 0..9u8 {
                if !nb.allows(mode) {
                    continue;
                }
                pred4x4(mode, &nb, &mut pb);
                let sad: i32 = srcb.iter().zip(pb.iter()).map(|(a, b)| i32::from(a.abs_diff(*b))).sum();
                let bits = if mode == predicted { 1 } else { 4 };
                let c = sad * 16 + lam * bits;
                if c < best.1 {
                    best = (mode, c);
                }
            }
            let mode = best.0;
            total_cost += best.1;
            pred4x4(mode, &nb, &mut pb);
            modes[blk] = mode;
            pred_modes[blk] = predicted;
            self.i4mode[mb * 16 + blk] = mode;
            let mut res = [0i16; 16];
            for i in 0..16 {
                res[i] = i16::from(srcb[i]) - i16::from(pb[i]);
            }
            let levels = quant4x4(&forward4x4(&res), qp, true, false);
            let r = reconstruct4x4(&levels, qp, None);
            let mut out = [0u8; 16];
            for i in 0..16 {
                out[i] = (i32::from(pb[i]) + i32::from(r[i])).clamp(0, 255) as u8;
            }
            for rr in 0..4 {
                let o = (mby * 16 + by * 4 + rr) * self.pw + mbx * 16 + bx * 4;
                self.cur.y[o..o + 4].copy_from_slice(&out[rr * 4..rr * 4 + 4]);
            }
            let mut count = 0u8;
            for i in 0..16 {
                let v = levels[ZIGZAG4[i]];
                data.luma[blk][i] = v;
                count += u8::from(v != 0);
            }
            if count > 0 {
                cbp |= 1 << (blk / 4);
            }
            self.nnz_y[mb * 16 + blk] = count;
        }
        data.kind = Kind16::I4 { modes, pred: pred_modes };
        data.cbp_l = cbp;
        self.mvs[mb] = (0, 0);
        (data, total_cost)
    }

    // ---- chroma ----------------------------------------------------------------------------

    #[allow(clippy::too_many_arguments)]
    fn code_chroma(
        &mut self,
        mbx: usize,
        mby: usize,
        pu: &[u8; 64],
        pv: &[u8; 64],
        su: &[u8; 64],
        sv: &[u8; 64],
        intra: bool,
        data: &mut MbData,
    ) {
        let mb = mby * self.mbw + mbx;
        let qpc = self.qpc;
        let mut dcz = [[0i16; 4]; 2];
        let mut ac = [[[0i16; 16]; 4]; 2];
        for (plane, (pred, src)) in [(pu, su), (pv, sv)].into_iter().enumerate() {
            let mut dcs = [0i32; 4];
            for blk in 0..4 {
                let (bx, by) = (blk & 1, blk >> 1);
                let mut res = [0i16; 16];
                for r in 0..4 {
                    for c in 0..4 {
                        let i = (by * 4 + r) * 8 + bx * 4 + c;
                        res[r * 4 + c] = i16::from(src[i]) - i16::from(pred[i]);
                    }
                }
                let wc = forward4x4(&res);
                dcs[blk] = wc[0];
                ac[plane][blk] = quant4x4(&wc, qpc, intra, true);
            }
            dcz[plane] = quant_chroma_dc(&dcs, qpc, intra);
        }
        let any_ac = ac.iter().any(|p| p.iter().any(|b| b.iter().any(|v| *v != 0)));
        let any_dc = dcz.iter().any(|p| p.iter().any(|v| *v != 0));
        let cbp_c = if any_ac {
            2
        } else if any_dc {
            1
        } else {
            0
        };
        data.cbp_c = cbp_c;
        for plane in 0..2 {
            let (pred, buf) = if plane == 0 { (pu, &mut self.cur.u) } else { (pv, &mut self.cur.v) };
            let dcv = if cbp_c >= 1 { dequant_chroma_dc(&dcz[plane], qpc) } else { [0; 4] };
            data.cdc[plane] = if cbp_c >= 1 { dcz[plane] } else { [0; 4] };
            for blk in 0..4 {
                let (bx, by) = (blk & 1, blk >> 1);
                let levels = if cbp_c == 2 { ac[plane][blk] } else { [0; 16] };
                let res = reconstruct4x4(&levels, qpc, Some(dcv[blk]));
                for r in 0..4 {
                    for c in 0..4 {
                        let i = (by * 4 + r) * 8 + bx * 4 + c;
                        let o = (mby * 8 + by * 4 + r) * (self.pw / 2) + mbx * 8 + bx * 4 + c;
                        buf[o] = (i32::from(pred[i]) + i32::from(res[r * 4 + c])).clamp(0, 255) as u8;
                    }
                }
                let mut count = 0u8;
                for i in 0..16 {
                    let v = levels[ZIGZAG4[i]];
                    data.cac[plane][blk][i] = v;
                    if i > 0 && v != 0 {
                        count += 1;
                    }
                }
                self.nnz_c[plane][mb * 4 + blk] = if cbp_c == 2 { count } else { 0 };
            }
        }
    }

    // ---- bitstream -------------------------------------------------------------------------

    fn write_mb(&mut self, w: &mut BitWriter, mbx: usize, mby: usize, d: &MbData, p: bool, skip_run: &mut u32) {
        if p {
            w.ue(*skip_run);
            *skip_run = 0;
        }
        let base = if p { 5 } else { 0 };
        let cbp = d.cbp_l | (d.cbp_c << 4);
        match &d.kind {
            Kind16::Inter { mv, mvp } => {
                w.ue(0);
                w.se(mv.0 - mvp.0);
                w.se(mv.1 - mvp.1);
                w.ue(cbp_code(&INTER_CBP, cbp));
                if cbp > 0 {
                    w.se(0);
                }
            }
            Kind16::I16 { mode } => {
                w.ue(base + 1 + u32::from(*mode) + 4 * u32::from(d.cbp_c) + if d.cbp_l != 0 { 12 } else { 0 });
                w.ue(u32::from(d.chroma_mode));
                w.se(0);
            }
            Kind16::I4 { modes, pred } => {
                w.ue(base);
                for blk in 0..16 {
                    if modes[blk] == pred[blk] {
                        w.put(1, 1);
                    } else {
                        w.put(0, 1);
                        let rem = if modes[blk] < pred[blk] { modes[blk] } else { modes[blk] - 1 };
                        w.put(u32::from(rem), 3);
                    }
                }
                w.ue(u32::from(d.chroma_mode));
                w.ue(cbp_code(&INTRA_CBP, cbp));
                if cbp > 0 {
                    w.se(0);
                }
            }
            Kind16::Skip => {}
        }
        // residual
        let i16 = matches!(d.kind, Kind16::I16 { .. });
        if i16 {
            let nc = self.nc_luma(mbx * 4, mby * 4);
            write_block(w, &d.luma_dc, Kind::Luma(nc));
        }
        for (blk, &(bx, by)) in BLK_XY.iter().enumerate() {
            let coded = if i16 { d.cbp_l != 0 } else { d.cbp_l & (1 << (blk / 4)) != 0 };
            if !coded {
                continue;
            }
            let nc = self.nc_luma(mbx * 4 + bx, mby * 4 + by);
            if i16 {
                write_block(w, &d.luma[blk][1..], Kind::Luma(nc));
            } else {
                write_block(w, &d.luma[blk], Kind::Luma(nc));
            }
        }
        if d.cbp_c > 0 {
            for plane in 0..2 {
                write_block(w, &d.cdc[plane], Kind::ChromaDc);
            }
        }
        if d.cbp_c == 2 {
            for plane in 0..2 {
                for blk in 0..4 {
                    let nc = self.nc_chroma(plane, mbx * 2 + (blk & 1), mby * 2 + (blk >> 1));
                    write_block(w, &d.cac[plane][blk][1..], Kind::Luma(nc));
                }
            }
        }
    }
}

fn build_sps(cfg: &EncoderConfig, mbw: usize, mbh: usize, level: u8) -> Vec<u8> {
    let mut w = BitWriter::new();
    w.put(66, 8); // profile_idc: Baseline
    w.put(0b0100_0000, 8); // constraint_set1: Constrained Baseline
    w.put(u32::from(level), 8);
    w.ue(0); // seq_parameter_set_id
    w.ue(0); // log2_max_frame_num_minus4: frame_num has 4 bits
    w.ue(2); // pic_order_cnt_type: output order is decode order
    w.ue(1); // max_num_ref_frames
    w.put(0, 1); // gaps_in_frame_num_value_allowed_flag
    w.ue(mbw as u32 - 1);
    w.ue(mbh as u32 - 1);
    w.put(1, 1); // frame_mbs_only_flag
    w.put(1, 1); // direct_8x8_inference_flag
    let (cr, cb) = ((mbw as u32 * 16 - cfg.width) / 2, (mbh as u32 * 16 - cfg.height) / 2);
    if cr > 0 || cb > 0 {
        w.put(1, 1);
        w.ue(0);
        w.ue(cr);
        w.ue(0);
        w.ue(cb);
    } else {
        w.put(0, 1);
    }
    w.put(0, 1); // vui_parameters_present_flag
    w.trailing();
    nal(3, 7, &w.into_bytes())
}

fn build_pps(qp: u8) -> Vec<u8> {
    let mut w = BitWriter::new();
    w.ue(0); // pic_parameter_set_id
    w.ue(0); // seq_parameter_set_id
    w.put(0, 1); // entropy_coding_mode_flag: CAVLC
    w.put(0, 1); // bottom_field_pic_order_in_frame_present_flag
    w.ue(0); // num_slice_groups_minus1
    w.ue(0); // num_ref_idx_l0_default_active_minus1
    w.ue(0); // num_ref_idx_l1_default_active_minus1
    w.put(0, 1); // weighted_pred_flag
    w.put(0, 2); // weighted_bipred_idc
    w.se(i32::from(qp) - 26); // pic_init_qp_minus26
    w.se(0); // pic_init_qs_minus26
    w.se(0); // chroma_qp_index_offset
    w.put(1, 1); // deblocking_filter_control_present_flag
    w.put(0, 1); // constrained_intra_pred_flag
    w.put(0, 1); // redundant_pic_cnt_present_flag
    w.trailing();
    nal(3, 8, &w.into_bytes())
}

#[cfg(test)]
mod tests;
