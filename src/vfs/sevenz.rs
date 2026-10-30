//! The 7z container (docs/specs/streaming.md §15.5), written from the format description: signature
//! header, plain or encoded header, streams info, files info. Files stored with Copy are read
//! straight from the volumes; files that need LZMA/LZMA2 (+ Delta/BCJ) are decoded by a
//! [`SeqFile`]. Headers are parsed from data an uploader controls, so every count is bounded by the
//! bytes left and nothing here can panic.

use std::sync::Arc;

use tokio::runtime::Handle;

use super::filters::{BcjX86, Delta, Filter};
use super::lzma::{ByteSource, Lzma, Lzma2, LzmaError, Status};
use super::read::{Composite, Extent, ReadAt, ReadError};
use super::seqread::{Producer, SeqFile};
use crate::usenet::crc32::crc32;

const SIGNATURE: [u8; 6] = [0x37, 0x7A, 0xBC, 0xAF, 0x27, 0x1C];
const SIG_HEADER: u64 = 32;
/// Largest header (packed or unpacked) accepted.
const MAX_HEADER: u64 = 64 << 20;
/// Files and folders one archive may hold; a header claiming more is refused before anything is allocated for it.
const MAX_ITEMS: usize = 100_000;
/// Encoded headers nested at most this deep.
const MAX_NESTING: usize = 4;
const MAX_CODERS: usize = 32;
/// Dictionary memory one stream may use.
const MAX_DICT_USE: usize = 256 << 20;

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum SevenZipError {
    /// A feature this streamer does not handle.
    #[error("not supported: {0}")]
    Unsupported(&'static str),
    #[error("corrupt 7z archive: {0}")]
    Corrupt(&'static str),
    /// The archive is cut short (a volume is missing).
    #[error("the 7z archive is incomplete")]
    Incomplete,
    #[error("{0}")]
    Read(#[from] ReadError),
}

type Result<T> = std::result::Result<T, SevenZipError>;

// ---- reading header bytes ------------------------------------------------------------------------

struct Cur<'a> {
    buf: &'a [u8],
    pos: usize,
}

impl<'a> Cur<'a> {
    fn new(buf: &'a [u8]) -> Self {
        Cur { buf, pos: 0 }
    }

    fn left(&self) -> usize {
        self.buf.len().saturating_sub(self.pos)
    }

    fn take(&mut self, n: usize) -> Result<&'a [u8]> {
        let end = self.pos.checked_add(n).ok_or(SevenZipError::Corrupt("length"))?;
        let s = self.buf.get(self.pos..end).ok_or(SevenZipError::Corrupt("header ends early"))?;
        self.pos = end;
        Ok(s)
    }

    fn byte(&mut self) -> Result<u8> {
        Ok(self.take(1)?.first().copied().unwrap_or(0))
    }

    fn u32(&mut self) -> Result<u32> {
        let b: [u8; 4] = self.take(4)?.try_into().map_err(|_| SevenZipError::Corrupt("u32"))?;
        Ok(u32::from_le_bytes(b))
    }

    /// The 7z variable-length NUMBER.
    fn number(&mut self) -> Result<u64> {
        let first = self.byte()?;
        let mut mask = 0x80u8;
        let mut value = 0u64;
        for i in 0..8u32 {
            if first & mask == 0 {
                let high = u64::from(first & mask.wrapping_sub(1));
                return Ok(value | high.checked_shl(i.saturating_mul(8)).unwrap_or(0));
            }
            value |= u64::from(self.byte()?).checked_shl(i.saturating_mul(8)).unwrap_or(0);
            mask >>= 1;
        }
        Ok(value)
    }

    /// A count of items that each take at least a byte: more than the bytes left is corrupt.
    fn count(&mut self) -> Result<usize> {
        let n = usize::try_from(self.number()?).map_err(|_| SevenZipError::Corrupt("count"))?;
        if n > self.left() {
            return Err(SevenZipError::Corrupt("count exceeds the header"));
        }
        Ok(n)
    }

    fn bits(&mut self, n: usize) -> Result<Vec<bool>> {
        let bytes = self.take(n.div_ceil(8))?;
        Ok((0..n).map(|i| bytes.get(i / 8).is_some_and(|b| b & (0x80 >> (i % 8)) != 0)).collect())
    }

    /// A vector that starts with an "all defined" byte.
    fn defined(&mut self, n: usize) -> Result<Vec<bool>> {
        if self.byte()? != 0 { Ok(vec![true; n]) } else { self.bits(n) }
    }

    fn digests(&mut self, n: usize) -> Result<Vec<Option<u32>>> {
        let def = self.defined(n)?;
        def.into_iter().map(|d| if d { self.u32().map(Some) } else { Ok(None) }).collect()
    }
}

// ---- header structures ---------------------------------------------------------------------------

/// Per folder, the (size, crc) of each substream.
type Subs = Vec<Vec<(u64, Option<u32>)>>;

const END: u8 = 0x00;
const HEADER: u8 = 0x01;
const ARCHIVE_PROPS: u8 = 0x02;
const ADDITIONAL: u8 = 0x03;
const MAIN_STREAMS: u8 = 0x04;
const FILES_INFO: u8 = 0x05;
const PACK_INFO: u8 = 0x06;
const UNPACK_INFO: u8 = 0x07;
const SUBSTREAMS: u8 = 0x08;
const SIZE: u8 = 0x09;
const CRC: u8 = 0x0A;
const FOLDER: u8 = 0x0B;
const CODERS_UNPACK_SIZE: u8 = 0x0C;
const NUM_UNPACK_STREAM: u8 = 0x0D;
const EMPTY_STREAM: u8 = 0x0E;
const EMPTY_FILE: u8 = 0x0F;
const NAMES: u8 = 0x11;
const ENCODED_HEADER: u8 = 0x17;

/// What turns a folder's packed bytes into its data.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Coder {
    Copy,
    Lzma([u8; 5]),
    Lzma2(u8),
    Delta(u8),
    BcjX86,
}

struct RawCoder {
    id: Vec<u8>,
    n_in: usize,
    n_out: usize,
    props: Vec<u8>,
}

struct RawFolder {
    coders: Vec<RawCoder>,
    bind: Vec<(usize, usize)>,
    packed: Vec<usize>,
    unpack_sizes: Vec<u64>,
    crc: Option<u32>,
}

/// A folder reduced to a straight chain: decode order, first reads the packed stream.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Folder {
    /// Absolute offset of the packed stream in the archive (volumes joined).
    pub pack_off: u64,
    pub pack_size: u64,
    pub coders: Vec<Coder>,
    pub unpack_size: u64,
    pub crc: Option<u32>,
}

impl Folder {
    /// True when the data is stored as is (no compression or filter).
    pub fn is_plain(&self) -> bool {
        self.coders.iter().all(|c| *c == Coder::Copy)
    }
}

fn coder_of(c: &RawCoder) -> Result<Coder> {
    match c.id.as_slice() {
        [0x00] => Ok(Coder::Copy),
        [0x03] => Ok(Coder::Delta(c.props.first().copied().unwrap_or(0))),
        [0x04] | [0x03, 0x03, 0x01, 0x03] => Ok(Coder::BcjX86),
        [0x03, 0x01, 0x01] => {
            let p: [u8; 5] = c.props.as_slice().try_into().map_err(|_| SevenZipError::Corrupt("LZMA properties"))?;
            Ok(Coder::Lzma(p))
        }
        [0x21] => match c.props.as_slice() {
            [p] => Ok(Coder::Lzma2(*p)),
            _ => Err(SevenZipError::Corrupt("LZMA2 properties")),
        },
        [0x06, 0xF1, 0x07, 0x01] => Err(SevenZipError::Unsupported("encrypted archive")),
        [0x03, 0x03, 0x01, 0x1B] => Err(SevenZipError::Unsupported("BCJ2 filter")),
        _ => Err(SevenZipError::Unsupported("compression method (only Copy, LZMA, LZMA2, Delta and BCJ x86)")),
    }
}

impl RawFolder {
    /// Straightens the coder graph into a chain, or refuses it.
    fn chain(&self) -> Result<(Vec<Coder>, u64)> {
        if self.coders.iter().any(|c| c.n_in != 1 || c.n_out != 1) {
            return Err(SevenZipError::Unsupported("coders with several streams"));
        }
        let n = self.coders.len();
        let [packed] = self.packed.as_slice() else {
            return Err(SevenZipError::Unsupported("several packed streams in one folder"));
        };
        let mut order = Vec::with_capacity(n);
        let mut cur = *packed;
        loop {
            if order.len() >= n || cur >= n {
                return Err(SevenZipError::Corrupt("coder graph"));
            }
            order.push(cur);
            // the coder whose input is fed by this coder's output
            match self.bind.iter().find(|(_, out)| *out == cur) {
                Some((inp, _)) => cur = *inp,
                None => break,
            }
        }
        if order.len() != n {
            return Err(SevenZipError::Corrupt("coder graph"));
        }
        let mut chain = Vec::with_capacity(n);
        for &i in &order {
            chain.push(coder_of(self.coders.get(i).ok_or(SevenZipError::Corrupt("coder"))?)?);
        }
        let last = *order.last().ok_or(SevenZipError::Corrupt("coder graph"))?;
        let size = *self.unpack_sizes.get(last).ok_or(SevenZipError::Corrupt("sizes"))?;
        Ok((chain, size))
    }
}

struct Streams {
    pack_pos: u64,
    pack_sizes: Vec<u64>,
    folders: Vec<RawFolder>,
    /// (size, crc) of every substream, per folder.
    subs: Vec<Vec<(u64, Option<u32>)>>,
}

fn read_streams(c: &mut Cur) -> Result<Streams> {
    let mut pack_pos = 0u64;
    let mut pack_sizes = Vec::new();
    let mut folders: Vec<RawFolder> = Vec::new();
    let mut subs: Option<Subs> = None;
    loop {
        match c.byte()? {
            END => break,
            PACK_INFO => {
                pack_pos = c.number()?;
                let n = c.count()?;
                loop {
                    match c.byte()? {
                        END => break,
                        SIZE => {
                            pack_sizes = (0..n).map(|_| c.number()).collect::<Result<_>>()?;
                        }
                        CRC => {
                            c.digests(n)?;
                        }
                        _ => return Err(SevenZipError::Corrupt("pack info")),
                    }
                }
            }
            UNPACK_INFO => folders = read_unpack_info(c)?,
            SUBSTREAMS => subs = Some(read_substreams(c, &folders)?),
            _ => return Err(SevenZipError::Corrupt("streams info")),
        }
    }
    let subs = match subs {
        Some(s) => s,
        None => {
            let mut v = Vec::with_capacity(folders.len());
            for f in &folders {
                let (_, size) = f.chain().or_else(|_| {
                    // the size is needed even when the chain is refused later
                    f.unpack_sizes.last().copied().map(|s| (Vec::new(), s)).ok_or(SevenZipError::Corrupt("sizes"))
                })?;
                v.push(vec![(size, f.crc)]);
            }
            v
        }
    };
    Ok(Streams { pack_pos, pack_sizes, folders, subs })
}

fn read_unpack_info(c: &mut Cur) -> Result<Vec<RawFolder>> {
    if c.byte()? != FOLDER {
        return Err(SevenZipError::Corrupt("folder list"));
    }
    let n = c.count()?;
    if n > MAX_ITEMS {
        return Err(SevenZipError::Unsupported("too many folders"));
    }
    if c.byte()? != 0 {
        return Err(SevenZipError::Unsupported("external header data"));
    }
    let mut folders = Vec::with_capacity(n);
    for _ in 0..n {
        let ncoders = c.count()?;
        if ncoders == 0 || ncoders > MAX_CODERS {
            return Err(SevenZipError::Corrupt("coder count"));
        }
        let mut coders = Vec::with_capacity(ncoders);
        let (mut total_in, mut total_out) = (0usize, 0usize);
        for _ in 0..ncoders {
            let flag = c.byte()?;
            if flag & 0x80 != 0 {
                return Err(SevenZipError::Unsupported("alternative coder methods"));
            }
            let id = c.take(usize::from(flag & 0x0F))?.to_vec();
            let (n_in, n_out) = if flag & 0x10 != 0 { (c.count()?, c.count()?) } else { (1, 1) };
            if n_in > MAX_CODERS || n_out > MAX_CODERS {
                return Err(SevenZipError::Corrupt("coder streams"));
            }
            let props = if flag & 0x20 != 0 {
                let len = c.count()?;
                c.take(len)?.to_vec()
            } else {
                Vec::new()
            };
            total_in = total_in.saturating_add(n_in);
            total_out = total_out.saturating_add(n_out);
            coders.push(RawCoder { id, n_in, n_out, props });
        }
        let nbind = total_out.checked_sub(1).ok_or(SevenZipError::Corrupt("coder streams"))?;
        let mut bind = Vec::with_capacity(nbind);
        for _ in 0..nbind {
            let i = usize::try_from(c.number()?).map_err(|_| SevenZipError::Corrupt("bind pair"))?;
            let o = usize::try_from(c.number()?).map_err(|_| SevenZipError::Corrupt("bind pair"))?;
            if i >= total_in || o >= total_out {
                return Err(SevenZipError::Corrupt("bind pair"));
            }
            bind.push((i, o));
        }
        let npacked = total_in.checked_sub(nbind).ok_or(SevenZipError::Corrupt("packed streams"))?;
        let packed = if npacked == 1 {
            let free = (0..total_in).find(|i| !bind.iter().any(|(b, _)| b == i));
            vec![free.ok_or(SevenZipError::Corrupt("packed streams"))?]
        } else {
            (0..npacked)
                .map(|_| usize::try_from(c.number()?).map_err(|_| SevenZipError::Corrupt("packed stream")))
                .collect::<Result<_>>()?
        };
        folders.push(RawFolder { coders, bind, packed, unpack_sizes: Vec::new(), crc: None });
    }
    if c.byte()? != CODERS_UNPACK_SIZE {
        return Err(SevenZipError::Corrupt("unpack sizes"));
    }
    for f in &mut folders {
        let outs: usize = f.coders.iter().map(|k| k.n_out).sum();
        f.unpack_sizes = (0..outs).map(|_| c.number()).collect::<Result<_>>()?;
    }
    loop {
        match c.byte()? {
            END => break,
            CRC => {
                let d = c.digests(folders.len())?;
                for (f, crc) in folders.iter_mut().zip(d) {
                    f.crc = crc;
                }
            }
            _ => return Err(SevenZipError::Corrupt("unpack info")),
        }
    }
    Ok(folders)
}

fn folder_size(f: &RawFolder) -> Result<u64> {
    // a folder's data is the output of the coder no bind pair consumes
    let mut idx = 0usize;
    let mut found = None;
    for (ci, k) in f.coders.iter().enumerate() {
        for _ in 0..k.n_out {
            if !f.bind.iter().any(|(_, o)| *o == idx) {
                found = Some(idx);
            }
            idx = idx.saturating_add(1);
        }
        let _ = ci;
    }
    let i = found.ok_or(SevenZipError::Corrupt("folder output"))?;
    f.unpack_sizes.get(i).copied().ok_or(SevenZipError::Corrupt("sizes"))
}

fn read_substreams(c: &mut Cur, folders: &[RawFolder]) -> Result<Subs> {
    let mut counts = vec![1usize; folders.len()];
    let mut id = c.byte()?;
    if id == NUM_UNPACK_STREAM {
        for n in &mut counts {
            *n = c.count()?;
        }
        id = c.byte()?;
    }
    let mut out: Vec<Vec<(u64, Option<u32>)>> = Vec::with_capacity(folders.len());
    for (f, &n) in folders.iter().zip(&counts) {
        let total = folder_size(f)?;
        let mut sizes = Vec::with_capacity(n);
        if n > 0 {
            let mut sum = 0u64;
            if id == SIZE {
                for _ in 1..n {
                    let s = c.number()?;
                    sum = sum.checked_add(s).ok_or(SevenZipError::Corrupt("sizes overflow"))?;
                    sizes.push(s);
                }
            } else if n > 1 {
                return Err(SevenZipError::Corrupt("substream sizes missing"));
            }
            sizes.push(total.checked_sub(sum).ok_or(SevenZipError::Corrupt("substream sizes"))?);
        }
        out.push(sizes.into_iter().map(|s| (s, None)).collect());
    }
    if id == SIZE {
        id = c.byte()?;
    }
    // folders with one substream and a folder CRC already know it
    let unknown: Vec<(usize, usize)> = out
        .iter()
        .enumerate()
        .flat_map(|(fi, v)| (0..v.len()).map(move |si| (fi, si)))
        .filter(|&(fi, _)| {
            !(out.get(fi).is_some_and(|v| v.len() == 1) && folders.get(fi).is_some_and(|f| f.crc.is_some()))
        })
        .collect();
    for (fi, v) in out.iter_mut().enumerate() {
        if let (1, Some(f), Some(e)) = (v.len(), folders.get(fi), v.first_mut()) {
            e.1 = f.crc;
        }
    }
    loop {
        match id {
            END => break,
            CRC => {
                let d = c.digests(unknown.len())?;
                for (&(fi, si), crc) in unknown.iter().zip(d) {
                    if let Some(e) = out.get_mut(fi).and_then(|v| v.get_mut(si)) {
                        e.1 = crc;
                    }
                }
            }
            _ => return Err(SevenZipError::Corrupt("substreams info")),
        }
        id = c.byte()?;
    }
    Ok(out)
}

// ---- the archive ---------------------------------------------------------------------------------

/// One entry of the archive.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Entry {
    pub name: String,
    pub size: u64,
    pub is_dir: bool,
    pub crc: Option<u32>,
    /// (folder index, offset of the data in the folder's output).
    place: Option<(usize, u64)>,
}

#[derive(Debug)]
pub struct Archive {
    pub entries: Vec<Entry>,
    folders: Vec<Folder>,
}

/// Reads the archive structure from `src` (the volumes joined into one source).
pub async fn read_archive(src: &dyn ReadAt) -> Result<Archive> {
    let mut sig = [0u8; 32];
    let got = src.read_at(0, &mut sig).await?;
    if got < sig.len() {
        return Err(SevenZipError::Incomplete);
    }
    if sig.get(..6) != Some(&SIGNATURE[..]) {
        return Err(SevenZipError::Corrupt("not a 7z archive"));
    }
    if sig.get(6).copied() != Some(0) {
        return Err(SevenZipError::Unsupported("7z format version"));
    }
    let mut c = Cur::new(sig.get(8..).unwrap_or_default());
    let start_crc = c.u32()?;
    if crc32(sig.get(12..32).unwrap_or_default()) != start_crc {
        return Err(SevenZipError::Corrupt("start header checksum"));
    }
    let next_off = u64::from_le_bytes(sig.get(12..20).and_then(|s| s.try_into().ok()).unwrap_or([0; 8]));
    let next_size = u64::from_le_bytes(sig.get(20..28).and_then(|s| s.try_into().ok()).unwrap_or([0; 8]));
    let next_crc = u32::from_le_bytes(sig.get(28..32).and_then(|s| s.try_into().ok()).unwrap_or([0; 4]));
    if next_size == 0 {
        return Ok(Archive { entries: Vec::new(), folders: Vec::new() });
    }
    if next_size > MAX_HEADER {
        return Err(SevenZipError::Corrupt("header size"));
    }
    let at = SIG_HEADER.checked_add(next_off).ok_or(SevenZipError::Corrupt("header offset"))?;
    let end = at.checked_add(next_size).ok_or(SevenZipError::Corrupt("header offset"))?;
    if end > src.len() {
        return Err(SevenZipError::Incomplete);
    }
    let mut header = read_exact(src, at, next_size).await?;
    if crc32(&header) != next_crc {
        return Err(SevenZipError::Corrupt("header checksum"));
    }
    for _ in 0..MAX_NESTING {
        let mut c = Cur::new(&header);
        match c.byte()? {
            HEADER => return parse_header(&mut c),
            ENCODED_HEADER => {
                let s = read_streams(&mut c)?;
                let folders = place_folders(&s, src.len())?;
                let f = folders.first().ok_or(SevenZipError::Corrupt("encoded header"))?;
                if f.pack_size > MAX_HEADER || f.unpack_size > MAX_HEADER {
                    return Err(SevenZipError::Corrupt("header size"));
                }
                let packed = read_exact(src, f.pack_off, f.pack_size).await?;
                let mut dec = Decoder::new(SliceBytes::new(packed), f)?;
                let mut out = Vec::new();
                dec.produce_detailed(usize::try_from(f.unpack_size).unwrap_or(usize::MAX), &mut out)
                    .map_err(|_| SevenZipError::Corrupt("the encoded header does not decode"))?;
                if f.crc.is_some_and(|crc| crc32(&out) != crc) {
                    return Err(SevenZipError::Corrupt("encoded header checksum"));
                }
                header = out;
            }
            _ => return Err(SevenZipError::Corrupt("header kind")),
        }
    }
    Err(SevenZipError::Corrupt("encoded headers nest too deep"))
}

async fn read_exact(src: &dyn ReadAt, off: u64, len: u64) -> Result<Vec<u8>> {
    let n = usize::try_from(len).map_err(|_| SevenZipError::Corrupt("length"))?;
    let mut buf = vec![0u8; n];
    if src.read_at(off, &mut buf).await? != n {
        return Err(SevenZipError::Incomplete);
    }
    Ok(buf)
}

/// The folders with their packed streams located.
fn place_folders(s: &Streams, src_len: u64) -> Result<Vec<Folder>> {
    let mut out = Vec::with_capacity(s.folders.len());
    let mut pack_index = 0usize;
    let mut off = SIG_HEADER.checked_add(s.pack_pos).ok_or(SevenZipError::Corrupt("pack position"))?;
    // offsets of every packed stream, in order
    let mut offsets = Vec::with_capacity(s.pack_sizes.len());
    for &size in &s.pack_sizes {
        offsets.push((off, size));
        off = off.checked_add(size).ok_or(SevenZipError::Corrupt("pack sizes"))?;
    }
    for f in &s.folders {
        let (coders, unpack_size) = f.chain()?;
        let (pack_off, pack_size) = *offsets.get(pack_index).ok_or(SevenZipError::Corrupt("packed streams"))?;
        pack_index = pack_index.saturating_add(f.packed.len());
        if pack_off.checked_add(pack_size).is_none_or(|e| e > src_len) {
            return Err(SevenZipError::Incomplete);
        }
        out.push(Folder { pack_off, pack_size, coders, unpack_size, crc: f.crc });
    }
    Ok(out)
}

fn parse_header(c: &mut Cur) -> Result<Archive> {
    let mut streams: Option<Streams> = None;
    let mut files: Vec<(String, bool, bool)> = Vec::new(); // name, has_stream, is_dir
    loop {
        match c.byte()? {
            END => break,
            ARCHIVE_PROPS => loop {
                if c.byte()? == END {
                    break;
                }
                let n = c.count()?;
                c.take(n)?;
            },
            ADDITIONAL => return Err(SevenZipError::Unsupported("additional streams")),
            MAIN_STREAMS => streams = Some(read_streams(c)?),
            FILES_INFO => files = read_files(c)?,
            _ => return Err(SevenZipError::Corrupt("header")),
        }
    }
    let streams =
        streams.unwrap_or(Streams { pack_pos: 0, pack_sizes: Vec::new(), folders: Vec::new(), subs: Vec::new() });
    // Folder placement needs the source length only to detect missing volumes; checked when opened.
    let folders = place_folders(&streams, u64::MAX)?;
    let mut entries = Vec::with_capacity(files.len());
    let mut subs = streams
        .subs
        .iter()
        .enumerate()
        .flat_map(|(fi, v)| {
            let mut off = 0u64;
            v.iter().map(move |&(size, crc)| {
                let here = off;
                off = off.saturating_add(size);
                (fi, here, size, crc)
            })
        })
        .collect::<Vec<_>>()
        .into_iter();
    for (name, has_stream, is_dir) in files {
        if has_stream {
            let (fi, off, size, crc) = subs.next().ok_or(SevenZipError::Corrupt("more files than data"))?;
            entries.push(Entry { name, size, is_dir: false, crc, place: Some((fi, off)) });
        } else {
            entries.push(Entry { name, size: 0, is_dir, crc: None, place: None });
        }
    }
    Ok(Archive { entries, folders })
}

fn read_files(c: &mut Cur) -> Result<Vec<(String, bool, bool)>> {
    let n = c.count()?;
    if n > MAX_ITEMS {
        return Err(SevenZipError::Unsupported("too many files"));
    }
    let mut names: Vec<String> = vec![String::new(); n];
    let mut empty_stream = vec![false; n];
    let mut empty_file: Vec<bool> = Vec::new();
    loop {
        let id = c.byte()?;
        if id == END {
            break;
        }
        let size = c.count()?;
        let mut p = Cur::new(c.take(size)?);
        match id {
            EMPTY_STREAM => empty_stream = p.bits(n)?,
            EMPTY_FILE => {
                let k = empty_stream.iter().filter(|e| **e).count();
                empty_file = p.bits(k)?;
            }
            NAMES => {
                if p.byte()? != 0 {
                    return Err(SevenZipError::Unsupported("external file names"));
                }
                let rest = p.take(p.left())?;
                let units: Vec<u16> =
                    rest.chunks_exact(2).filter_map(|b| <[u8; 2]>::try_from(b).ok().map(u16::from_le_bytes)).collect();
                let mut it = units.split(|u| *u == 0);
                for slot in &mut names {
                    *slot = String::from_utf16_lossy(it.next().ok_or(SevenZipError::Corrupt("file names"))?);
                }
            }
            _ => {} // times, attributes, anti items, padding
        }
    }
    let mut empties = empty_file.into_iter();
    Ok(names
        .into_iter()
        .zip(empty_stream)
        .map(|(name, empty)| {
            if empty {
                // an empty entry is a directory unless the EmptyFile vector says it is a file
                let is_file = empties.next().unwrap_or(false);
                (name, false, !is_file)
            } else {
                (name, true, false)
            }
        })
        .collect())
}

impl Archive {
    /// The folders, for diagnostics.
    pub fn folders(&self) -> &[Folder] {
        &self.folders
    }

    /// The file `index` as a seekable source over the archive's source `src`.
    pub fn open(&self, index: usize, src: &Arc<dyn ReadAt>) -> Result<Arc<dyn ReadAt>> {
        let e = self.entries.get(index).ok_or(SevenZipError::Corrupt("no such entry"))?;
        let Some((fi, off)) = e.place else {
            return Ok(Arc::new(Composite::new(Vec::new())?));
        };
        let f = self.folders.get(fi).ok_or(SevenZipError::Corrupt("folder"))?;
        if f.pack_off.checked_add(f.pack_size).is_none_or(|end| end > src.len()) {
            return Err(SevenZipError::Incomplete);
        }
        if off.checked_add(e.size).is_none_or(|end| end > f.unpack_size) {
            return Err(SevenZipError::Corrupt("file reaches past its block"));
        }
        if f.is_plain() {
            if f.pack_size != f.unpack_size {
                return Err(SevenZipError::Corrupt("stored block size"));
            }
            let start = f.pack_off.checked_add(off).ok_or(SevenZipError::Corrupt("offset"))?;
            let extent = Extent { source: Arc::clone(src), start, len: e.size };
            return Ok(Arc::new(Composite::new(vec![extent])?));
        }
        if off != 0 {
            return Err(SevenZipError::Unsupported("a file in the middle of a compressed block"));
        }
        for c in &f.coders {
            if let Coder::Lzma(p) = c {
                let dict = u32::from_le_bytes([p[1], p[2], p[3], p[4]]);
                if usize::try_from(dict).unwrap_or(usize::MAX) > MAX_DICT_USE {
                    return Err(SevenZipError::Unsupported("dictionary larger than 256 MiB"));
                }
            }
        }
        let folder = f.clone();
        let src = Arc::clone(src);
        let make = move |handle: Handle| -> std::result::Result<Box<dyn Producer>, ReadError> {
            let bytes = BlockingSource::new(handle, Arc::clone(&src), folder.pack_off, folder.pack_size);
            let dec = Decoder::new(bytes, &folder).map_err(|_| ReadError::Corrupt("7z coder setup"))?;
            Ok(Box::new(dec))
        };
        Ok(Arc::new(SeqFile::new(e.size, Arc::new(make))))
    }
}

// ---- decoding a folder ---------------------------------------------------------------------------

/// Packed bytes held in memory (headers).
struct SliceBytes {
    buf: Vec<u8>,
    pos: usize,
}

impl SliceBytes {
    fn new(buf: Vec<u8>) -> Self {
        SliceBytes { buf, pos: 0 }
    }
}

impl ByteSource for SliceBytes {
    fn byte(&mut self) -> std::result::Result<u8, LzmaError> {
        let b = *self.buf.get(self.pos).ok_or(LzmaError::Truncated)?;
        self.pos = self.pos.saturating_add(1);
        Ok(b)
    }
}

/// Packed bytes read from an async source on a blocking thread.
struct BlockingSource {
    handle: Handle,
    src: Arc<dyn ReadAt>,
    /// Next offset to fetch and where the stream ends.
    next: u64,
    end: u64,
    buf: Vec<u8>,
    at: usize,
}

impl BlockingSource {
    fn new(handle: Handle, src: Arc<dyn ReadAt>, start: u64, len: u64) -> Self {
        BlockingSource { handle, src, next: start, end: start.saturating_add(len), buf: Vec::new(), at: 0 }
    }
}

impl ByteSource for BlockingSource {
    fn byte(&mut self) -> std::result::Result<u8, LzmaError> {
        if self.at >= self.buf.len() {
            let want = usize::try_from(self.end.saturating_sub(self.next)).unwrap_or(usize::MAX).min(256 << 10);
            if want == 0 {
                return Err(LzmaError::Truncated);
            }
            self.buf.resize(want, 0);
            let got =
                self.handle.block_on(self.src.read_at(self.next, &mut self.buf)).map_err(|_| LzmaError::Truncated)?;
            if got == 0 {
                return Err(LzmaError::Truncated);
            }
            self.buf.truncate(got);
            self.next = self.next.saturating_add(got as u64);
            self.at = 0;
        }
        let b = *self.buf.get(self.at).ok_or(LzmaError::Truncated)?;
        self.at = self.at.saturating_add(1);
        Ok(b)
    }
}

enum Base {
    Copy,
    Lzma(Box<Lzma>),
    Lzma2(Box<Lzma2>),
}

struct Stage {
    filter: Box<dyn Filter>,
    held: Vec<u8>,
}

/// Decodes one folder: the compressor, then its filters, handing out the result in pieces.
pub struct Decoder<S: ByteSource> {
    src: S,
    base: Base,
    stages: Vec<Stage>,
    /// Bytes the base coder still owes.
    base_left: u64,
    ready: Vec<u8>,
}

impl<S: ByteSource> Decoder<S> {
    pub fn new(src: S, f: &Folder) -> Result<Self> {
        let mut it = f.coders.iter();
        let (base, first_filter) = match it.next() {
            Some(Coder::Lzma(p)) => (Base::Lzma(Box::new(Lzma::new(p, Some(f.unpack_size)).map_err(lz)?)), None),
            Some(Coder::Lzma2(p)) => (Base::Lzma2(Box::new(Lzma2::new(*p, MAX_DICT_USE).map_err(lz)?)), None),
            Some(Coder::Copy) | None => (Base::Copy, None),
            Some(other) => (Base::Copy, Some(other)),
        };
        let mut stages = Vec::new();
        for c in first_filter.into_iter().chain(it) {
            let filter: Box<dyn Filter> = match c {
                Coder::Copy => continue,
                Coder::Delta(p) => Box::new(Delta::new(*p)),
                Coder::BcjX86 => Box::new(BcjX86::new()),
                Coder::Lzma(_) | Coder::Lzma2(_) => return Err(SevenZipError::Unsupported("chained compressors")),
            };
            stages.push(Stage { filter, held: Vec::new() });
        }
        Ok(Decoder { src, base, stages, base_left: f.unpack_size, ready: Vec::new() })
    }

    /// Pulls one batch of base output through the filters. False when the base is exhausted.
    fn step(&mut self, want: usize) -> Result<bool> {
        if self.base_left == 0 {
            return Ok(false);
        }
        let n = usize::try_from(self.base_left).unwrap_or(usize::MAX).min(want).clamp(1, 1 << 20);
        let mut raw = Vec::with_capacity(n);
        let mut last = false;
        match &mut self.base {
            Base::Copy => {
                for _ in 0..n {
                    raw.push(self.src.byte().map_err(lz)?);
                }
            }
            Base::Lzma(l) => last = l.decode(&mut self.src, &mut raw, n).map_err(lz)? == Status::Done,
            Base::Lzma2(l) => last = l.decode(&mut self.src, &mut raw, n).map_err(lz)? == Status::Done,
        }
        let produced = raw.len() as u64;
        if produced > self.base_left {
            return Err(SevenZipError::Corrupt("coder output exceeds the stated size"));
        }
        self.base_left = self.base_left.saturating_sub(produced);
        if last && self.base_left > 0 {
            return Err(SevenZipError::Corrupt("coder output ends early"));
        }
        let last = self.base_left == 0;
        let mut data = raw;
        for st in &mut self.stages {
            let mut buf = std::mem::take(&mut st.held);
            buf.extend_from_slice(&data);
            let done = if last { buf.len() } else { st.filter.convert(&mut buf) };
            if last {
                st.filter.convert(&mut buf);
            }
            st.held = buf.split_off(done);
            data = buf;
        }
        self.ready.extend_from_slice(&data);
        Ok(true)
    }
}

fn lz(e: LzmaError) -> SevenZipError {
    match e {
        LzmaError::Truncated => SevenZipError::Incomplete,
        LzmaError::DictTooLarge | LzmaError::TooLarge => SevenZipError::Unsupported("coder limits"),
        LzmaError::BadProps | LzmaError::Corrupt => SevenZipError::Corrupt("compressed data"),
    }
}

impl<S: ByteSource + Send> Producer for Decoder<S> {
    fn produce(&mut self, want: usize, out: &mut Vec<u8>) -> std::result::Result<(), ReadError> {
        while self.ready.len() < want {
            match self.step(want.saturating_sub(self.ready.len())) {
                Ok(true) => {}
                Ok(false) => break,
                Err(SevenZipError::Incomplete) => return Err(ReadError::Corrupt("7z data is incomplete")),
                Err(_) => return Err(ReadError::Corrupt("7z data is corrupt")),
            }
        }
        let n = want.min(self.ready.len());
        out.extend(self.ready.drain(..n));
        Ok(())
    }
}

impl<S: ByteSource + Send> Decoder<S> {
    /// Same as [`Producer::produce`] but with the detailed error (headers).
    fn produce_detailed(&mut self, want: usize, out: &mut Vec<u8>) -> Result<()> {
        while self.ready.len() < want {
            if !self.step(want.saturating_sub(self.ready.len()))? {
                break;
            }
        }
        let n = want.min(self.ready.len());
        out.extend(self.ready.drain(..n));
        Ok(())
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used, clippy::indexing_slicing, clippy::arithmetic_side_effects)]
mod tests {
    use super::*;
    use crate::vfs::read::MemFile;

    #[test]
    fn a_header_claiming_hundreds_of_thousands_of_files_is_refused_before_allocating() {
        // 200000 as a 7z number (0xC3 0x40 0x0D), followed by enough bytes to pass the "fits" check.
        let mut h = vec![0xC3, 0x40, 0x0D];
        h.resize(300_000, 0);
        assert!(matches!(read_files(&mut Cur::new(&h)), Err(SevenZipError::Unsupported("too many files"))));
    }

    fn dir() -> String {
        format!("{}/tests/fixtures/7z", env!("CARGO_MANIFEST_DIR"))
    }

    fn load(name: &str) -> Vec<u8> {
        std::fs::read(format!("{}/{name}", dir())).unwrap()
    }

    /// The archive as a source; `multi.7z` stands for its volumes joined.
    fn source(name: &str) -> Arc<dyn ReadAt> {
        let volumes: Vec<String> = {
            let mut v: Vec<String> = std::fs::read_dir(dir())
                .unwrap()
                .map(|e| e.unwrap().file_name().into_string().unwrap())
                .filter(|f| f.starts_with(&format!("{name}.7z.")))
                .collect();
            v.sort();
            v
        };
        if volumes.is_empty() {
            return Arc::new(MemFile(load(&format!("{name}.7z"))));
        }
        let parts: Vec<Arc<dyn ReadAt>> =
            volumes.iter().map(|f| Arc::new(MemFile(load(f))) as Arc<dyn ReadAt>).collect();
        Arc::new(Composite::concat(parts).unwrap())
    }

    /// What `7zz l -slt` printed: (path, size, is_dir, crc).
    fn listing(name: &str) -> Vec<(String, u64, bool, Option<u32>)> {
        let text = String::from_utf8(load(&format!("{name}.slt"))).unwrap();
        let body = text.split("\n----------\n").nth(1).unwrap();
        body.split("\n\n")
            .filter(|b| b.contains("Path = "))
            .map(|b| {
                let get = |k: &str| {
                    b.lines().find_map(|l| l.strip_prefix(&format!("{k} = "))).unwrap_or_default().trim().to_owned()
                };
                (
                    get("Path"),
                    get("Size").parse().unwrap(),
                    get("Attributes").starts_with('D'),
                    u32::from_str_radix(&get("CRC"), 16).ok(),
                )
            })
            .collect()
    }

    async fn read_all(f: &Arc<dyn ReadAt>) -> Vec<u8> {
        let mut buf = vec![0u8; f.len() as usize];
        assert_eq!(f.read_at(0, &mut buf).await.unwrap(), buf.len());
        buf
    }

    const ALL: [&str; 9] = ["copy", "lzma", "lzma2plain", "solid", "bcj", "delta", "mixed", "multi", "multicopy"];

    #[tokio::test]
    async fn the_listing_matches_7zip() {
        for name in ALL {
            let src = source(name);
            let a = read_archive(src.as_ref()).await.unwrap();
            let mut got: Vec<_> = a.entries.iter().map(|e| (e.name.clone(), e.size, e.is_dir, e.crc)).collect();
            let mut want = listing(name);
            got.sort();
            want.sort();
            assert_eq!(got, want, "{name}");
        }
    }

    #[tokio::test]
    async fn files_extract_to_the_original_bytes() {
        let mut extracted = 0;
        for name in ALL {
            let src = source(name);
            let a = read_archive(src.as_ref()).await.unwrap();
            for (i, e) in a.entries.iter().enumerate() {
                if e.is_dir {
                    continue;
                }
                match a.open(i, &src) {
                    Ok(f) => {
                        let want = std::fs::read(format!("{}/in/{}", dir(), e.name)).unwrap();
                        assert_eq!(f.len(), want.len() as u64, "{name}/{}", e.name);
                        assert_eq!(read_all(&f).await, want, "{name}/{}", e.name);
                        if let Some(crc) = e.crc {
                            assert_eq!(crc32(&want), crc, "{name}/{}", e.name);
                        }
                        extracted += 1;
                    }
                    // a later file of a compressed solid block is the one refusal
                    Err(SevenZipError::Unsupported(m)) => {
                        assert!(m.contains("middle of a compressed block"), "{name}/{}: {m}", e.name)
                    }
                    Err(other) => panic!("{name}/{}: {other}", e.name),
                }
            }
        }
        assert_eq!(extracted, 16);
    }

    #[tokio::test]
    async fn the_methods_are_recognised() {
        async fn method(n: &str) -> Vec<Coder> {
            let a = read_archive(source(n).as_ref()).await.unwrap();
            a.folders()[0].coders.clone()
        }
        assert_eq!(method("copy").await, vec![Coder::Copy]);
        assert!(matches!(method("lzma").await[..], [Coder::Lzma(_)]));
        assert!(matches!(method("bcj").await[..], [Coder::Lzma2(_), Coder::BcjX86]));
        assert!(matches!(method("delta").await[..], [Coder::Lzma2(_), Coder::Delta(1)]));
    }

    #[tokio::test]
    async fn encrypted_bcj2_and_ppmd_archives_are_refused_by_name() {
        for (name, what) in [("aes", "encrypted"), ("bcj2", "several"), ("ppmd", "compression method")] {
            let r = read_archive(source(name).as_ref()).await;
            match r {
                Err(SevenZipError::Unsupported(m)) => assert!(m.contains(what), "{name}: {m}"),
                other => panic!("{name}: {other:?}"),
            }
        }
    }

    #[tokio::test]
    async fn a_missing_volume_is_incomplete_not_a_panic() {
        let data = load("multicopy.7z.001");
        let r = read_archive(&MemFile(data)).await;
        assert!(matches!(r, Err(SevenZipError::Incomplete | SevenZipError::Corrupt(_))), "{r:?}");
        let whole = load("lzma.7z");
        let r = read_archive(&MemFile(whole[..whole.len() - 20].to_vec())).await;
        assert!(r.is_err());
    }

    #[tokio::test]
    async fn damaged_archives_never_panic() {
        for name in ["delta", "lzma", "solid", "mixed"] {
            let orig = load(&format!("{name}.7z"));
            // every byte of the signature header and the header region at the end, then a stride
            let tail = orig.len().saturating_sub(300);
            let idx: Vec<usize> = (0..32).chain(tail..orig.len()).chain((32..tail).step_by(97)).collect();
            for i in idx {
                for flip in [0x01u8, 0x80, 0xFF] {
                    let mut d = orig.clone();
                    d[i] ^= flip;
                    let src: Arc<dyn ReadAt> = Arc::new(MemFile(d));
                    if let Ok(a) = read_archive(src.as_ref()).await {
                        for k in 0..a.entries.len() {
                            if let Ok(f) = a.open(k, &src) {
                                let mut buf = vec![0u8; f.len().min(4096) as usize];
                                let _ = f.read_at(0, &mut buf).await;
                            }
                        }
                    }
                }
            }
            for cut in (0..orig.len()).step_by(53) {
                let _ = read_archive(&MemFile(orig[..cut].to_vec())).await;
            }
        }
    }

    #[tokio::test]
    async fn seeking_inside_a_compressed_file_reads_the_right_bytes() {
        let src = source("bcj");
        let a = read_archive(src.as_ref()).await.unwrap();
        let f = a.open(0, &src).unwrap();
        let want = std::fs::read(format!("{}/in/c.bin", dir())).unwrap();
        for (off, n) in [(50_000usize, 1000usize), (10, 5), (59_000, 5000), (0, 100), (30_000, 4096)] {
            let mut buf = vec![0u8; n];
            let got = f.read_at(off as u64, &mut buf).await.unwrap();
            assert_eq!(&buf[..got], &want[off..off + got], "at {off}");
        }
    }

    #[test]
    fn numbers_decode_per_the_format() {
        let n = |b: &[u8]| Cur::new(b).number().unwrap();
        assert_eq!(n(&[0x7F]), 0x7F);
        assert_eq!(n(&[0x80, 0x80]), 0x80);
        assert_eq!(n(&[0xBF, 0xFF]), 0x3FFF);
        assert_eq!(n(&[0xC1, 0x02, 0x03]), 0x10302);
        assert_eq!(n(&[0xFF, 1, 0, 0, 0, 0, 0, 0, 0]), 1);
        assert!(Cur::new(&[0xFF, 1]).number().is_err());
    }
}
