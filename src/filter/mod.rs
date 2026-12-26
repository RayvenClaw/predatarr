//! Stage 5 of the indexer proxy: drop releases an instance would reject anyway
//! (docs/specs/release-filter.md). Every check answers yes, no or unknown, and only a sure "no"
//! removes a release.

pub mod diag;
pub mod facts;
pub mod formats;
pub mod judge;
pub mod language;
pub mod limits;
pub mod pattern;
pub mod quality;

pub mod service;
pub mod title;

pub use service::{Filter, changed, instance_changed, items_changed};

/// An *arr's version, `5.28.0.10274` as its four numbers. Names are read as this version and every later
/// one reads them: an *arr may have been updated since predatarr last asked, but it never goes back.
/// Where it is not known (`None`), every supported version counts.
pub type Version = [u32; 4];

pub fn version(text: &str) -> Option<Version> {
    let numbers: Vec<u32> = text.split('.').map(str::parse).collect::<Result<_, _>>().ok()?;
    numbers.try_into().ok()
}

#[cfg(test)]
mod tests {
    use super::version;

    #[test]
    fn versions_compare_as_numbers() {
        assert_eq!(version("5.28.0.10274"), Some([5, 28, 0, 10274]));
        assert!(version("4.0.9.2244") < version("4.0.15.2941"));
        assert_eq!((version("5.28"), version("5.28.0.x"), version("")), (None, None, None));
    }
}
