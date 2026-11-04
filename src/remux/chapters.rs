//! Chapters of a video file (docs/specs/streaming.md §39): what the container says, made safe for
//! the seek bar and the chapter menu. Titles are untrusted text. A chapter named like an intro, a
//! recap or the credits is marked so the player can offer to skip it; that is a fixed list of words,
//! no audio or picture analysis.
#![forbid(unsafe_code)]

/// Chapters kept from one file.
pub const MAX_CHAPTERS: usize = 500;
/// Longest title kept, in characters.
pub const MAX_TITLE: usize = 120;
/// An intro or recap longer than this is a scene that happens to be called "Opening", not something
/// to skip.
pub const MAX_SKIP_MS: u64 = 5 * 60_000;
/// Credits are only offered in the last part of the film: this share (per mille) of the duration
/// must have passed when they begin.
pub const CREDITS_AFTER_PERMILLE: u64 = 600;

/// What a chapter is, when its title says so.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Skip {
    Intro,
    Recap,
    Credits,
}

impl Skip {
    pub fn name(self) -> &'static str {
        match self {
            Skip::Intro => "intro",
            Skip::Recap => "recap",
            Skip::Credits => "credits",
        }
    }
}

/// A chapter as a container states it: times in milliseconds of the file's own timeline.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Raw {
    pub start_ms: u64,
    pub end_ms: Option<u64>,
    pub title: String,
}

/// A chapter ready to show: on the playlist's timeline, never overlapping the next.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Chapter {
    pub start_ms: u64,
    pub end_ms: u64,
    pub title: String,
    pub skip: Option<Skip>,
}

/// Text from a file made fit to show: control, zero-width and direction-changing characters go,
/// runs of white space become one space, and it stops at [`MAX_TITLE`] characters.
pub fn clean_title(raw: &str) -> String {
    let mut out = String::new();
    let mut space = false;
    for c in raw.chars() {
        let hidden = c.is_control() && !c.is_whitespace()
            || matches!(c, '\u{200B}'..='\u{200F}' | '\u{202A}'..='\u{202E}' | '\u{2060}'..='\u{2069}' | '\u{FEFF}' | '\u{061C}');
        if hidden {
            continue;
        }
        if c.is_whitespace() {
            space = !out.is_empty();
            continue;
        }
        if space {
            out.push(' ');
            space = false;
        }
        out.push(c);
        if out.chars().count() >= MAX_TITLE {
            break;
        }
    }
    out
}

/// Whether `token` is `base` or `base` with one or two digits (`op`, `op2`, `ed1`).
fn numbered(token: &str, base: &str) -> bool {
    token.strip_prefix(base).is_some_and(|n| n.len() <= 2 && n.bytes().all(|b| b.is_ascii_digit()))
}

/// What a title says it is. Whole words only (`Introduction` is not an intro), in this order:
/// recap (`recap`, `previously`), intro (`intro`, `opening`, `op`, `op1`..), credits (`credits`,
/// `ending`, `outro`, `ed`, `ed1`..). "Opening credits" is an intro.
pub fn classify(title: &str) -> Option<Skip> {
    let lower = title.to_lowercase();
    let tokens: Vec<&str> = lower.split(|c: char| !c.is_alphanumeric()).filter(|t| !t.is_empty()).collect();
    let has = |words: &[&str]| tokens.iter().any(|t| words.contains(t));
    if has(&["recap", "previously"]) {
        Some(Skip::Recap)
    } else if has(&["intro", "opening"]) || tokens.iter().any(|t| numbered(t, "op")) {
        Some(Skip::Intro)
    } else if has(&["credits", "ending", "outro"]) || tokens.iter().any(|t| numbered(t, "ed")) {
        Some(Skip::Credits)
    } else {
        None
    }
}

/// Sorts, cleans and bounds what a container gave. `duration_ms` is the film's length (0: unknown);
/// `offset_ms` moves everything onto the playlist's timeline.
pub fn finish(mut raw: Vec<Raw>, duration_ms: u64, offset_ms: u64) -> Vec<Chapter> {
    raw.sort_by_key(|r| r.start_ms);
    raw.dedup_by_key(|r| r.start_ms);
    raw.retain(|r| duration_ms == 0 || r.start_ms < duration_ms);
    raw.truncate(MAX_CHAPTERS);
    let end_of_film =
        if duration_ms > 0 { duration_ms } else { raw.last().map_or(0, |r| r.start_ms.saturating_add(1)) };
    let mut out: Vec<Chapter> = Vec::with_capacity(raw.len());
    for (i, r) in raw.iter().enumerate() {
        let next = raw.get(i.saturating_add(1)).map_or(end_of_film, |n| n.start_ms);
        // A stated end is kept when it lies inside the gap to the next chapter.
        let end = r.end_ms.filter(|e| *e > r.start_ms && *e <= next).unwrap_or(next);
        if end <= r.start_ms {
            continue;
        }
        let title = match clean_title(&r.title) {
            t if t.is_empty() => format!("Chapter {}", i.saturating_add(1)),
            t => t,
        };
        let skip = classify(&title).filter(|s| match s {
            Skip::Intro | Skip::Recap => end.saturating_sub(r.start_ms) <= MAX_SKIP_MS,
            Skip::Credits => {
                duration_ms > 0
                    && u128::from(r.start_ms).saturating_mul(1000)
                        >= u128::from(duration_ms).saturating_mul(u128::from(CREDITS_AFTER_PERMILLE))
            }
        });
        out.push(Chapter {
            start_ms: r.start_ms.saturating_add(offset_ms),
            end_ms: end.saturating_add(offset_ms),
            title,
            skip,
        });
    }
    out
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::indexing_slicing)]
mod tests {
    use super::*;

    fn raw(start: u64, title: &str) -> Raw {
        Raw { start_ms: start, end_ms: None, title: title.into() }
    }

    #[test]
    fn titles_lose_control_and_direction_characters() {
        assert_eq!(clean_title("  Chap\u{202E}ter\u{0}  \u{200B}one\t two "), "Chapter one two");
        assert_eq!(clean_title("\u{FEFF}"), "");
        assert_eq!(clean_title(&"x".repeat(500)).chars().count(), MAX_TITLE);
    }

    #[test]
    fn the_skip_words_are_a_fixed_list_of_whole_words() {
        for (t, want) in [
            ("Intro", Some(Skip::Intro)),
            ("Opening", Some(Skip::Intro)),
            ("OP", Some(Skip::Intro)),
            ("OP2", Some(Skip::Intro)),
            ("Opening Credits", Some(Skip::Intro)),
            ("Recap", Some(Skip::Recap)),
            ("Previously on Show", Some(Skip::Recap)),
            ("End Credits", Some(Skip::Credits)),
            ("Ending", Some(Skip::Credits)),
            ("ED1", Some(Skip::Credits)),
            ("Outro", Some(Skip::Credits)),
            ("Introduction to the Law", None),
            ("Operation", None),
            ("Edward", None),
            ("Chapter 3", None),
            ("Hope", None),
        ] {
            assert_eq!(classify(t), want, "{t}");
        }
    }

    #[test]
    fn chapters_are_sorted_bounded_and_end_where_the_next_begins() {
        let min = 60_000;
        let list = finish(
            vec![
                raw(4 * min, "Main"),
                raw(0, "Recap"),
                raw(2 * min, "Opening"),
                raw(2 * min, "dupe"),
                raw(500 * min, "past the end"),
                raw(80 * min, "Credits"),
            ],
            90 * min,
            1000,
        );
        assert_eq!(list.len(), 4);
        assert_eq!(
            list[0],
            Chapter { start_ms: 1000, end_ms: 2 * min + 1000, title: "Recap".into(), skip: Some(Skip::Recap) }
        );
        assert_eq!(list[1].skip, Some(Skip::Intro));
        assert_eq!(list[1].end_ms, 4 * min + 1000);
        assert_eq!(list[2].skip, None);
        assert_eq!(list[3].end_ms, 90 * min + 1000);
        assert_eq!(list[3].skip, Some(Skip::Credits));
    }

    #[test]
    fn a_long_opening_or_early_credits_is_no_button() {
        let min = 60_000;
        let list = finish(vec![raw(0, "Opening Scene"), raw(30 * min, "Credits"), raw(40 * min, "Main")], 100 * min, 0);
        assert_eq!(list[0].skip, None, "thirty minutes is a scene, not an intro");
        assert_eq!(list[1].skip, None, "credits in the first part of the film");
    }

    #[test]
    fn empty_titles_get_numbers_and_the_count_is_bounded() {
        let many: Vec<Raw> = (0..2000u64).map(|i| raw(i * 1000, "")).collect();
        let list = finish(many, 0, 0);
        assert_eq!(list.len(), MAX_CHAPTERS);
        assert_eq!(list[0].title, "Chapter 1");
        assert!(finish(Vec::new(), 10, 0).is_empty());
    }
}
