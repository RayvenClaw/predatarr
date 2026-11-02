//! Turns posted articles into a seekable file (docs/specs/streaming.md §7): the layout of a posted
//! file, random-access reads over it, and the combinators that join split files and the pieces of
//! archive volumes. Everything here parses data an uploader controls, so it forbids `unsafe` and the
//! constructs that panic on bad input.
#![forbid(unsafe_code)]
#![deny(clippy::unwrap_used, clippy::expect_used, clippy::indexing_slicing, clippy::arithmetic_side_effects)]

pub mod article_file;
pub mod contents;
pub mod crypt;
pub mod detect;
pub mod epub;
pub mod epubtext;
pub mod filters;
pub mod health;
pub mod layout;
pub mod lzma;
pub mod progress;
pub mod rar;
pub mod rarcrypt;
#[cfg(test)]
mod rarenc_tests;
pub mod rarlz;
pub mod rarppm;
pub mod read;
pub mod recall;
pub mod release;
pub mod seqread;
pub mod sevenz;
pub mod sevenzcrypt;
#[cfg(test)]
pub(crate) mod testkit;
pub mod zip;
