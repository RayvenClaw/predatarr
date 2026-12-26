//! The *arr's custom-format patterns (.NET regular expressions, case-insensitive) run with
//! fancy-regex (docs/specs/release-filter.md §6.4). .NET syntax with a clear Rust equivalent is
//! translated; a pattern that would compile with another meaning, or run into a fancy-regex
//! weakness, is refused: unknown is safe, a confident wrong answer is not.

use std::cell::Cell;
use std::sync::atomic::{AtomicBool, Ordering};

use fancy_regex::{Assertion, Expr, LookAround};

use crate::rules::Tri;

/// Longest pattern compiled; longer ones are unknown.
pub const MAX_PATTERN: usize = 1000;
const BACKTRACK_LIMIT: usize = 100_000;
const SIZE_LIMIT: usize = 1 << 20;

/// A pattern from the *arr, compiled with bounds. Disabled for good after it once runs into the
/// backtracking limit.
pub struct Pattern {
    re: fancy_regex::Regex,
    blown: AtomicBool,
}

impl Pattern {
    /// A custom format's pattern: in any case.
    pub fn compile(src: &str) -> Option<Self> {
        Self::compile_with(src, "i")
    }

    /// With the inline `modifiers` of both .NET and Rust: `i`, `m` and `s`.
    pub fn compile_with(src: &str, modifiers: &str) -> Option<Self> {
        if src.len() > MAX_PATTERN {
            return None;
        }
        let flags = if modifiers.is_empty() { String::new() } else { format!("(?{modifiers})") };
        let src = format!("{flags}{}", translate(src)?);
        let tree = Expr::parse_tree(&src).ok()?;
        if unsafe_lookbehind(&tree.expr, false) {
            return None;
        }
        let re = fancy_regex::RegexBuilder::new(&src)
            .backtrack_limit(BACKTRACK_LIMIT)
            .delegate_size_limit(SIZE_LIMIT)
            .delegate_dfa_size_limit(SIZE_LIMIT)
            .build()
            .ok()?;
        Some(Self { re, blown: AtomicBool::new(false) })
    }

    /// Whether `hay` matches. A pattern that runs out of steps stays off until the next rebuild, or
    /// it would cost that much on every release; not inside [`trial`].
    pub fn matches(&self, hay: &str) -> Tri {
        if self.blown.load(Ordering::Relaxed) {
            return Tri::Unknown;
        }
        match self.re.is_match(hay) {
            Ok(true) => Tri::Pass,
            Ok(false) => Tri::Fail,
            Err(_) => {
                if !TRIAL.get() {
                    self.blown.store(true, Ordering::Relaxed);
                }
                Tri::Unknown
            }
        }
    }

    pub fn blown(&self) -> bool {
        self.blown.load(Ordering::Relaxed)
    }
}

/// .NET syntax to Rust syntax, or `None` where predatarr does not know the meaning for sure:
/// - character-class subtraction `[a-z-[aeiou]]` becomes `[a-z--[aeiou]]`;
/// - inside a class, `[` and the Rust set operators `&&`, `~~`, `--` are literal in .NET: escaped;
/// - `{,n}` is a literal in .NET (Rust reads it as a repetition): escaped;
/// - .NET-only groups (balancing `(?<a-b>…)`, conditionals) are refused.
fn translate(src: &str) -> Option<String> {
    let chars: Vec<char> = src.chars().collect();
    let mut out = String::with_capacity(src.len() + 8);
    let mut depth = 0usize;
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        let next = chars.get(i + 1).copied();
        if c == '\\' {
            out.push(c);
            if let Some(n) = next {
                out.push(n);
            }
            i += 2;
            continue;
        }
        if depth == 0 {
            match c {
                '[' => {
                    depth = 1;
                    out.push('[');
                    i += 1;
                    // A leading `^` and a `]` right after the opening are part of the class.
                    if chars.get(i) == Some(&'^') {
                        out.push('^');
                        i += 1;
                    }
                    if chars.get(i) == Some(&']') {
                        out.push_str("\\]");
                        i += 1;
                    }
                    continue;
                }
                '{' if next == Some(',') => {
                    let close = chars[i..].iter().position(|&x| x == '}')? + i;
                    if !chars[i + 2..close].iter().all(char::is_ascii_digit) {
                        return None;
                    }
                    out.push_str("\\{,");
                    out.extend(&chars[i + 2..close]);
                    out.push_str("\\}");
                    i = close + 1;
                    continue;
                }
                '(' if next == Some('?') => {
                    // `(?(` is a conditional; `(?<name-other>` a balancing group.
                    if chars.get(i + 2) == Some(&'(') {
                        return None;
                    }
                    let lookbehind = matches!(chars.get(i + 3), Some('=' | '!'));
                    if !lookbehind && matches!(chars.get(i + 2), Some('<' | '\'')) {
                        let end = chars[i + 3..].iter().position(|&x| x == '>' || x == '\'').map(|p| p + i + 3);
                        if let Some(end) = end
                            && chars[i + 3..end].contains(&'-')
                        {
                            return None;
                        }
                    }
                }
                _ => {}
            }
            out.push(c);
            i += 1;
            continue;
        }
        match c {
            '-' if next == Some('[') => {
                // Subtraction runs to the end of the class: `[a-z-[aeiou]]`.
                out.push_str("--[");
                depth += 1;
                i += 2;
                if chars.get(i) == Some(&'^') {
                    out.push('^');
                    i += 1;
                }
                continue;
            }
            '[' => out.push_str("\\["),
            '&' | '~' | '-' if next == Some(c) => {
                out.push('\\');
                out.push(c);
                out.push('\\');
                out.push(c);
                i += 2;
                continue;
            }
            ']' => {
                depth -= 1;
                out.push(']');
            }
            _ => out.push(c),
        }
        i += 1;
    }
    (depth == 0).then_some(out)
}

/// fancy-regex 0.20 accepts lookbehinds of varying length, but gets some of them wrong: a word
/// boundary after the start of one (`(?<=\b(19|20)\d{2}\b.*)`) does not match where it should.
/// Such patterns are refused; a fixed-length lookbehind, or one with only a start anchor, is fine.
fn unsafe_lookbehind(e: &Expr, inside: bool) -> bool {
    if let Expr::LookAround(child, LookAround::LookBehind | LookAround::LookBehindNeg) = e
        && const_len(child).is_none()
    {
        return unsafe_lookbehind(child, true);
    }
    if inside
        && let Expr::Assertion(a) = e
        && !matches!(a, Assertion::StartText | Assertion::StartLine { .. } | Assertion::StartLineOniguruma { .. })
    {
        return true;
    }
    e.children_iter().any(|c| unsafe_lookbehind(c, inside))
}

fn const_len(e: &Expr) -> Option<usize> {
    match e {
        Expr::Empty | Expr::Assertion(_) | Expr::LookAround(..) => Some(0),
        Expr::Any { .. } | Expr::Delegate { .. } => Some(1),
        Expr::Literal { val, .. } => Some(val.chars().count()),
        Expr::Concat(v) => v.iter().map(const_len).sum(),
        Expr::Alt(v) => {
            let mut lens = v.iter().map(const_len);
            let first = lens.next()??;
            lens.all(|l| l == Some(first)).then_some(first)
        }
        Expr::Group(c) => const_len(c),
        Expr::Repeat { child, lo, hi, .. } if lo == hi => const_len(child)?.checked_mul(*lo),
        _ => None,
    }
}

thread_local! {
    static TRIAL: Cell<bool> = const { Cell::new(false) };
}

/// Runs `f` without letting a pattern switch itself off: for titles someone typed to try the filter,
/// which must not change how the filter judges real releases. The read-only AI key can send those.
pub fn trial<R>(f: impl FnOnce() -> R) -> R {
    struct End;
    impl Drop for End {
        fn drop(&mut self) {
            TRIAL.set(false);
        }
    }
    TRIAL.set(true);
    let _end = End;
    f()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_real_release_switches_a_pattern_off() {
        let p = Pattern::compile(r"^(a|aa)+\1$").unwrap();
        let hay = format!("{}b", "a".repeat(64));
        assert_eq!(trial(|| p.matches(&hay)), Tri::Unknown);
        assert!(!p.blown());
        assert_eq!(p.matches("aaaa"), Tri::Pass, "still in use");
        assert_eq!(p.matches(&hay), Tri::Unknown);
        assert!(p.blown());
    }

    fn m(p: &str, hay: &str) -> Option<Tri> {
        Pattern::compile(p).map(|p| p.matches(hay))
    }

    #[test]
    fn dotnet_syntax() {
        assert_eq!(translate("[a-z-[aeiou]]").as_deref(), Some("[a-z--[aeiou]]"));
        assert_eq!(m("^[a-z-[aeiou]]+$", "xyz"), Some(Tri::Pass));
        assert_eq!(m("^[a-z-[aeiou]]+$", "xaz"), Some(Tri::Fail));
        assert_eq!(m(r"^[\w-[\d]]+$", "abc"), Some(Tri::Pass));
        assert_eq!(m(r"^[\w-[\d]]+$", "a1c"), Some(Tri::Fail));
        // `{,3}` is literal in .NET
        assert_eq!(m("x{,3}", "x{,3}"), Some(Tri::Pass));
        assert_eq!(m("^x{,3}$", "xx"), Some(Tri::Fail));
        // `[` and `&&` in a class are literal in .NET
        assert_eq!(m("^[[a]+$", "[a["), Some(Tri::Pass));
        assert_eq!(m("^[a&&b]+$", "a&b"), Some(Tri::Pass));
        assert_eq!(m("^[]a]+$", "]a"), Some(Tri::Pass));
        // .NET-only groups
        assert!(Pattern::compile("(?(?=a)ab|cd)").is_none());
        assert!(Pattern::compile("(?<open-close>x)").is_none());
        assert_eq!(m("(?<name>ab)\\k<name>", "abab"), Some(Tri::Pass));
    }

    #[test]
    fn lookbehinds() {
        // fixed length, start anchors, and alternatives of one length run
        assert_eq!(m(r"(?<=\b[12]\d{3}\b).*\bproper\b", "Movie 1999 proper"), Some(Tri::Pass));
        assert_eq!(m(r"(?<=^|[\s.-])HDR", "Movie.HDR"), Some(Tri::Pass));
        assert_eq!(m(r"(?<!WEB[-_. ]?)\bDL\b", "WEB-DL"), Some(Tri::Fail));
        assert_eq!(m(r"(?<!WEB[-_. ]?)\bDL\b", "German.DL"), Some(Tri::Pass));
        // a word boundary inside a lookbehind of varying length: fancy-regex says no where .NET
        // says yes, so it is refused
        assert!(Pattern::compile(r"(?<=\b(19|20)\d{2}\b.*)\bproper\b").is_none());
        assert!(Pattern::compile(r"(?<=M\b.*)proper").is_none());
    }
}
