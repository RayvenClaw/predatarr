//! What this build is: the release version and the commit it was built from.
//!
//! The image build passes `PREDATARR_VERSION` (the tag without its `v`) and `PREDATARR_COMMIT` to
//! `cargo build`; `option_env!` reads them at compile time (cargo tracks the variables, so changing one
//! rebuilds), so there is no `build.rs` and no file to keep in step. A build without them (a
//! developer's `cargo build`, the tests) reports the version in `Cargo.toml`.

const fn nonempty(value: Option<&'static str>) -> Option<&'static str> {
    match value {
        Some(v) if !v.is_empty() => Some(v),
        _ => None,
    }
}

/// The version to show: `PREDATARR_VERSION` at build time, else the crate's version.
pub const VERSION: &str = match nonempty(option_env!("PREDATARR_VERSION")) {
    Some(v) => v,
    None => env!("CARGO_PKG_VERSION"),
};

/// Built from a release's tag; any other build has only the version in `Cargo.toml`.
pub const RELEASED: bool = nonempty(option_env!("PREDATARR_VERSION")).is_some();

/// The commit the image was built from, when the build said.
pub const COMMIT: Option<&str> = nonempty(option_env!("PREDATARR_COMMIT"));

/// The commit shortened to 12 characters, for display.
pub fn short_commit() -> Option<&'static str> {
    COMMIT.map(|c| c.get(..12).unwrap_or(c))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_empty_build_argument_counts_as_none() {
        assert_eq!(nonempty(None), None);
        assert_eq!(nonempty(Some("")), None);
        assert_eq!(nonempty(Some("4.9.0")), Some("4.9.0"));
    }

    #[test]
    fn a_plain_build_reports_the_crate_version() {
        if option_env!("PREDATARR_VERSION").is_none() {
            assert_eq!(VERSION, env!("CARGO_PKG_VERSION"));
        }
        assert!(!VERSION.is_empty());
    }
}
