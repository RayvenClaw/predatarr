//! Upcoming-anime discovery: find announced shows and films on free metadata
//! APIs, filter them with discovery rules, map shows to TheTVDB for Sonarr and
//! films to TMDB for Radarr, and add them or propose them for approval. See
//! `docs/specs/anime-discovery.md`.

pub mod anilist;
pub mod arm;
pub mod fallback;
pub mod idlists;
pub mod mapping;
pub mod model;
pub mod net;
pub mod plan;
pub mod radarr;
pub mod rules;
pub mod service;
pub mod settings;
pub mod sonarr;
pub mod tvmaze;
pub mod wikidata;
pub mod window;

pub use service::{Control, Discovery, RunReport};
