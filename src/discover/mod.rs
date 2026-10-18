//! Upcoming-anime discovery: find announced shows on free metadata APIs,
//! filter them with discovery rules, map them to TheTVDB and add them to
//! Sonarr, or propose them for approval. See `docs/specs/anime-discovery.md`.

pub mod anilist;
pub mod arm;
pub mod fallback;
pub mod idlists;
pub mod mapping;
pub mod model;
pub mod net;
pub mod plan;
pub mod rules;
pub mod service;
pub mod settings;
pub mod sonarr;
pub mod window;

pub use service::{Control, Discovery, RunReport};
