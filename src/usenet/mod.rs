//! Usenet access for streaming (docs/specs/streaming.md §2.1): NZB parsing, yEnc decoding and the
//! NNTP client. The protocol and format code is pure (byte slices in, values out) so it can be
//! tested and fuzzed without a network.
//!
//! Everything here reads data from the network or from an indexer, so the module forbids `unsafe`
//! and the constructs that panic on bad input.
#![forbid(unsafe_code)]
#![deny(clippy::unwrap_used, clippy::expect_used, clippy::indexing_slicing, clippy::arithmetic_side_effects)]

pub mod cache;
pub mod client;
pub mod connect;
pub mod crc32;
pub mod dialer;
pub mod fetch;
#[doc(hidden)]
pub mod mock;
pub mod nntp;
pub mod nzb;
pub mod pool;
pub mod provider;
pub mod quota;
pub mod throttle;
pub mod yenc;
