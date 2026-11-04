//! The two code books ETSI TS 102 114 leaves out ("Due to its extensive size, this table is not included
//! here", in every version from 1.1.1 to 1.6.1): D.10.1, the 4096 vectors of ADPCM prediction coefficients,
//! and D.10.2, the 1024 vectors of high frequency VQ. Until a source that may be used fills them in, a frame
//! that needs one is refused with `DtsError::NeedsTable` and becomes silence (docs/specs/streaming.md §26).
//!
//! Filling them in is this file alone:
//! - `ADPCM`: entry `i` holds the four coefficients of VQ index `i` as printed, each the value times 2^13
//!   (D.10.1: the first entry's first element is 9928, 1.2119140625).
//! - `HIGH_FREQUENCY`: entry `i` holds the 32 subband samples of VQ index `i`, each the printed 8-bit
//!   integer, which the decoder divides by 2^4 (D.10.2: each 16-bit entry of the printed table is two
//!   such integers).

/// D.10.1, not yet available.
pub static ADPCM: Option<&[[i16; 4]; 4096]> = None;

/// D.10.2, not yet available.
pub static HIGH_FREQUENCY: Option<&[[i8; 32]; 1024]> = None;
