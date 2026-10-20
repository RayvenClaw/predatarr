//! Where titles come from besides the *arr (docs/specs/language-titles.md §5). Each source runs in
//! the background, writes its rows into the title store and never blocks a search.

pub mod imdb;
pub mod pass;
pub mod wikidata;
