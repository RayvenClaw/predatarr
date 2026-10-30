//! Picture decoding: macroblocks (intra, inter, bidirectional and direct), DC/AC prediction, motion
//! vector prediction, dequantisation, video packets (resync markers) and concealment.

use super::bits::Bits;
use super::cov::{self, hit};
use super::idct::idct;
use super::mc::{self, Plane, Pos};
use super::tables_data as td;
use super::vlc::{ESCAPE, Rl, Tables, tables};
use super::{Picture, Pt, Vol, Vop};

#[derive(Clone, Copy, Default)]
pub struct MbMeta {
    pub intra: bool,
    pub is_8x8: bool,
    /// A P macroblock that was not coded (skipped).
    pub skipped: bool,
}

/// The bitstream is damaged at this point.
struct Fail;

const MV_BAD: i32 = 0xffff;

impl Picture {
    fn new(vol: &Vol, fill: u8) -> Picture {
        let (w, h) = (vol.mb_w * 16, vol.mb_h * 16);
        Picture {
            planes: [Plane::new(w, h, fill), Plane::new(w / 2, h / 2, 128), Plane::new(w / 2, h / 2, 128)],
            mvs: vec![[0; 2]; vol.mb_w * 2 * vol.mb_h * 2],
            meta: vec![MbMeta::default(); vol.mb_w * vol.mb_h],
        }
    }
}

fn median(a: i32, b: i32, c: i32) -> i32 {
    a.max(b).min(a.min(b).max(c))
}

fn round_chroma(x: i32) -> i32 {
    const TAB: [i32; 16] = [0, 0, 0, 1, 1, 1, 1, 1, 0, 0, 0, 0, 0, 0, 1, 1];
    TAB.get((x & 15) as usize).copied().unwrap_or(0) + (x >> 3)
}

fn ilog2(x: usize) -> u32 {
    if x == 0 { 0 } else { usize::BITS - 1 - x.leading_zeros() }
}

enum Dir {
    Fwd,
    Bwd,
}

struct D<'a> {
    vol: &'a Vol,
    vop: &'a Vop,
    t: &'static Tables,
    b: Bits<'a>,
    fwd: &'a Picture,
    bwd: Option<&'a Picture>,
    cur: Picture,
    /// DC predictors: luma (2 mb_w x 2 mb_h blocks), then the two chroma planes (mb_w x mb_h).
    dc: [Vec<i32>; 3],
    /// AC predictors per block: [0..8) the first column, [8..16) the first row (index 0 unused).
    ac: [Vec<[i16; 16]>; 3],
    qtab: Vec<u8>,
    done: Vec<bool>,
    mb_x: usize,
    mb_y: usize,
    resync_mb_x: usize,
    resync_mb_y: usize,
    first_slice_line: bool,
    last_resync: usize,
    qscale: i32,
    ac_pred: bool,
    last_mv: [[i32; 2]; 2],
    pp: i64,
    pb: i64,
    blocks: [[i32; 64]; 6],
}

pub(super) fn decode_picture(
    vol: &Vol,
    vop: &Vop,
    bits: Bits,
    fwd: Option<&Picture>,
    bwd: Option<&Picture>,
    pp_pb: (i64, i64),
) -> (Picture, usize) {
    let grey;
    let fwd_ref = match fwd {
        Some(f) => f,
        None => {
            grey = Picture::new(vol, 128);
            &grey
        }
    };
    let (luma_blocks, mbs) = (vol.mb_w * 2 * vol.mb_h * 2, vol.mb_w * vol.mb_h);
    let mut d = D {
        vol,
        vop,
        t: tables(),
        b: bits,
        fwd: fwd_ref,
        bwd,
        cur: Picture::new(vol, 128),
        dc: [vec![1024; luma_blocks], vec![1024; mbs], vec![1024; mbs]],
        ac: [vec![[0; 16]; luma_blocks], vec![[0; 16]; mbs], vec![[0; 16]; mbs]],
        qtab: vec![0; mbs],
        done: vec![false; mbs],
        mb_x: 0,
        mb_y: 0,
        resync_mb_x: 0,
        resync_mb_y: 0,
        first_slice_line: true,
        last_resync: 0,
        qscale: vop.qscale.clamp(1, 31),
        ac_pred: false,
        last_mv: [[0; 2]; 2],
        pp: pp_pb.0,
        pb: pp_pb.1,
        blocks: [[0; 64]; 6],
    };
    d.run();
    d.conceal();
    let end = d.b.pos();
    (d.cur, end)
}

impl<'a> D<'a> {
    fn mb_total(&self) -> usize {
        self.vol.mb_w * self.vol.mb_h
    }

    fn mb_idx(&self) -> usize {
        self.mb_y * self.vol.mb_w + self.mb_x
    }

    // ---- the picture loop ---------------------------------------------------------------------

    fn run(&mut self) {
        let mut guard = 0usize;
        while self.mb_y < self.vol.mb_h {
            let failed = self.decode_slice().is_err();
            if self.mb_y >= self.vol.mb_h {
                break;
            }
            guard += 1;
            if guard > self.mb_total() + 8 {
                break;
            }
            // find the next video packet: where it should be, then anywhere after the last one
            if !self.resync(failed) {
                break;
            }
        }
    }

    /// Decodes macroblocks from the current position until the packet ends, the picture ends or
    /// the data is damaged.
    fn decode_slice(&mut self) -> Result<(), Fail> {
        self.last_resync = self.b.pos();
        self.first_slice_line = true;
        self.resync_mb_x = self.mb_x;
        self.resync_mb_y = self.mb_y;
        while self.mb_y < self.vol.mb_h {
            while self.mb_x < self.vol.mb_w {
                if self.resync_mb_x == self.mb_x && self.resync_mb_y + 1 == self.mb_y {
                    self.first_slice_line = false;
                }
                let idx = self.mb_idx();
                let ended = self.decode_mb()?;
                if let Some(d) = self.done.get_mut(idx) {
                    *d = true;
                }
                if self.b.overrun() {
                    return Err(Fail);
                }
                self.mb_x += 1;
                if ended {
                    if self.mb_x >= self.vol.mb_w {
                        self.mb_x = 0;
                        self.mb_y += 1;
                    }
                    return Ok(());
                }
            }
            self.mb_x = 0;
            self.mb_y += 1;
        }
        Ok(())
    }

    /// Finds and reads the next video packet header. After damage the search starts at the last
    /// packet start, after a clean packet end where the marker should be.
    fn resync(&mut self, damaged: bool) -> bool {
        if !damaged {
            self.b.skip(1);
            self.b.align();
            if self.b.peek(16) == 0 {
                let pos = self.b.pos();
                if self.packet_header().is_ok() {
                    self.clean_buffers();
                    return true;
                }
                self.b.seek(pos);
            }
        }
        // not where it should be: look for a marker from the last packet start on
        self.b.seek(self.last_resync);
        self.b.align();
        while self.b.left() > 16 + 1 + 5 + 5 {
            if self.b.peek(16) == 0 {
                let bak = self.b.pos();
                if self.packet_header().is_ok() {
                    self.clean_buffers();
                    return true;
                }
                self.b.seek(bak);
            }
            self.b.skip(8);
        }
        false
    }

    fn prefix_length(&self) -> u32 {
        match self.vop.pt {
            Pt::I => 16,
            Pt::P => self.vop.f_code + 15,
            Pt::B => self.vop.f_code.max(self.vop.b_code).max(2) + 15,
        }
    }

    fn packet_header(&mut self) -> Result<(), Fail> {
        let mb_num_bits = ilog2(self.mb_total().saturating_sub(1)) + 1;
        if self.b.pos() + 20 > self.b.total() {
            return Err(Fail);
        }
        let mut len = 0;
        while len < 32 {
            if self.b.bit() {
                break;
            }
            len += 1;
        }
        if len != self.prefix_length() {
            return Err(Fail);
        }
        let mb_num = self.b.get(mb_num_bits) as usize;
        if mb_num >= self.mb_total() || mb_num == 0 {
            return Err(Fail);
        }
        self.mb_x = mb_num % self.vol.mb_w;
        self.mb_y = mb_num / self.vol.mb_w;
        let q = self.b.get(self.vol.quant_precision) as i32;
        if q != 0 {
            self.qscale = q.clamp(1, 31);
        }
        if self.b.bit() {
            // header extension: modulo time base, time increment, coding type, thresholds, f_codes
            while self.b.bit() {
                if self.b.overrun() {
                    return Err(Fail);
                }
            }
            self.b.skip(1 + self.vol.time_increment_bits + 1 + 2 + 3);
            if self.vop.pt != Pt::I {
                self.b.skip(3);
            }
            if self.vop.pt == Pt::B {
                self.b.skip(3);
            }
        }
        if self.b.overrun() {
            return Err(Fail);
        }
        hit(cov::PACKET_HEADER);
        Ok(())
    }

    /// Forgets the predictors of everything before the new packet: they belong to another packet.
    fn clean_buffers(&mut self) {
        let mb_w = self.vol.mb_w;
        let first = self.mb_y * mb_w + self.mb_x;
        // luma blocks from the one up-left of the packet's first macroblock, two block rows long
        let lw = mb_w * 2;
        let l_start = (2 * self.mb_y).saturating_sub(1) * lw + (2 * self.mb_x).saturating_sub(1);
        if let Some(a) = self.ac.get_mut(0) {
            for e in a.iter_mut().skip(l_start).take(lw * 2 + 1) {
                *e = [0; 16];
            }
        }
        let c_start = first.saturating_sub(mb_w + 1);
        for p in 1..3 {
            if let Some(a) = self.ac.get_mut(p) {
                for e in a.iter_mut().skip(c_start).take(mb_w + 1) {
                    *e = [0; 16];
                }
            }
        }
        self.last_mv[0] = [0; 2];
        self.last_mv[1] = [0; 2];
    }

    /// Fills what was never decoded from the previous picture (or leaves it mid-grey).
    fn conceal(&mut self) {
        let mb_w = self.vol.mb_w;
        for idx in 0..self.mb_total() {
            if self.done.get(idx).copied().unwrap_or(true) {
                continue;
            }
            hit(cov::CONCEALED);
            let (mx, my) = (idx % mb_w, idx / mb_w);
            for (p, n) in [(0usize, 16usize), (1, 8), (2, 8)] {
                let (Some(src), Some(dst)) = (self.fwd.planes.get(p), self.cur.planes.get_mut(p)) else { continue };
                for r in 0..n {
                    let start = (my * n + r) * dst.w + mx * n;
                    if let (Some(s), Some(d)) = (src.data.get(start..start + n), dst.data.get_mut(start..start + n)) {
                        d.copy_from_slice(s);
                    }
                }
            }
        }
    }

    // ---- resync detection (the end of a packet or of the picture) ------------------------------

    /// The macroblock number of the next video packet when one starts right here (or the number
    /// of macroblocks when only padding is left); 0 when none does.
    fn is_resync(&mut self) -> isize {
        let pt_num: u32 = match self.vop.pt {
            Pt::I => 1,
            Pt::P => 2,
            Pt::B => 3,
        };
        let mut bits_count = self.b.pos();
        let mut v = self.b.peek(16);
        while v <= 0xFF {
            if self.vop.pt == Pt::B || (v >> (8 - pt_num)) != 1 {
                break;
            }
            self.b.skip(8 + pt_num);
            bits_count += 8 + pt_num as usize;
            v = self.b.peek(16);
        }
        if bits_count + 8 >= self.b.total() {
            v >>= 8;
            v |= 0x7F >> (7 - (bits_count & 7) as u32);
            if v == 0x7F {
                return self.mb_total() as isize;
            }
        } else {
            const PREFIX: [u32; 8] = [0x7F00, 0x7E00, 0x7C00, 0x7800, 0x7000, 0x6000, 0x4000, 0x0000];
            if PREFIX.get(bits_count & 7).copied() == Some(v) {
                let saved = self.b.pos();
                self.b.skip(1);
                self.b.align();
                let mut len = 0;
                while len < 32 {
                    if self.b.bit() {
                        break;
                    }
                    len += 1;
                }
                let mb_num_bits = ilog2(self.mb_total().saturating_sub(1)) + 1;
                let mut mb_num = self.b.get(mb_num_bits) as isize;
                if mb_num == 0 || mb_num as usize > self.mb_total() || self.b.pos() + 6 > self.b.total() {
                    mb_num = -1;
                }
                self.b.seek(saved);
                if len >= self.prefix_length() {
                    return mb_num;
                }
            }
        }
        0
    }

    // ---- macroblock layer ---------------------------------------------------------------------

    /// Decodes one macroblock and reconstructs it; `true` when it was the last one of its packet.
    fn decode_mb(&mut self) -> Result<bool, Fail> {
        match self.vop.pt {
            Pt::I => self.mb_intra_frame()?,
            Pt::P => self.mb_p()?,
            Pt::B => self.mb_b()?,
        }
        let idx = self.mb_idx();
        if let Some(q) = self.qtab.get_mut(idx) {
            *q = self.qscale as u8;
        }
        let next = self.is_resync();
        if next != 0 {
            let here = (self.mb_idx() + 1) as isize;
            if here >= next {
                return Ok(true);
            }
            if self.vop.pt == Pt::B {
                let nxt = self.mb_idx() + 1;
                if self.bwd.and_then(|p| p.meta.get(nxt)).is_some_and(|m| m.skipped) {
                    return Ok(false);
                }
            }
            return Ok(true);
        }
        Ok(false)
    }

    fn set_qscale(&mut self, q: i32) {
        self.qscale = q.clamp(1, 31);
    }

    fn mb_intra_frame(&mut self) -> Result<(), Fail> {
        let cbpc = loop {
            let c = self.t.intra_mcbpc.decode(&mut self.b).ok_or(Fail)?;
            if c != 8 {
                break c;
            }
        };
        hit(cov::I_MB);
        self.intra_mb(u32::from(cbpc), cbpc & 4 != 0)
    }

    fn mb_p(&mut self) -> Result<(), Fail> {
        let idx = self.mb_idx();
        let cbpc = loop {
            if self.b.bit() {
                // not coded: a copy of the same place in the previous picture
                hit(cov::P_SKIP);
                self.clean_intra_entries();
                if let Some(m) = self.cur.meta.get_mut(idx) {
                    m.skipped = true;
                }
                self.predict(Dir::Fwd, [[0; 2]; 4], false, false);
                return Ok(());
            }
            let c = self.t.inter_mcbpc.decode(&mut self.b).ok_or(Fail)?;
            if c != 20 {
                break u32::from(c);
            }
        };
        let dquant = cbpc & 8 != 0;
        if cbpc & 4 != 0 {
            hit(cov::P_INTRA);
            return self.intra_mb(cbpc, dquant);
        }
        let cbpy = u32::from(self.t.cbpy.decode(&mut self.b).ok_or(Fail)?) ^ 0x0F;
        let cbp = (cbpc & 3) | (cbpy << 2);
        if dquant {
            const Q: [i32; 4] = [-1, -2, 1, 2];
            let q = Q.get(self.b.get(2) as usize).copied().unwrap_or(0);
            self.set_qscale(self.qscale + q);
        }
        let mut mvs = [[0i32; 2]; 4];
        let is_8x8 = cbpc & 16 != 0;
        hit(if is_8x8 { cov::P_8X8 } else { cov::P_16X16 });
        if dquant {
            hit(cov::DQUANT_P);
        }
        if !is_8x8 {
            let (px, py) = self.pred_motion(0);
            let mx = self.decode_motion(px, self.vop.f_code)?;
            let my = self.decode_motion(py, self.vop.f_code)?;
            mvs = [[mx, my]; 4];
            self.set_mvs(mvs);
        } else {
            for i in 0..4 {
                let (px, py) = self.pred_motion(i);
                let mx = self.decode_motion(px, self.vop.f_code)?;
                let my = self.decode_motion(py, self.vop.f_code)?;
                if let Some(m) = mvs.get_mut(i) {
                    *m = [mx, my];
                }
                self.set_mv_block(i, [mx, my]);
            }
        }
        if let Some(m) = self.cur.meta.get_mut(idx) {
            m.is_8x8 = is_8x8;
        }
        for i in 0..6 {
            self.read_block(i, cbp & (32 >> i) != 0, false, false)?;
        }
        self.clean_intra_entries();
        self.predict(Dir::Fwd, mvs, is_8x8, false);
        self.add_residuals(cbp);
        Ok(())
    }

    /// An intra macroblock of an I or P picture.
    fn intra_mb(&mut self, cbpc: u32, dquant: bool) -> Result<(), Fail> {
        let idx = self.mb_idx();
        self.ac_pred = self.b.bit();
        let cbpy = u32::from(self.t.cbpy.decode(&mut self.b).ok_or(Fail)?);
        let cbp = (cbpc & 3) | (cbpy << 2);
        // the threshold is compared with the quantiser from before this macroblock's change
        let use_dc_vlc = self.qscale < i32::from(self.vop.intra_dc_threshold);
        if self.ac_pred {
            hit(cov::AC_PRED);
        }
        if !use_dc_vlc {
            hit(cov::DC_IN_AC);
        }
        if dquant {
            hit(cov::DQUANT_INTRA);
            const Q: [i32; 4] = [-1, -2, 1, 2];
            let q = Q.get(self.b.get(2) as usize).copied().unwrap_or(0);
            self.set_qscale(self.qscale + q);
        }
        if let Some(m) = self.cur.meta.get_mut(idx) {
            m.intra = true;
        }
        for i in 0..6 {
            self.read_block(i, cbp & (32 >> i) != 0, true, use_dc_vlc)?;
        }
        // reconstruct
        for n in 0..6 {
            let mut blk = self.blocks.get(n).copied().unwrap_or([0; 64]);
            self.dequant(&mut blk, n, true);
            idct(&mut blk);
            let (plane, x, y) = self.block_pos(n);
            if let Some(p) = self.cur.planes.get_mut(plane) {
                put_block(p, x, y, &blk);
            }
        }
        Ok(())
    }

    fn mb_b(&mut self) -> Result<(), Fail> {
        let idx = self.mb_idx();
        if self.mb_x == 0 {
            self.last_mv = [[0; 2]; 2];
        }
        let bwd = self.bwd.ok_or(Fail)?;
        if bwd.meta.get(idx).is_some_and(|m| m.skipped) {
            // not coded in the next P picture: not coded here either, copied from the previous one
            hit(cov::B_COLOCATED_SKIPPED);
            self.clean_intra_entries();
            self.predict(Dir::Fwd, [[0; 2]; 4], false, false);
            return Ok(());
        }
        let mut mvs_f = [[0i32; 2]; 4];
        let mut mvs_b = [[0i32; 2]; 4];
        let (has_f, has_b, is8);
        let cbp;
        if self.b.bit() {
            // modb = 1: direct mode with no coefficients and no delta vector
            cbp = 0;
            hit(cov::B_DIRECT_SKIP);
            (mvs_f, mvs_b, is8) = self.direct_mvs(0, 0, bwd, idx);
            (has_f, has_b) = (true, true);
        } else {
            let modb2 = self.b.bit();
            let mb_type = self.t.mb_type_b.decode(&mut self.b).ok_or(Fail)?;
            cbp = if modb2 { 0 } else { self.b.get(6) };
            let direct = mb_type == 0;
            if !direct && cbp != 0 && self.b.bit() {
                hit(cov::DQUANT_B);
                let d = if self.b.bit() { 2 } else { -2 };
                self.set_qscale(self.qscale + d);
            }
            hit(match mb_type {
                0 => cov::B_DIRECT_DELTA,
                1 => cov::B_INTERPOLATE,
                2 => cov::B_BACKWARD,
                _ => cov::B_FORWARD,
            });
            if direct {
                let dx = self.decode_motion(0, 1)?;
                let dy = self.decode_motion(0, 1)?;
                (mvs_f, mvs_b, is8) = self.direct_mvs(dx, dy, bwd, idx);
                (has_f, has_b) = (true, true);
            } else {
                // 1: both directions, 2: backward, 3: forward
                is8 = false;
                has_f = mb_type == 1 || mb_type == 3;
                has_b = mb_type == 1 || mb_type == 2;
                if has_f {
                    let mx = self.decode_motion(self.last_mv[0][0], self.vop.f_code)?;
                    let my = self.decode_motion(self.last_mv[0][1], self.vop.f_code)?;
                    self.last_mv[0] = [mx, my];
                    mvs_f = [[mx, my]; 4];
                }
                if has_b {
                    let mx = self.decode_motion(self.last_mv[1][0], self.vop.b_code)?;
                    let my = self.decode_motion(self.last_mv[1][1], self.vop.b_code)?;
                    self.last_mv[1] = [mx, my];
                    mvs_b = [[mx, my]; 4];
                }
            }
        }
        for i in 0..6 {
            self.read_block(i, cbp & (32 >> i) != 0, false, false)?;
        }
        self.clean_intra_entries();
        if has_f {
            self.predict(Dir::Fwd, mvs_f, is8, false);
        }
        if has_b {
            self.predict(Dir::Bwd, mvs_b, is8, has_f);
        }
        self.add_residuals(cbp);
        Ok(())
    }

    /// The forward and backward vectors of a direct-mode macroblock: the vector of the same
    /// block in the next P picture scaled by the picture distances, plus the delta. The last value
    /// says whether prediction runs per 8x8 block.
    fn direct_mvs(&self, dx: i32, dy: i32, bwd: &Picture, idx: usize) -> ([[i32; 2]; 4], [[i32; 2]; 4], bool) {
        // picture distances come from 16-bit time fields; clamped so the products below cannot overflow
        let (pp, pb) = (self.pp.clamp(1, 1 << 16) as i32, self.pb.clamp(-(1 << 16), 1 << 16) as i32);
        let (bw, mb_w) = (self.vol.mb_w * 2, self.vol.mb_w);
        let (mx_, my_) = (idx % mb_w, idx / mb_w);
        let eight = bwd.meta.get(idx).is_some_and(|m| m.is_8x8);
        hit(if eight { cov::DIRECT_8X8 } else { cov::DIRECT_16X16 });
        if !eight && self.vol.quarter_sample {
            hit(cov::B_DIRECT_8X8_QPEL);
        }
        let one = |i: usize| -> ([i32; 2], [i32; 2]) {
            let bx = 2 * mx_ + (i & 1);
            let by = 2 * my_ + (i >> 1);
            let p = bwd.mvs.get(by * bw + bx).copied().unwrap_or([0; 2]);
            let comp = |p: i32, d: i32| -> (i32, i32) {
                let f = p * pb / pp + d;
                (f, if d != 0 { f - p } else { p * (pb - pp) / pp })
            };
            let (fx, bx2) = comp(p[0], dx);
            let (fy, by2) = comp(p[1], dy);
            ([fx, fy], [bx2, by2])
        };
        let mut f = [[0; 2]; 4];
        let mut b = [[0; 2]; 4];
        if eight {
            for i in 0..4 {
                let (fi, bi) = one(i);
                if let (Some(a), Some(c)) = (f.get_mut(i), b.get_mut(i)) {
                    *a = fi;
                    *c = bi;
                }
            }
            (f, b, true)
        } else {
            let (f0, b0) = one(0);
            // quarter-pel prediction treats the four equal vectors as 8x8 blocks
            ([f0; 4], [b0; 4], self.vol.quarter_sample)
        }
    }

    // ---- motion vectors -----------------------------------------------------------------------

    fn decode_motion(&mut self, pred: i32, f_code: u32) -> Result<i32, Fail> {
        let code = i32::from(self.t.mv.decode(&mut self.b).ok_or(Fail)?);
        if code == 0 {
            return Ok(pred);
        }
        let sign = self.b.bit();
        let shift = f_code - 1;
        let mut val = code;
        if shift > 0 {
            val = (val - 1) << shift;
            val |= self.b.get(shift) as i32;
            val += 1;
        }
        if sign {
            val = -val;
        }
        val += pred;
        let bits = 5 + f_code;
        let val = (val << (32 - bits)) >> (32 - bits);
        if val >= MV_BAD { Err(Fail) } else { Ok(val) }
    }

    fn mv_at(&self, bx: isize, by: isize) -> [i32; 2] {
        let (w, h) = ((self.vol.mb_w * 2) as isize, (self.vol.mb_h * 2) as isize);
        if bx < 0 || by < 0 || bx >= w || by >= h {
            return [0; 2];
        }
        self.cur.mvs.get((by * w + bx) as usize).copied().unwrap_or([0; 2])
    }

    fn set_mv_block(&mut self, i: usize, mv: [i32; 2]) {
        let bw = self.vol.mb_w * 2;
        let (bx, by) = (2 * self.mb_x + (i & 1), 2 * self.mb_y + (i >> 1));
        if let Some(m) = self.cur.mvs.get_mut(by * bw + bx) {
            *m = mv;
        }
    }

    fn set_mvs(&mut self, mvs: [[i32; 2]; 4]) {
        for (i, m) in mvs.iter().enumerate() {
            self.set_mv_block(i, *m);
        }
    }

    /// The predictor of the vector of block `block` (0..4) of this macroblock: the median of three
    /// neighbours, with the special cases of the first row of a video packet.
    fn pred_motion(&mut self, block: usize) -> (i32, i32) {
        const OFF: [isize; 4] = [2, 1, 1, -1];
        let bx = (2 * self.mb_x + (block & 1)) as isize;
        let by = (2 * self.mb_y + (block >> 1)) as isize;
        let off = OFF.get(block).copied().unwrap_or(0);
        let mut a = self.mv_at(bx - 1, by);
        if self.first_slice_line && block < 3 {
            match block {
                0 => {
                    if self.mb_x == self.resync_mb_x {
                        return (0, 0);
                    } else if self.mb_x + 1 == self.resync_mb_x {
                        let c = self.mv_at(bx + off, by - 1);
                        if self.mb_x == 0 {
                            return (c[0], c[1]);
                        }
                        return (median(a[0], 0, c[0]), median(a[1], 0, c[1]));
                    }
                    return (a[0], a[1]);
                }
                1 => {
                    if self.mb_x + 1 == self.resync_mb_x {
                        let c = self.mv_at(bx + off, by - 1);
                        return (median(a[0], 0, c[0]), median(a[1], 0, c[1]));
                    }
                    return (a[0], a[1]);
                }
                _ => {
                    let b = self.mv_at(bx, by - 1);
                    let c = self.mv_at(bx + off, by - 1);
                    if self.mb_x == self.resync_mb_x {
                        // the reference decoder clears the stored vector of the left block here
                        a = [0; 2];
                        let w = (self.vol.mb_w * 2) as isize;
                        if bx > 0
                            && let Some(m) = self.cur.mvs.get_mut((by * w + bx - 1) as usize)
                        {
                            *m = [0; 2];
                        }
                    }
                    return (median(a[0], b[0], c[0]), median(a[1], b[1], c[1]));
                }
            }
        }
        let b = self.mv_at(bx, by - 1);
        let c = self.mv_at(bx + off, by - 1);
        (median(a[0], b[0], c[0]), median(a[1], b[1], c[1]))
    }

    // ---- blocks -------------------------------------------------------------------------------

    /// (plane, block x, block y, plane width in blocks, plane height in blocks) of block `n`.
    fn blk_loc(&self, n: usize) -> (usize, isize, isize, isize, isize) {
        if n < 4 {
            (
                0,
                (2 * self.mb_x + (n & 1)) as isize,
                (2 * self.mb_y + (n >> 1)) as isize,
                (2 * self.vol.mb_w) as isize,
                (2 * self.vol.mb_h) as isize,
            )
        } else {
            (n - 3, self.mb_x as isize, self.mb_y as isize, self.vol.mb_w as isize, self.vol.mb_h as isize)
        }
    }

    fn block_pos(&self, n: usize) -> (usize, usize, usize) {
        if n < 4 {
            (0, self.mb_x * 16 + (n & 1) * 8, self.mb_y * 16 + (n >> 1) * 8)
        } else {
            (n - 3, self.mb_x * 8, self.mb_y * 8)
        }
    }

    fn dc_get(&self, p: usize, bx: isize, by: isize, w: isize, h: isize) -> i32 {
        if bx < 0 || by < 0 || bx >= w || by >= h {
            return 1024;
        }
        self.dc.get(p).and_then(|v| v.get((by * w + bx) as usize)).copied().unwrap_or(1024)
    }

    /// Resets the predictors of this macroblock: a macroblock that is not intra predicts nothing.
    fn clean_intra_entries(&mut self) {
        for n in 0..6 {
            let (p, bx, by, w, _) = self.blk_loc(n);
            let at = (by * w + bx) as usize;
            if let Some(d) = self.dc.get_mut(p).and_then(|v| v.get_mut(at)) {
                *d = 1024;
            }
            if let Some(a) = self.ac.get_mut(p).and_then(|v| v.get_mut(at)) {
                *a = [0; 16];
            }
        }
    }

    /// The predicted DC (adding it to `level_in`) and the prediction direction (0 left, 1 top).
    fn pred_dc(&mut self, n: usize, level_in: i32, store: bool) -> (i32, u8) {
        let (p, bx, by, w, h) = self.blk_loc(n);
        let q = self.qscale as usize;
        let scale =
            i32::from(if n < 4 { td::Y_DC_SCALE.get(q) } else { td::C_DC_SCALE.get(q) }.copied().unwrap_or(8)).max(1);
        let a0 = self.dc_get(p, bx - 1, by, w, h);
        let mut b0 = self.dc_get(p, bx - 1, by - 1, w, h);
        let mut c0 = self.dc_get(p, bx, by - 1, w, h);
        let mut a = a0;
        if self.first_slice_line && n != 3 {
            if n != 2 {
                b0 = 1024;
                c0 = 1024;
            }
            if n != 1 && self.mb_x == self.resync_mb_x {
                b0 = 1024;
                a = 1024;
            }
        }
        if self.mb_x == self.resync_mb_x && self.mb_y == self.resync_mb_y + 1 && (n == 0 || n == 4 || n == 5) {
            b0 = 1024;
        }
        if (a, b0, c0) != (a0, self.dc_get(p, bx - 1, by - 1, w, h), self.dc_get(p, bx, by - 1, w, h)) {
            hit(cov::FIRST_SLICE_PRED);
        }
        let (pred, dir) = if (a - b0).abs() < (b0 - c0).abs() { (c0, 1u8) } else { (a, 0u8) };
        let pred = (pred + (scale >> 1)) / scale;
        let level = level_in + pred;
        let mut v = level * scale;
        if v & !2047 != 0 {
            v = if v < 0 { 0 } else { 2047 };
        }
        if store && let Some(d) = self.dc.get_mut(p).and_then(|vv| vv.get_mut((by * w + bx) as usize)) {
            *d = v;
        }
        (level, dir)
    }

    /// AC prediction from the left or top block, and the copy of this block's first row and column.
    fn pred_ac(&mut self, n: usize, blk: &mut [i32; 64], dir: u8) {
        let (p, bx, by, w, h) = self.blk_loc(n);
        let at = (by * w + bx) as usize;
        if self.ac_pred {
            let (nbx, nby) = if dir == 0 { (bx - 1, by) } else { (bx, by - 1) };
            let inside = nbx >= 0 && nby >= 0 && nbx < w && nby < h;
            let nb = if inside {
                self.ac.get(p).and_then(|v| v.get((nby * w + nbx) as usize)).copied().unwrap_or([0; 16])
            } else {
                [0; 16]
            };
            // the neighbour's macroblock, for the rescale when its quantiser differs
            let (nmx, nmy) = if dir == 0 {
                (self.mb_x as isize - 1, self.mb_y as isize)
            } else {
                (self.mb_x as isize, self.mb_y as isize - 1)
            };
            let nq = if nmx >= 0 && nmy >= 0 {
                self.qtab.get(nmy as usize * self.vol.mb_w + nmx as usize).copied().map_or(self.qscale, i32::from)
            } else {
                self.qscale
            };
            let same_mb = if dir == 0 { n == 1 || n == 3 } else { n == 2 || n == 3 };
            let at_edge = if dir == 0 { self.mb_x == 0 } else { self.mb_y == 0 };
            let plain = at_edge || self.qscale == nq || same_mb;
            if !plain {
                hit(cov::AC_RESCALE);
            }
            for i in 1..8 {
                let v = i32::from(nb.get(if dir == 0 { i } else { i + 8 }).copied().unwrap_or(0));
                let v = if plain {
                    v
                } else {
                    // ROUNDED_DIV(v * nq, qscale)
                    let num = v * nq;
                    let q = self.qscale;
                    (if num >= 0 { num + (q >> 1) } else { num - (q >> 1) }) / q
                };
                let pos = if dir == 0 { i * 8 } else { i };
                if let Some(c) = blk.get_mut(pos) {
                    *c += v;
                }
            }
        }
        if let Some(a) = self.ac.get_mut(p).and_then(|v| v.get_mut(at)) {
            for i in 1..8 {
                if let Some(e) = a.get_mut(i) {
                    *e = blk.get(i * 8).copied().unwrap_or(0) as i16;
                }
                if let Some(e) = a.get_mut(8 + i) {
                    *e = blk.get(i).copied().unwrap_or(0) as i16;
                }
            }
        }
    }

    /// One (last, run, level) of the coefficient code, with the three escapes resolved. Level is
    /// signed and not yet dequantised; the position advances by `run + 1`.
    fn read_coef(&mut self, rl: &Rl) -> Result<(bool, i32, i32), Fail> {
        let sym = rl.vlc.decode(&mut self.b).ok_or(Fail)?;
        if sym != ESCAPE {
            let (last, run, level) = rl.entry(sym);
            let neg = self.b.bit();
            let l = i32::from(level);
            return Ok((last, i32::from(run), if neg { -l } else { l }));
        }
        if !self.b.bit() {
            // first escape: the level grows by the largest level of that run
            hit(cov::ESC1);
            let s2 = rl.vlc.decode(&mut self.b).ok_or(Fail)?;
            if s2 == ESCAPE {
                return Err(Fail);
            }
            let (last, run, level) = rl.entry(s2);
            let add = rl.max_level.get(usize::from(last)).and_then(|a| a.get(usize::from(run))).copied().unwrap_or(0);
            let l = i32::from(level) + i32::from(add);
            let neg = self.b.bit();
            return Ok((last, i32::from(run), if neg { -l } else { l }));
        }
        if !self.b.bit() {
            // second escape: the run grows by the longest run of that level, plus one
            hit(cov::ESC2);
            let s2 = rl.vlc.decode(&mut self.b).ok_or(Fail)?;
            if s2 == ESCAPE {
                return Err(Fail);
            }
            let (last, run, level) = rl.entry(s2);
            let add = rl.max_run.get(usize::from(last)).and_then(|a| a.get(usize::from(level))).copied().unwrap_or(0);
            let neg = self.b.bit();
            let l = i32::from(level);
            return Ok((last, i32::from(run) + i32::from(add) + 1, if neg { -l } else { l }));
        }
        // third escape: last, run and a 12-bit level in the clear, between markers
        hit(cov::ESC3);
        let last = self.b.bit();
        let run = self.b.get(6) as i32;
        if !self.b.bit() {
            return Err(Fail);
        }
        let level = ((self.b.get(12) as i32) << 20) >> 20;
        if !self.b.bit() {
            return Err(Fail);
        }
        Ok((last, run, level))
    }

    fn read_block(&mut self, n: usize, coded: bool, intra: bool, use_dc_vlc: bool) -> Result<(), Fail> {
        let mut blk = [0i32; 64];
        let mut dir = 0u8;
        let mut i: i32 = -1;
        if intra {
            if use_dc_vlc {
                let table = if n < 4 { &self.t.dc_lum } else { &self.t.dc_chrom };
                let code = u32::from(table.decode(&mut self.b).ok_or(Fail)?);
                let level = if code == 0 {
                    0
                } else {
                    let l = self.b.xbits(code);
                    if code > 8 {
                        hit(cov::DC_LARGE);
                        self.b.skip(1); // marker bit
                    }
                    l
                };
                let (v, d) = self.pred_dc(n, level, true);
                if let Some(b0) = blk.get_mut(0) {
                    *b0 = v;
                }
                dir = d;
                i = 0;
            } else {
                dir = self.pred_dc(n, 0, false).1;
            }
        } else if !coded {
            if let Some(b) = self.blocks.get_mut(n) {
                *b = blk;
            }
            return Ok(());
        }
        if coded {
            let scan: &[u8; 64] = if intra && self.ac_pred {
                if dir == 0 { &td::ALT_VERTICAL } else { &td::ALT_HORIZONTAL }
            } else {
                &td::ZIGZAG
            };
            let t = self.t;
            let rl = if intra { &t.intra_rl } else { &t.inter_rl };
            loop {
                let (last, run, level) = self.read_coef(rl)?;
                i += run + 1;
                if i < 0 || i > if last { 63 } else { 62 } {
                    return Err(Fail);
                }
                let pos = usize::from(scan.get(i as usize).copied().unwrap_or(0));
                if let Some(c) = blk.get_mut(pos) {
                    *c = level;
                }
                if last {
                    break;
                }
                if self.b.overrun() {
                    return Err(Fail);
                }
            }
        }
        if intra {
            if !use_dc_vlc {
                let b0 = blk.first().copied().unwrap_or(0);
                let v = self.pred_dc(n, b0, true).0;
                if let Some(c) = blk.get_mut(0) {
                    *c = v;
                }
            }
            self.pred_ac(n, &mut blk, dir);
        }
        if let Some(b) = self.blocks.get_mut(n) {
            *b = blk;
        }
        Ok(())
    }

    /// Dequantisation of the coefficients of block `n` (both quantisation types).
    fn dequant(&self, blk: &mut [i32; 64], n: usize, intra: bool) {
        let q = self.qscale;
        let qmul = q * 2;
        let qadd = (q - 1) | 1;
        let mut sum = 0i32;
        let start = if intra {
            let dcs = i32::from(
                if n < 4 { td::Y_DC_SCALE.get(q as usize) } else { td::C_DC_SCALE.get(q as usize) }
                    .copied()
                    .unwrap_or(8),
            );
            if let Some(b0) = blk.get_mut(0) {
                let dc = *b0 * dcs;
                if !(-2048..=2047).contains(&dc) {
                    hit(cov::SATURATED);
                }
                *b0 = dc.clamp(-2048, 2047);
                sum += *b0;
            }
            1
        } else {
            0
        };
        let matrix = if intra { &self.vol.intra_matrix } else { &self.vol.inter_matrix };
        for i in start..64 {
            let Some(c) = blk.get_mut(i) else { break };
            let level = *c;
            if level != 0 {
                let a = level.abs();
                let m = i32::from(matrix.get(i).copied().unwrap_or(16));
                let v = if self.vol.mpeg_quant {
                    let r = if intra { (a * qmul * m) >> 4 } else { (((a << 1) + 1) * qmul * m) >> 5 };
                    if level < 0 { -r } else { r }
                } else if level < 0 {
                    level * qmul - qadd
                } else {
                    level * qmul + qadd
                };
                if !(-2048..=2047).contains(&v) {
                    hit(cov::SATURATED);
                }
                *c = v.clamp(-2048, 2047);
            }
            sum += *c;
        }
        if self.vol.mpeg_quant {
            hit(cov::MPEG_QUANT_BLOCK);
        }
        if self.vol.mpeg_quant && sum & 1 == 0 {
            hit(cov::MISMATCH_TOGGLE);
            if let Some(c) = blk.get_mut(63) {
                *c ^= 1;
            }
        }
    }

    fn add_residuals(&mut self, cbp: u32) {
        for n in 0..6 {
            if cbp & (32 >> n) == 0 {
                continue;
            }
            let mut blk = self.blocks.get(n).copied().unwrap_or([0; 64]);
            self.dequant(&mut blk, n, false);
            idct(&mut blk);
            let (plane, x, y) = self.block_pos(n);
            if let Some(p) = self.cur.planes.get_mut(plane) {
                add_block(p, x, y, &blk);
            }
        }
    }

    // ---- motion compensation ------------------------------------------------------------------

    /// Predicts this macroblock from the reference of direction `dir` with the vectors `mvs`
    /// (all four equal unless `is8`), replacing what is in the picture or, with `avg`, averaging.
    fn predict(&mut self, dir: Dir, mvs: [[i32; 2]; 4], is8: bool, avg: bool) {
        let refp: &'a Picture = match dir {
            Dir::Fwd => self.fwd,
            Dir::Bwd => match self.bwd {
                Some(b) => b,
                None => return,
            },
        };
        let no_rnd = self.vop.no_rounding && self.vop.pt != Pt::B;
        if no_rnd {
            hit(cov::NO_ROUNDING);
        }
        let qpel = self.vol.quarter_sample;
        let (x0, y0) = ((self.mb_x * 16) as i32, (self.mb_y * 16) as i32);
        let mut pred = [0u8; 256];
        let Some(rp) = refp.planes.first() else { return };
        if !is8 {
            let [mx, my] = mvs.first().copied().unwrap_or([0; 2]);
            if qpel {
                hit(cov::QPEL_LUMA + ((my & 3) * 4 + (mx & 3)) as usize);
                mc::qpel(
                    rp,
                    Pos::new(x0 + (mx >> 2), y0 + (my >> 2), (mx & 3) as u8, (my & 3) as u8),
                    16,
                    no_rnd,
                    &mut pred,
                );
            } else {
                hit(cov::HPEL_LUMA + ((my & 1) * 2 + (mx & 1)) as usize);
                mc::hpel(
                    rp,
                    Pos::new(x0 + (mx >> 1), y0 + (my >> 1), (mx & 1) as u8, (my & 1) as u8),
                    16,
                    no_rnd,
                    &mut pred,
                );
            }
            if let Some(dst) = self.cur.planes.get_mut(0) {
                mc::store(dst, x0 as usize, y0 as usize, 16, &pred, avg);
            }
            // chroma: one vector derived from the luma one
            let (cx, cy, fx, fy) = if qpel {
                let (hx, hy) = (mx / 2, my / 2);
                let (hx, hy) = ((hx >> 1) | (hx & 1), (hy >> 1) | (hy & 1));
                (hx >> 1, hy >> 1, hx & 1, hy & 1)
            } else {
                (mx >> 2, my >> 2, (mx & 1) | ((mx >> 1) & 1), (my & 1) | ((my >> 1) & 1))
            };
            self.chroma(refp, (cx, cy, fx, fy), no_rnd, avg);
        } else {
            let (mut sx, mut sy) = (0i32, 0i32);
            for (i, mv) in mvs.iter().enumerate() {
                let (bx, by) = (x0 + (i as i32 & 1) * 8, y0 + (i as i32 >> 1) * 8);
                let [mx, my] = *mv;
                if qpel {
                    hit(cov::QPEL_LUMA8 + ((my & 3) * 4 + (mx & 3)) as usize);
                    mc::qpel(
                        rp,
                        Pos::new(bx + (mx >> 2), by + (my >> 2), (mx & 3) as u8, (my & 3) as u8),
                        8,
                        no_rnd,
                        &mut pred,
                    );
                    sx += mx / 2;
                    sy += my / 2;
                } else {
                    hit(cov::HPEL_LUMA8 + ((my & 1) * 2 + (mx & 1)) as usize);
                    mc::hpel(
                        rp,
                        Pos::new(bx + (mx >> 1), by + (my >> 1), (mx & 1) as u8, (my & 1) as u8),
                        8,
                        no_rnd,
                        &mut pred,
                    );
                    sx += mx;
                    sy += my;
                }
                if let Some(dst) = self.cur.planes.get_mut(0) {
                    mc::store(dst, bx as usize, by as usize, 8, &pred, avg);
                }
            }
            let (mx, my) = (round_chroma(sx), round_chroma(sy));
            hit(cov::CHROMA_4MV);
            self.chroma(refp, (mx >> 1, my >> 1, mx & 1, my & 1), no_rnd, avg);
        }
    }

    /// Chroma prediction at the offset (`cx`, `cy`) chroma pixels and half-pel flags (`fx`, `fy`).
    fn chroma(&mut self, refp: &Picture, off: (i32, i32, i32, i32), no_rnd: bool, avg: bool) {
        let (cx, cy, fx, fy) = off;
        let (x0, y0) = ((self.mb_x * 8) as i32, (self.mb_y * 8) as i32);
        let mut pred = [0u8; 64];
        for p in 1..3 {
            let Some(rp) = refp.planes.get(p) else { continue };
            hit(cov::HPEL_CHROMA + (fy * 2 + fx) as usize);
            mc::hpel(rp, Pos::new(x0 + cx, y0 + cy, fx as u8, fy as u8), 8, no_rnd, &mut pred);
            if let Some(dst) = self.cur.planes.get_mut(p) {
                mc::store(dst, x0 as usize, y0 as usize, 8, &pred, avg);
            }
        }
    }
}

fn put_block(p: &mut Plane, x: usize, y: usize, blk: &[i32; 64]) {
    for r in 0..8 {
        let start = (y + r) * p.w + x;
        let Some(row) = p.data.get_mut(start..start + 8) else { return };
        for (c, d) in row.iter_mut().enumerate() {
            *d = blk.get(r * 8 + c).copied().unwrap_or(0).clamp(0, 255) as u8;
        }
    }
}

fn add_block(p: &mut Plane, x: usize, y: usize, blk: &[i32; 64]) {
    for r in 0..8 {
        let start = (y + r) * p.w + x;
        let Some(row) = p.data.get_mut(start..start + 8) else { return };
        for (c, d) in row.iter_mut().enumerate() {
            *d = (i32::from(*d) + blk.get(r * 8 + c).copied().unwrap_or(0)).clamp(0, 255) as u8;
        }
    }
}
