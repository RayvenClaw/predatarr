//! PPMd variant H with the RAR range coder: the text model of RAR 3.x/4.x archives.
//!
//! This follows Dmitry Shkarin's PPMd var.H as RAR uses it (the same model the reference unrar and
//! 7-Zip's `Ppmd7` implement), on a byte arena addressed by offsets exactly like the original's
//! 32-bit references. The model is a function of the decoded symbols only, so any input decodes to
//! some symbol stream and a damaged archive is caught by the checksum instead of by the model;
//! every arena access is nevertheless bounds-checked and an out-of-range access (a defect, never
//! reachable from valid state) raises a fault that ends the decode with an error.
#![allow(clippy::arithmetic_side_effects, clippy::indexing_slicing)]

use super::rarlz::{BitReader, LzError};

const MAX_ORDER: u32 = 64;
const UNIT: u32 = 12;
const MAX_FREQ: u32 = 124;
const INT_BITS: u32 = 7;
const PERIOD_BITS: u32 = 7;
const BIN_SCALE: u32 = 1 << 14;
const NUM_INDEXES: usize = 38;
const TOP: u32 = 1 << 24;
const BOT: u32 = 1 << 15;
const INIT_BIN_ESC: [u16; 8] = [0x3CDD, 0x1F3F, 0x59BF, 0x48F3, 0x64A1, 0x5ABC, 0x6632, 0x6051];
const EXP_ESCAPE: [u8; 16] = [25, 14, 9, 7, 5, 5, 4, 4, 4, 3, 3, 3, 2, 2, 2, 2];

#[derive(Clone, Copy, Default)]
struct See {
    summ: u16,
    shift: u8,
    count: u8,
}

#[derive(Clone, Copy)]
enum SeeRef {
    Dummy,
    At(usize, usize),
}

pub(crate) struct Ppmd {
    mem: Vec<u8>,
    fault: bool,
    size: u32,
    align: u32,
    min_ctx: u32,
    max_ctx: u32,
    found: u32,
    order_fall: u32,
    init_esc: u32,
    prev_success: u32,
    max_order: u32,
    hi_bits_flag: u32,
    run_length: i32,
    init_rl: i32,
    glue_count: u32,
    text: u32,
    units_start: u32,
    lo_unit: u32,
    hi_unit: u32,
    indx2units: [u8; NUM_INDEXES],
    units2indx: [u8; 128],
    free_list: [u32; NUM_INDEXES],
    ns2indx: [u8; 256],
    ns2bsindx: [u8; 256],
    hb2flag: [u8; 256],
    dummy_see: See,
    see: [[See; 16]; 25],
    bin_summ: [[u16; 64]; 128],
    range: u32,
    code: u32,
    low: u32,
}

impl Ppmd {
    /// A model with `size` bytes of memory (the archive states it, up to 256 MiB).
    pub(crate) fn new(size: u32) -> Self {
        let align = 4 - (size & 3);
        let mut p = Ppmd {
            mem: vec![0u8; (align as usize) + (size as usize) + (UNIT as usize)],
            fault: false,
            size,
            align,
            min_ctx: 0,
            max_ctx: 0,
            found: 0,
            order_fall: 0,
            init_esc: 0,
            prev_success: 0,
            max_order: 0,
            hi_bits_flag: 0,
            run_length: 0,
            init_rl: 0,
            glue_count: 0,
            text: 0,
            units_start: 0,
            lo_unit: 0,
            hi_unit: 0,
            indx2units: [0; NUM_INDEXES],
            units2indx: [0; 128],
            free_list: [0; NUM_INDEXES],
            ns2indx: [0; 256],
            ns2bsindx: [0; 256],
            hb2flag: [0; 256],
            dummy_see: See::default(),
            see: [[See::default(); 16]; 25],
            bin_summ: [[0; 64]; 128],
            range: 0,
            code: 0,
            low: 0,
        };
        let mut k = 0usize;
        for i in 0..NUM_INDEXES {
            let step = if i >= 12 { 4 } else { (i >> 2) + 1 };
            for _ in 0..step {
                if let Some(u) = p.units2indx.get_mut(k) {
                    *u = i as u8;
                }
                k += 1;
            }
            p.indx2units[i] = k as u8;
        }
        p.ns2bsindx[0] = 0;
        p.ns2bsindx[1] = 2;
        for i in 2..11 {
            p.ns2bsindx[i] = 4;
        }
        for i in 11..256 {
            p.ns2bsindx[i] = 6;
        }
        for i in 0..3 {
            p.ns2indx[i] = i as u8;
        }
        let (mut m, mut kk) = (3u32, 1u32);
        for i in 3..256 {
            p.ns2indx[i] = m as u8;
            kk -= 1;
            if kk == 0 {
                m += 1;
                kk = m - 2;
            }
        }
        for i in 0x40..0x100 {
            p.hb2flag[i] = 8;
        }
        p
    }

    pub(crate) fn mem_size(&self) -> u32 {
        self.size
    }

    // ---- arena -----------------------------------------------------------------------------

    fn r8(&mut self, o: u32) -> u32 {
        match self.mem.get(o as usize) {
            Some(&b) => u32::from(b),
            None => {
                self.fault = true;
                0
            }
        }
    }

    fn r16(&mut self, o: u32) -> u32 {
        self.r8(o) | (self.r8(o.wrapping_add(1)) << 8)
    }

    fn r32(&mut self, o: u32) -> u32 {
        self.r16(o) | (self.r16(o.wrapping_add(2)) << 16)
    }

    fn w8(&mut self, o: u32, v: u32) {
        match self.mem.get_mut(o as usize) {
            Some(b) => *b = v as u8,
            None => self.fault = true,
        }
    }

    fn w16(&mut self, o: u32, v: u32) {
        self.w8(o, v);
        self.w8(o.wrapping_add(1), v >> 8);
    }

    fn w32(&mut self, o: u32, v: u32) {
        self.w16(o, v);
        self.w16(o.wrapping_add(2), v >> 16);
    }

    fn copy_units(&mut self, dst: u32, src: u32, units: u32) {
        let n = (units as usize).saturating_mul(UNIT as usize);
        let (s, d) = (src as usize, dst as usize);
        if s.checked_add(n).is_none_or(|e| e > self.mem.len()) || d.checked_add(n).is_none_or(|e| e > self.mem.len()) {
            self.fault = true;
            return;
        }
        self.mem.copy_within(s..s + n, d);
    }

    // context fields
    fn num_stats(&mut self, c: u32) -> u32 {
        self.r16(c)
    }
    fn summ_freq(&mut self, c: u32) -> u32 {
        self.r16(c.wrapping_add(2))
    }
    fn stats(&mut self, c: u32) -> u32 {
        self.r32(c.wrapping_add(4))
    }
    fn suffix(&mut self, c: u32) -> u32 {
        self.r32(c.wrapping_add(8))
    }
    fn one_state(c: u32) -> u32 {
        c.wrapping_add(2)
    }
    // state fields
    fn sym(&mut self, s: u32) -> u32 {
        self.r8(s)
    }
    fn freq(&mut self, s: u32) -> u32 {
        self.r8(s.wrapping_add(1))
    }
    fn succ(&mut self, s: u32) -> u32 {
        self.r32(s.wrapping_add(2))
    }
    fn set_succ(&mut self, s: u32, v: u32) {
        self.w32(s.wrapping_add(2), v);
    }
    fn read_state(&mut self, s: u32) -> [u8; 6] {
        let mut a = [0u8; 6];
        for (i, b) in a.iter_mut().enumerate() {
            *b = self.r8(s.wrapping_add(i as u32)) as u8;
        }
        a
    }
    fn write_state(&mut self, s: u32, a: [u8; 6]) {
        for (i, b) in a.iter().enumerate() {
            self.w8(s.wrapping_add(i as u32), u32::from(*b));
        }
    }
    fn swap_states(&mut self, a: u32, b: u32) {
        let (x, y) = (self.read_state(a), self.read_state(b));
        self.write_state(a, y);
        self.write_state(b, x);
    }

    // ---- allocator -------------------------------------------------------------------------

    fn i2u(&self, i: usize) -> u32 {
        self.indx2units.get(i).map_or(1, |&u| u32::from(u))
    }

    fn u2i(&self, nu: u32) -> usize {
        self.units2indx.get((nu as usize).wrapping_sub(1)).map_or(0, |&i| usize::from(i))
    }

    fn insert_node(&mut self, node: u32, indx: usize) {
        let head = self.free_list.get(indx).copied().unwrap_or(0);
        self.w32(node, head);
        if let Some(f) = self.free_list.get_mut(indx) {
            *f = node;
        } else {
            self.fault = true;
        }
    }

    fn remove_node(&mut self, indx: usize) -> u32 {
        let node = self.free_list.get(indx).copied().unwrap_or(0);
        let next = self.r32(node);
        if let Some(f) = self.free_list.get_mut(indx) {
            *f = next;
        }
        node
    }

    fn split_block(&mut self, ptr: u32, old: usize, new: usize) {
        let nu = self.i2u(old) - self.i2u(new);
        let ptr = ptr.wrapping_add(self.i2u(new) * UNIT);
        let mut i = self.u2i(nu);
        if self.i2u(i) != nu {
            i -= 1;
            let k = self.i2u(i);
            self.insert_node(ptr.wrapping_add(k * UNIT), (nu - k - 1) as usize);
        }
        self.insert_node(ptr, i);
    }

    fn glue_free_blocks(&mut self) {
        let head = self.align + self.size;
        let mut n = head;
        self.glue_count = 255;
        for i in 0..NUM_INDEXES {
            let nu = self.i2u(i);
            let mut next = self.free_list[i];
            self.free_list[i] = 0;
            let mut guard = 0u32;
            while next != 0 {
                guard += 1;
                if guard > 1 << 24 || self.fault {
                    self.fault = true;
                    return;
                }
                let node = next;
                self.w32(node + 4, n);
                self.w32(n + 8, next);
                n = next;
                next = self.r32(node);
                self.w16(node, 0);
                self.w16(node + 2, nu);
            }
        }
        self.w16(head, 1);
        self.w32(head + 4, n);
        self.w32(n + 8, head);
        if self.lo_unit != self.hi_unit {
            self.w16(self.lo_unit, 1);
        }
        let mut guard = 0u32;
        while n != head {
            guard += 1;
            if guard > 1 << 24 || self.fault {
                self.fault = true;
                return;
            }
            let node = n;
            let mut nu = self.r16(node + 2);
            loop {
                let node2 = node + nu * UNIT;
                let nu2 = self.r16(node2 + 2);
                nu += nu2;
                if self.r16(node2) != 0 || nu >= 0x10000 || self.fault {
                    break;
                }
                let (p2, n2) = (self.r32(node2 + 8), self.r32(node2 + 4));
                self.w32(p2 + 4, n2);
                self.w32(n2 + 8, p2);
                self.w16(node + 2, nu);
            }
            n = self.r32(node + 4);
        }
        n = self.r32(head + 4);
        while n != head {
            guard += 1;
            if guard > 1 << 25 || self.fault {
                self.fault = true;
                return;
            }
            let mut node = n;
            let next = self.r32(node + 4);
            let mut nu = self.r16(node + 2);
            while nu > 128 {
                self.insert_node(node, NUM_INDEXES - 1);
                nu -= 128;
                node += 128 * UNIT;
            }
            let mut i = self.u2i(nu);
            if self.i2u(i) != nu {
                i -= 1;
                let k = self.i2u(i);
                self.insert_node(node + k * UNIT, (nu - k - 1) as usize);
            }
            self.insert_node(node, i);
            n = next;
        }
    }

    /// None when the model is out of memory.
    fn alloc_units_rare(&mut self, indx: usize) -> Option<u32> {
        if self.glue_count == 0 {
            self.glue_free_blocks();
            if self.free_list.get(indx).copied().unwrap_or(0) != 0 {
                return Some(self.remove_node(indx));
            }
        }
        let mut i = indx;
        loop {
            i += 1;
            if i == NUM_INDEXES {
                let num_bytes = self.i2u(indx) * UNIT;
                self.glue_count = self.glue_count.wrapping_sub(1);
                return if self.units_start - self.text > num_bytes {
                    self.units_start -= num_bytes;
                    Some(self.units_start)
                } else {
                    None
                };
            }
            if self.free_list.get(i).copied().unwrap_or(0) != 0 {
                break;
            }
        }
        let r = self.remove_node(i);
        self.split_block(r, i, indx);
        Some(r)
    }

    fn alloc_units(&mut self, indx: usize) -> Option<u32> {
        if self.free_list.get(indx).copied().unwrap_or(0) != 0 {
            return Some(self.remove_node(indx));
        }
        let num_bytes = self.i2u(indx) * UNIT;
        if num_bytes <= self.hi_unit - self.lo_unit {
            let r = self.lo_unit;
            self.lo_unit += num_bytes;
            return Some(r);
        }
        self.alloc_units_rare(indx)
    }

    fn alloc_context(&mut self) -> Option<u32> {
        if self.hi_unit != self.lo_unit {
            self.hi_unit -= UNIT;
            Some(self.hi_unit)
        } else if self.free_list[0] != 0 {
            Some(self.remove_node(0))
        } else {
            self.alloc_units_rare(0)
        }
    }

    fn shrink_units(&mut self, old: u32, old_nu: u32, new_nu: u32) -> u32 {
        let (i0, i1) = (self.u2i(old_nu), self.u2i(new_nu));
        if i0 == i1 {
            return old;
        }
        if self.free_list[i1] != 0 {
            let ptr = self.remove_node(i1);
            self.copy_units(ptr, old, new_nu);
            self.insert_node(old, i0);
            return ptr;
        }
        self.split_block(old, i0, i1);
        old
    }

    // ---- model -----------------------------------------------------------------------------

    fn restart_model(&mut self) {
        self.free_list = [0; NUM_INDEXES];
        self.text = self.align;
        self.hi_unit = self.text + self.size;
        self.lo_unit = self.hi_unit - self.size / 8 / UNIT * 7 * UNIT;
        self.units_start = self.lo_unit;
        self.glue_count = 0;
        self.order_fall = self.max_order;
        self.init_rl = -(self.max_order.min(12) as i32) - 1;
        self.run_length = self.init_rl;
        self.prev_success = 0;
        self.hi_unit -= UNIT;
        let c = self.hi_unit;
        self.min_ctx = c;
        self.max_ctx = c;
        self.w32(c + 8, 0);
        self.w16(c, 256);
        self.w16(c + 2, 257);
        self.found = self.lo_unit;
        let stats = self.lo_unit;
        self.lo_unit += (256 / 2) * UNIT;
        self.w32(c + 4, stats);
        for i in 0..256u32 {
            let s = stats + i * 6;
            self.w8(s, i);
            self.w8(s + 1, 1);
            self.set_succ(s, 0);
        }
        for i in 0..128usize {
            for (k, esc) in INIT_BIN_ESC.iter().enumerate() {
                let val = (BIN_SCALE - u32::from(*esc) / (i as u32 + 2)) as u16;
                for m in (0..64).step_by(8) {
                    self.bin_summ[i][k + m] = val;
                }
            }
        }
        for i in 0..25usize {
            for k in 0..16usize {
                self.see[i][k] = See {
                    summ: ((5 * i as u32 + 10) << (PERIOD_BITS - 4)) as u16,
                    shift: (PERIOD_BITS - 4) as u8,
                    count: 4,
                };
            }
        }
    }

    /// `Ppmd7_Init`: a fresh model of order `max_order`.
    pub(crate) fn init(&mut self, max_order: u32) {
        self.max_order = max_order;
        self.fault = false;
        self.restart_model();
        self.dummy_see = See { summ: 0, shift: PERIOD_BITS as u8, count: 64 };
    }

    fn create_successors(&mut self, skip: bool) -> Option<u32> {
        let mut c = self.min_ctx;
        let found = self.found;
        let up_branch = self.succ(found);
        let found_sym = self.sym(found);
        let mut ps = [0u32; MAX_ORDER as usize];
        let mut num_ps = 0usize;
        if !skip {
            ps[num_ps] = found;
            num_ps += 1;
        }
        while self.suffix(c) != 0 {
            c = self.suffix(c);
            let s = if self.num_stats(c) != 1 {
                let mut s = self.stats(c);
                let mut n = 0;
                while self.sym(s) != found_sym {
                    s += 6;
                    n += 1;
                    if n > 256 || self.fault {
                        self.fault = true;
                        return None;
                    }
                }
                s
            } else {
                Self::one_state(c)
            };
            let successor = self.succ(s);
            if successor != up_branch {
                c = successor;
                if num_ps == 0 {
                    return Some(c);
                }
                break;
            }
            if num_ps >= ps.len() {
                self.fault = true;
                return None;
            }
            ps[num_ps] = s;
            num_ps += 1;
        }
        let up_sym = self.r8(up_branch);
        let up_succ = up_branch.wrapping_add(1);
        let up_freq = if self.num_stats(c) == 1 {
            self.freq(Self::one_state(c))
        } else {
            let mut s = self.stats(c);
            let mut n = 0;
            while self.sym(s) != up_sym {
                s += 6;
                n += 1;
                if n > 256 || self.fault {
                    self.fault = true;
                    return None;
                }
            }
            let cf = self.freq(s).wrapping_sub(1);
            let s0 = self.summ_freq(c).wrapping_sub(self.num_stats(c)).wrapping_sub(cf);
            1 + if 2 * cf <= s0 { u32::from(5 * cf > s0) } else { (2 * cf + 3 * s0 - 1) / (2 * s0).max(1) }
        };
        while num_ps != 0 {
            let c1 = self.alloc_context()?;
            self.w16(c1, 1);
            let os = Self::one_state(c1);
            self.w8(os, up_sym);
            self.w8(os + 1, up_freq);
            self.set_succ(os, up_succ);
            self.w32(c1 + 8, c);
            num_ps -= 1;
            self.set_succ(ps[num_ps], c1);
            c = c1;
            if self.fault {
                return None;
            }
        }
        Some(c)
    }

    fn update_model(&mut self) {
        let found = self.found;
        let f_sym = self.sym(found);
        let f_freq = self.freq(found);
        let mut f_successor = self.succ(found);
        if f_freq < MAX_FREQ / 4 && self.suffix(self.min_ctx) != 0 {
            let c = self.suffix(self.min_ctx);
            if self.num_stats(c) == 1 {
                let s = Self::one_state(c);
                let f = self.freq(s);
                if f < 32 {
                    self.w8(s + 1, f + 1);
                }
            } else {
                let mut s = self.stats(c);
                if self.sym(s) != f_sym {
                    let mut n = 0;
                    loop {
                        s += 6;
                        n += 1;
                        if self.sym(s) == f_sym {
                            break;
                        }
                        if n > 256 || self.fault {
                            self.fault = true;
                            return;
                        }
                    }
                    if self.freq(s) >= self.freq(s - 6) {
                        self.swap_states(s, s - 6);
                        s -= 6;
                    }
                }
                let f = self.freq(s);
                if f < MAX_FREQ - 9 {
                    self.w8(s + 1, f + 2);
                    let sf = self.summ_freq(c);
                    self.w16(c + 2, sf + 2);
                }
            }
        }
        if self.order_fall == 0 {
            match self.create_successors(true) {
                Some(c) => {
                    self.min_ctx = c;
                    self.max_ctx = c;
                    let found = self.found;
                    self.set_succ(found, c);
                }
                None => self.restart_model(),
            }
            return;
        }
        let text = self.text;
        self.w8(text, f_sym);
        self.text += 1;
        let mut successor = self.text;
        if self.text >= self.units_start {
            self.restart_model();
            return;
        }
        if f_successor != 0 {
            if f_successor <= successor {
                match self.create_successors(false) {
                    Some(cs) => f_successor = cs,
                    None => {
                        self.restart_model();
                        return;
                    }
                }
            }
            self.order_fall -= 1;
            if self.order_fall == 0 {
                successor = f_successor;
                if self.max_ctx != self.min_ctx {
                    self.text -= 1;
                }
            }
        } else {
            let found = self.found;
            self.set_succ(found, successor);
            f_successor = self.min_ctx;
        }
        let ns = self.num_stats(self.min_ctx);
        let found_freq = self.freq(self.found);
        let s0 = self.summ_freq(self.min_ctx).wrapping_sub(ns).wrapping_sub(found_freq - 1);
        let mut c = self.max_ctx;
        while c != self.min_ctx {
            let ns1 = self.num_stats(c);
            if ns1 != 1 {
                if ns1 & 1 == 0 {
                    let old_nu = ns1 >> 1;
                    let i = self.u2i(old_nu);
                    if i != self.u2i(old_nu + 1) {
                        let Some(ptr) = self.alloc_units(i + 1) else {
                            self.restart_model();
                            return;
                        };
                        let old_ptr = self.stats(c);
                        self.copy_units(ptr, old_ptr, old_nu);
                        self.insert_node(old_ptr, i);
                        self.w32(c + 4, ptr);
                    }
                }
                let sf = self.summ_freq(c);
                let add = u32::from(2 * ns1 < ns) + 2 * (u32::from(4 * ns1 <= ns) & u32::from(sf <= 8 * ns1));
                self.w16(c + 2, sf + add);
            } else {
                let Some(s) = self.alloc_units(0) else {
                    self.restart_model();
                    return;
                };
                let st = self.read_state(Self::one_state(c));
                self.write_state(s, st);
                self.w32(c + 4, s);
                let f = self.freq(s);
                let nf = if f < MAX_FREQ / 4 - 1 { f << 1 } else { MAX_FREQ - 4 };
                self.w8(s + 1, nf);
                self.w16(c + 2, nf + self.init_esc + u32::from(ns > 3));
            }
            let sf_c = self.summ_freq(c);
            let mut cf = 2 * found_freq * (sf_c + 6);
            let sf = s0.wrapping_add(sf_c);
            if cf < 6 * sf {
                cf = 1 + u32::from(cf > sf) + u32::from(cf >= 4 * sf);
                self.w16(c + 2, sf_c + 3);
            } else {
                cf = 4 + u32::from(cf >= 9 * sf) + u32::from(cf >= 12 * sf) + u32::from(cf >= 15 * sf);
                self.w16(c + 2, sf_c + cf);
            }
            let stats = self.stats(c);
            let s = stats + ns1 * 6;
            self.set_succ(s, successor);
            self.w8(s, f_sym);
            self.w8(s + 1, cf);
            self.w16(c, ns1 + 1);
            c = self.suffix(c);
            if self.fault {
                return;
            }
        }
        self.max_ctx = f_successor;
        self.min_ctx = f_successor;
    }

    fn rescale(&mut self) {
        let mc = self.min_ctx;
        let stats = self.stats(mc);
        let mut s = self.found;
        if s != stats {
            let tmp = self.read_state(s);
            while s != stats {
                let prev = self.read_state(s - 6);
                self.write_state(s, prev);
                s -= 6;
            }
            self.write_state(s, tmp);
        }
        let mut esc_freq = self.summ_freq(mc).wrapping_sub(self.freq(s));
        let adder = u32::from(self.order_fall != 0);
        let f = (self.freq(s) + 4 + adder) >> 1;
        self.w8(s + 1, f);
        let mut sum_freq = f;
        let mut i = self.num_stats(mc).wrapping_sub(1);
        loop {
            s += 6;
            esc_freq = esc_freq.wrapping_sub(self.freq(s));
            let f = (self.freq(s) + adder) >> 1;
            self.w8(s + 1, f);
            sum_freq += f;
            if f > self.freq(s - 6) {
                let tmp = self.read_state(s);
                let mut s1 = s;
                loop {
                    let prev = self.read_state(s1 - 6);
                    self.write_state(s1, prev);
                    s1 -= 6;
                    if s1 == stats || f <= self.freq(s1 - 6) {
                        break;
                    }
                }
                self.write_state(s1, tmp);
            }
            i = i.wrapping_sub(1);
            if i == 0 || self.fault {
                break;
            }
        }
        if self.freq(s) == 0 {
            let num_stats = self.num_stats(mc);
            let mut i = 0u32;
            loop {
                i += 1;
                s -= 6;
                if self.freq(s) != 0 || self.fault {
                    break;
                }
            }
            esc_freq += i;
            let new_ns = num_stats - i;
            self.w16(mc, new_ns);
            if new_ns == 1 {
                let mut tmp = self.read_state(stats);
                loop {
                    tmp[1] -= tmp[1] >> 1;
                    esc_freq >>= 1;
                    if esc_freq <= 1 {
                        break;
                    }
                }
                let idx = self.u2i((num_stats + 1) >> 1);
                self.insert_node(stats, idx);
                self.found = Self::one_state(mc);
                let f = self.found;
                self.write_state(f, tmp);
                return;
            }
            let (n0, n1) = ((num_stats + 1) >> 1, (new_ns + 1) >> 1);
            if n0 != n1 {
                let ns = self.shrink_units(stats, n0, n1);
                self.w32(mc + 4, ns);
            }
        }
        self.w16(mc + 2, sum_freq + esc_freq - (esc_freq >> 1));
        self.found = self.stats(mc);
    }

    fn make_esc_freq(&mut self, num_masked: u32) -> (SeeRef, u32) {
        let mc = self.min_ctx;
        let ns = self.num_stats(mc);
        let non_masked = ns - num_masked;
        if ns != 256 {
            let suffix = self.suffix(mc);
            let sns = self.num_stats(suffix);
            let a = self.ns2indx.get((non_masked as usize).wrapping_sub(1)).copied().map_or(0, usize::from);
            let b = usize::from(non_masked < sns.wrapping_sub(ns))
                + 2 * usize::from(self.summ_freq(mc) < 11 * ns)
                + 4 * usize::from(num_masked > non_masked)
                + self.hi_bits_flag as usize;
            let (a, b) = (a.min(24), b.min(15));
            let see = &mut self.see[a][b];
            let r = u32::from(see.summ >> see.shift);
            see.summ = see.summ.wrapping_sub(r as u16);
            (SeeRef::At(a, b), r + u32::from(r == 0))
        } else {
            (SeeRef::Dummy, 1)
        }
    }

    fn see_mut(&mut self, r: SeeRef) -> &mut See {
        match r {
            SeeRef::Dummy => &mut self.dummy_see,
            SeeRef::At(a, b) => &mut self.see[a][b],
        }
    }

    fn next_context(&mut self) {
        let c = self.succ(self.found);
        if self.order_fall == 0 && c > self.text {
            self.min_ctx = c;
            self.max_ctx = c;
        } else {
            self.update_model();
        }
    }

    fn update1(&mut self) {
        let mut s = self.found;
        let f = self.freq(s) + 4;
        self.w8(s + 1, f);
        let sf = self.summ_freq(self.min_ctx);
        self.w16(self.min_ctx + 2, sf + 4);
        if f > self.freq(s - 6) {
            self.swap_states(s, s - 6);
            s -= 6;
            self.found = s;
            if f > MAX_FREQ {
                self.rescale();
            }
        }
        self.next_context();
    }

    fn update1_0(&mut self) {
        let f = self.freq(self.found);
        let sf = self.summ_freq(self.min_ctx);
        self.prev_success = u32::from(2 * f > sf);
        self.run_length += self.prev_success as i32;
        self.w16(self.min_ctx + 2, sf + 4);
        let nf = f + 4;
        self.w8(self.found + 1, nf);
        if nf > MAX_FREQ {
            self.rescale();
        }
        self.next_context();
    }

    fn update_bin(&mut self) {
        let f = self.freq(self.found);
        self.w8(self.found + 1, f + u32::from(f < 128));
        self.prev_success = 1;
        self.run_length += 1;
        self.next_context();
    }

    fn update2(&mut self) {
        let sf = self.summ_freq(self.min_ctx);
        self.w16(self.min_ctx + 2, sf + 4);
        let nf = self.freq(self.found) + 4;
        self.w8(self.found + 1, nf);
        if nf > MAX_FREQ {
            self.rescale();
        }
        self.run_length = self.init_rl;
        self.update_model();
    }

    // ---- range decoder (RAR flavour) ---------------------------------------------------------

    /// Starts the range decoder: four bytes of the stream.
    pub(crate) fn init_decoder(&mut self, br: &mut BitReader) {
        self.code = 0;
        self.low = 0;
        self.range = 0xFFFF_FFFF;
        for _ in 0..4 {
            self.code = (self.code << 8) | br.byte();
        }
    }

    fn normalize(&mut self, br: &mut BitReader) {
        loop {
            if (self.low ^ self.low.wrapping_add(self.range)) >= TOP {
                if self.range >= BOT {
                    break;
                }
                self.range = self.low.wrapping_neg() & (BOT - 1);
            }
            self.code = (self.code << 8) | br.byte();
            self.range <<= 8;
            self.low <<= 8;
        }
    }

    fn threshold(&mut self, total: u32) -> u32 {
        self.range /= total.max(1);
        self.code.wrapping_sub(self.low) / self.range.max(1)
    }

    fn decode(&mut self, br: &mut BitReader, start: u32, size: u32) {
        self.low = self.low.wrapping_add(start.wrapping_mul(self.range));
        self.range = self.range.wrapping_mul(size);
        self.normalize(br);
    }

    fn decode_bit(&mut self, br: &mut BitReader, size0: u32, total: u32) -> u32 {
        // As unrar does it: the escape keeps (range / total) * (total - size0), not the remainder.
        let unit = self.range / total;
        let bound = unit.wrapping_mul(size0);
        let bit;
        if self.code.wrapping_sub(self.low) < bound {
            bit = 0;
            self.range = bound;
        } else {
            bit = 1;
            self.low = self.low.wrapping_add(bound);
            self.range = unit.wrapping_mul(total - size0);
        }
        self.normalize(br);
        bit
    }

    /// One symbol: 0..=255, -1 for the end marker. Behind the end marker or an error the model stands
    /// in the middle of a symbol, where its counts do not add up: nothing more until [`Ppmd::init`].
    pub(crate) fn decode_symbol(&mut self, br: &mut BitReader) -> Result<i32, LzError> {
        if self.fault {
            return Err(LzError::Corrupt("PPMd model state"));
        }
        let r = self.decode_symbol_inner(br);
        if self.fault {
            return Err(LzError::Corrupt("PPMd model state"));
        }
        self.fault = !matches!(r, Ok(0..));
        r
    }

    fn decode_symbol_inner(&mut self, br: &mut BitReader) -> Result<i32, LzError> {
        let mut mask = [true; 256]; // true = not masked
        let mc = self.min_ctx;
        if mc <= self.text || mc as usize >= self.mem.len() {
            return Ok(-1);
        }
        let ns = self.num_stats(mc);
        if ns != 1 {
            let mut s = self.stats(mc);
            let sf = self.summ_freq(mc);
            let count = self.threshold(sf);
            let mut hi = self.freq(s);
            if count < hi {
                self.decode(br, 0, hi);
                self.found = s;
                let sym = self.sym(s);
                self.update1_0();
                return Ok(sym as i32);
            }
            self.prev_success = 0;
            let mut i = ns - 1;
            loop {
                s += 6;
                let f = self.freq(s);
                hi += f;
                if hi > count {
                    self.decode(br, hi - f, f);
                    self.found = s;
                    let sym = self.sym(s);
                    self.update1();
                    return Ok(sym as i32);
                }
                i -= 1;
                if i == 0 {
                    break;
                }
            }
            if count >= sf {
                return Err(LzError::Corrupt("PPMd data"));
            }
            let fs = self.sym(self.found);
            self.hi_bits_flag = u32::from(self.hb2flag[(fs & 0xFF) as usize]);
            self.decode(br, hi, sf - hi);
            let mut st = s;
            let sym = self.sym(st);
            mask[(sym & 0xFF) as usize] = false;
            let mut i = ns - 1;
            loop {
                st -= 6;
                let sym = self.sym(st);
                mask[(sym & 0xFF) as usize] = false;
                i -= 1;
                if i == 0 {
                    break;
                }
            }
        } else {
            let os = Self::one_state(mc);
            let suffix = self.suffix(mc);
            let sns = self.num_stats(suffix);
            let fsym = self.sym(self.found);
            self.hi_bits_flag = u32::from(self.hb2flag[(fsym & 0xFF) as usize]);
            let osym = self.sym(os);
            let ofreq = self.freq(os);
            let i1 = (ofreq as usize).wrapping_sub(1).min(127);
            let i2 = (self.prev_success
                + u32::from(self.ns2bsindx[(sns.wrapping_sub(1) & 0xFF) as usize])
                + self.hi_bits_flag
                + 2 * u32::from(self.hb2flag[(osym & 0xFF) as usize])
                + (((self.run_length >> 26) & 0x20) as u32)) as usize;
            let i2 = i2.min(63);
            let prob = u32::from(self.bin_summ[i1][i2]);
            if self.decode_bit(br, prob, BIN_SCALE) == 0 {
                self.bin_summ[i1][i2] =
                    (prob + (1 << INT_BITS) - ((prob + (1 << (PERIOD_BITS - 2))) >> PERIOD_BITS)) as u16;
                self.found = os;
                self.update_bin();
                return Ok(osym as i32);
            }
            let np = prob - ((prob + (1 << (PERIOD_BITS - 2))) >> PERIOD_BITS);
            self.bin_summ[i1][i2] = np as u16;
            self.init_esc = u32::from(EXP_ESCAPE[(np >> 10) as usize & 15]);
            mask[(osym & 0xFF) as usize] = false;
            self.prev_success = 0;
        }
        let mut ps = [0u32; 256];
        loop {
            let mut num_masked = self.num_stats(self.min_ctx);
            loop {
                self.order_fall += 1;
                let suffix = self.suffix(self.min_ctx);
                if suffix == 0 {
                    return Ok(-1);
                }
                self.min_ctx = suffix;
                if self.num_stats(suffix) != num_masked {
                    break;
                }
                if self.fault {
                    return Err(LzError::Corrupt("PPMd model state"));
                }
            }
            let mc = self.min_ctx;
            let mut hi = 0u32;
            let mut s = self.stats(mc);
            let num = self.num_stats(mc).wrapping_sub(num_masked);
            let mut i = 0u32;
            let mut guard = 0;
            while i != num {
                let sym = self.sym(s) as usize & 0xFF;
                if mask[sym] {
                    hi += self.freq(s);
                    ps[(i as usize).min(255)] = s;
                    i += 1;
                }
                s += 6;
                guard += 1;
                if guard > 256 || self.fault {
                    return Err(LzError::Corrupt("PPMd model state"));
                }
            }
            let (see, esc) = self.make_esc_freq(num_masked);
            let freq_sum = esc + hi;
            let count = self.threshold(freq_sum);
            if count < hi {
                let mut k = 0usize;
                let mut acc = 0u32;
                loop {
                    let st = ps[k.min(255)];
                    acc += self.freq(st);
                    if acc > count {
                        break;
                    }
                    k += 1;
                    if k >= 256 {
                        return Err(LzError::Corrupt("PPMd data"));
                    }
                }
                let st = ps[k];
                let f = self.freq(st);
                self.decode(br, acc - f, f);
                let sh = self.see_mut(see);
                if u32::from(sh.shift) < PERIOD_BITS {
                    sh.count = sh.count.wrapping_sub(1);
                    if sh.count == 0 {
                        sh.summ = sh.summ.wrapping_shl(1);
                        sh.count = (3u32 << sh.shift) as u8;
                        sh.shift += 1;
                    }
                }
                self.found = st;
                let sym = self.sym(st);
                self.update2();
                return Ok(sym as i32);
            }
            if count >= freq_sum {
                return Err(LzError::Corrupt("PPMd data"));
            }
            self.decode(br, hi, freq_sum - hi);
            let sh = self.see_mut(see);
            sh.summ = sh.summ.wrapping_add(freq_sum as u16);
            for j in 0..num as usize {
                let st = ps[j.min(255)];
                let sym = self.sym(st) as usize & 0xFF;
                mask[sym] = false;
            }
            num_masked = self.num_stats(self.min_ctx);
            let _ = num_masked;
        }
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::arithmetic_side_effects)]
mod tests {
    use std::io::Cursor;

    use super::*;

    /// Random bits decode to some symbols and then to the end of the data. Read on from there (as a
    /// second read of a damaged file did), the model ran into contexts without a symbol: an overflow,
    /// or four billion rounds of a loop.
    #[test]
    fn a_model_that_failed_gives_nothing_more() {
        for order in [2, 6, 64] {
            let mut x = u64::from(order);
            let bits = std::iter::repeat_with(|| {
                x = x.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
                (x >> 56) as u8
            });
            let mut br = BitReader::new(Box::new(Cursor::new(bits.take(1 << 18).collect::<Vec<u8>>())));
            let mut p = Ppmd::new(1 << 20);
            p.init_decoder(&mut br);
            p.init(order);
            let decoded = (0..1 << 18).take_while(|_| matches!(p.decode_symbol(&mut br), Ok(0..))).count();
            assert!((1..1 << 18).contains(&decoded), "order {order}: {decoded} symbols");
            for _ in 0..10_000 {
                assert_eq!(p.decode_symbol(&mut br), Err(LzError::Corrupt("PPMd model state")), "order {order}");
            }
            p.init(order);
            p.init_decoder(&mut br);
            assert!(matches!(p.decode_symbol(&mut br), Ok(0..)), "order {order}: a new block starts it again");
        }
    }
}
