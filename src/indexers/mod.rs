//! The indexer proxy (docs/specs/indexer-proxy.md): Newznab/Torznab queries from the *arr are
//! validated, answered from a cache or fetched from the real indexer, and re-emitted.

pub mod audio;
pub mod combine;
pub mod complete;
pub mod elsewhere;
pub mod multi;
pub mod overlap;
pub mod params;
pub mod purge;
pub mod relinfo;
pub mod service;
pub mod stats;
pub mod sync;
pub mod syncer;
pub mod upstream;
pub mod xml;

pub use service::{Indexers, Origin, ProxyError};
