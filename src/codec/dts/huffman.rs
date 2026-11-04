//! The Huffman code books of Annex D.5 as binary trees, built once from the generated tables.

use std::sync::OnceLock;

use super::tables::{self, Code};
use super::{Bits, DtsError};

/// Levels are stored biased, so that a leaf and a node index fit in one `u32`.
const BIAS: i32 = 1024;

/// A complete prefix code: each node holds its two children, a leaf as `(level + BIAS) << 1 | 1`, a node as
/// `index << 1`. 0 (the root, never a child) marks a missing branch, which a complete code does not have.
pub(super) struct Book {
    nodes: Vec<[u32; 2]>,
}

impl Book {
    fn new(codes: &[Code]) -> Book {
        let mut nodes = vec![[0u32; 2]];
        for &(level, len, code) in codes {
            let mut at = 0usize;
            for i in (0..u32::from(len)).rev() {
                let bit = ((code >> i) & 1) as usize;
                if i == 0 {
                    nodes[at][bit] = (((i32::from(level) + BIAS) as u32) << 1) | 1;
                } else if nodes[at][bit] == 0 {
                    nodes.push([0; 2]);
                    let next = nodes.len() - 1;
                    nodes[at][bit] = (next as u32) << 1;
                    at = next;
                } else {
                    at = (nodes[at][bit] >> 1) as usize;
                }
            }
        }
        Book { nodes }
    }

    /// Reads one code. The tables are complete codes, so a stream cannot fall off the tree; the check is
    /// there all the same.
    pub(super) fn read(&self, b: &mut Bits<'_>) -> Result<i32, DtsError> {
        let mut at = 0usize;
        loop {
            let next = *self.nodes.get(at).ok_or(DtsError::Bad("Huffman code"))?.get(b.get(1)? as usize).unwrap_or(&0);
            if next & 1 == 1 {
                return Ok((next >> 1) as i32 - BIAS);
            }
            if next == 0 {
                return Err(DtsError::Bad("Huffman code"));
            }
            at = (next >> 1) as usize;
        }
    }
}

/// Every book the core uses, by the field that selects it.
pub(super) struct Books {
    /// THUFF 0 to 3: A4 to D4 (table 5-23).
    pub tmode: [Book; 4],
    /// SHUFF and JOIN_SHUFF 0 to 4: SA129 to SE129 (table 5-24).
    pub scale: [Book; 5],
    /// BHUFF 0 to 4: A12 to E12 (table 5-25).
    pub abits: [Book; 5],
    /// ABITS 1 to 10, by SEL (table 5-26); a SEL past the end means block code or none.
    pub audio: [Vec<Book>; 10],
}

/// The code lists behind [`Books`], in the same order (the test generator writes with them).
pub(super) const TMODE_CODES: [&[Code]; 4] = [&tables::A4, &tables::B4, &tables::C4, &tables::D4];
pub(super) const SCALE_CODES: [&[Code]; 5] =
    [&tables::SA129, &tables::SB129, &tables::SC129, &tables::SD129, &tables::SE129];
pub(super) const ABITS_CODES: [&[Code]; 5] = [&tables::A12, &tables::B12, &tables::C12, &tables::D12, &tables::E12];
pub(super) const AUDIO_CODES: [&[&[Code]]; 10] = {
    use tables::*;
    [
        &[&A3],
        &[&A5, &B5, &C5],
        &[&A7, &B7, &C7],
        &[&A9, &B9, &C9],
        &[&A13, &B13, &C13],
        &[&A17, &B17, &C17, &D17, &E17, &F17, &G17],
        &[&A25, &B25, &C25, &D25, &E25, &F25, &G25],
        &[&A33, &B33, &C33, &D33, &E33, &F33, &G33],
        &[&A65, &B65, &C65, &D65, &E65, &F65, &G65],
        &[&A129, &B129, &C129, &D129, &E129, &F129, &G129],
    ]
};

pub(super) fn books() -> &'static Books {
    static BOOKS: OnceLock<Books> = OnceLock::new();
    BOOKS.get_or_init(|| Books {
        tmode: TMODE_CODES.map(Book::new),
        scale: SCALE_CODES.map(Book::new),
        abits: ABITS_CODES.map(Book::new),
        audio: AUDIO_CODES.map(|group| group.iter().map(|c| Book::new(c)).collect()),
    })
}
