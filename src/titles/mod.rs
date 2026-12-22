//! Local language titles (docs/specs/language-titles.md): German titles and aliases of the
//! library, a release matcher and the proxy hooks that use them. No third-party title service.

pub mod belongs;
pub mod film;
pub mod index;
pub mod lang;
pub mod library;
pub mod normalize;
pub mod plan;
pub mod service;
pub mod sources;

pub use service::{Titles, changed};
