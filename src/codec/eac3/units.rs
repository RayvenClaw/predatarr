//! Access units and the channel layout of programs with more than 5.1 channels (Annex E §3.8, docs/specs/streaming.md
//! §34.2): independent substream 0 followed by the dependent substreams that add to it or replace some of its
//! channels.

use super::{Header, parse_header};

/// The output slots of a program, in FLAC's order for eight channels: front left and right, centre, low
/// frequencies, back left and right, side left and right. (E-AC-3 calls the sides "surround" and the backs
/// "rear surround".)
pub const SLOT_L: usize = 0;
pub const SLOT_R: usize = 1;
pub const SLOT_C: usize = 2;
pub const SLOT_LFE: usize = 3;
pub const SLOT_LS: usize = 4;
pub const SLOT_RS: usize = 5;
pub const SLOT_LRS: usize = 6;
pub const SLOT_RRS: usize = 7;

/// The frames of the access unit at the start of `b`: independent substream 0 and the dependent frames right
/// behind it, whole. `None` if `b` does not start with such a frame or the first is cut short.
pub fn unit_parts(b: &[u8]) -> Option<Vec<(Header, &[u8])>> {
    let main = parse_header(b).ok().filter(Header::is_main)?;
    let mut out = vec![(main, b.get(..main.frame_bytes)?)];
    let mut at = main.frame_bytes;
    while let Some(rest) = b.get(at..).filter(|r| r.len() >= 6) {
        match parse_header(rest) {
            Ok(h) if h.strmtyp == 1 && h.bsid > 8 => match rest.get(..h.frame_bytes) {
                Some(frame) => {
                    out.push((h, frame));
                    at = at.saturating_add(h.frame_bytes);
                }
                None => break,
            },
            _ => break,
        }
    }
    Some(out)
}

/// Bytes of the access unit that starts `b`.
pub fn unit_len(b: &[u8]) -> Option<usize> {
    Some(unit_parts(b)?.iter().map(|(h, _)| h.frame_bytes).sum())
}

/// Where each coded channel of a dependent substream goes: `(plane of the decoded frame, slot)`. Channels at
/// locations this player has no slot for (Lc/Rc, Cs, Ts, Lsd/Rsd, Lw/Rw, Vhl/Vhr, Vhc, Lts/Rts, LFE2) are left
/// out. `None` if the channel map does not match the channels the frame codes (§2.3.1.8).
pub fn dependent_slots(h: &Header) -> Option<Vec<(usize, usize)>> {
    let coded = h.full_channels() + usize::from(h.lfe);
    let mut out = Vec::new();
    let Some(map) = h.chanmap else {
        // Without a map the channels are those of `acmod` (§3.8.2): they replace the same ones of the
        // independent substream.
        let slots: &[usize] = match h.acmod {
            1 => &[SLOT_C],
            3 => &[SLOT_L, SLOT_C, SLOT_R],
            4 => &[SLOT_L, SLOT_R, SLOT_LS],
            5 => &[SLOT_L, SLOT_C, SLOT_R, SLOT_LS],
            6 => &[SLOT_L, SLOT_R, SLOT_LS, SLOT_RS],
            7 => &[SLOT_L, SLOT_C, SLOT_R, SLOT_LS, SLOT_RS],
            _ => &[SLOT_L, SLOT_R],
        };
        out.extend(slots.iter().copied().enumerate());
        if h.lfe {
            out.push((slots.len(), SLOT_LFE));
        }
        return Some(out);
    };
    // Table E2.5: bit 0 is the most significant bit. Single locations code one channel, pairs two (left first).
    let locations: [&[usize]; 16] = [
        &[SLOT_L],
        &[SLOT_C],
        &[SLOT_R],
        &[SLOT_LS],
        &[SLOT_RS],
        &[usize::MAX, usize::MAX], // Lc/Rc
        &[SLOT_LRS, SLOT_RRS],
        &[usize::MAX],             // Cs
        &[usize::MAX],             // Ts
        &[usize::MAX, usize::MAX], // Lsd/Rsd
        &[usize::MAX, usize::MAX], // Lw/Rw
        &[usize::MAX, usize::MAX], // Vhl/Vhr
        &[usize::MAX],             // Vhc
        &[usize::MAX, usize::MAX], // Lts/Rts
        &[usize::MAX],             // LFE2
        &[SLOT_LFE],
    ];
    let mut plane = 0usize;
    for (bit, slots) in locations.iter().enumerate() {
        if map & (0x8000 >> bit) == 0 {
            continue;
        }
        for &slot in *slots {
            if slot != usize::MAX {
                out.push((plane, slot));
            }
            plane += 1;
        }
    }
    (plane == coded).then_some(out)
}

/// The channels of the program whose access unit starts `b`, for the track: those of independent substream 0
/// (`acmod` and `lfeon`), or eight when a dependent substream adds the back pair (7.1).
pub fn unit_channels(b: &[u8]) -> Option<usize> {
    let parts = unit_parts(b)?;
    let (main, _) = parts.first()?;
    let back = parts.iter().skip(1).any(|(h, _)| {
        dependent_slots(h).is_some_and(|s| s.iter().any(|(_, slot)| matches!(*slot, SLOT_LRS | SLOT_RRS)))
    });
    Some(if back { 8 } else { main.full_channels() + usize::from(main.lfe) })
}
