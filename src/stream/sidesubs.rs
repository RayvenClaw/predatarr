//! Subtitle files that sit in the release beside the video (docs/specs/streaming.md §38): which of
//! the release's files are offered as extra tracks, and reading them. A failure only means the track
//! is not offered: a subtitle never stops a film.

use std::sync::Arc;
use std::time::Duration;

use crate::remux::subfile::{self, SideCue};
use crate::vfs::contents::{Class, Contents};

/// Tracks offered from the release at most.
pub const MAX_TRACKS: usize = 16;
/// Time one file may take to read.
const READ_LIMIT: Duration = Duration::from_secs(6);
/// Folder names the subtitles of a release usually sit in.
const FOLDERS: [&str; 4] = ["subs", "sub", "subtitles", "subtitle"];

/// A subtitle track that is not in the video file.
#[derive(Debug, Clone)]
pub struct SideTrack {
    /// ISO 639-2/T code, or `und`.
    pub language: String,
    /// What the viewer sees in the menu: the language, never the file name (which names the release).
    pub name: String,
    pub forced: bool,
    pub cues: Arc<Vec<SideCue>>,
}

impl SideTrack {
    pub fn new(language: &str, forced: bool, sdh: bool, cues: Vec<SideCue>) -> Self {
        let base = crate::lang::Lang::parse(language).map_or("Subtitles", |l| l.name());
        let mut name = base.to_owned();
        if forced {
            name.push_str(" (forced)");
        } else if sdh {
            name.push_str(" (SDH)");
        }
        name.push_str(" (file)");
        SideTrack { language: language.to_owned(), name, forced, cues: Arc::new(cues) }
    }
}

fn dir(path: &str) -> &str {
    path.rsplit_once('/').map_or("", |(d, _)| d)
}

fn file_stem(path: &str) -> &str {
    let file = path.rsplit('/').next().unwrap_or(path);
    file.rsplit_once('.').map_or(file, |(s, _)| s)
}

/// Whether the subtitle file `sub` belongs to the video `video`: in the video's folder, or in a
/// `Subs`-like folder inside it (at any depth: `Subs/Show.S01E01/2_English.srt`).
fn sits_with(sub: &str, video: &str) -> bool {
    let (sd, vd) = (dir(sub), dir(video));
    if sd == vd {
        return true;
    }
    let parts: Vec<&str> = sd.split('/').collect();
    (0..parts.len()).any(|i| {
        parts.get(i).is_some_and(|p| FOLDERS.contains(&p.to_ascii_lowercase().as_str()))
            && parts.get(..i).map(|head| head.join("/")).as_deref() == Some(vd)
    })
}

/// The entries of `contents` offered as tracks for the video called `video`. With several videos in
/// the release (a season pack) a file must carry the video's name in its path.
pub fn candidates(contents: &Contents, video: &str) -> Vec<usize> {
    let videos = contents.entries.iter().filter(|e| e.class == Class::Video).count();
    let stem = file_stem(video).to_lowercase();
    contents
        .entries
        .iter()
        .enumerate()
        .filter(|(_, e)| e.class != Class::Video && e.size > 0 && e.size <= subfile::MAX_FILE)
        .filter(|(_, e)| subfile::format_of_name(&e.name).is_some())
        .filter(|(_, e)| sits_with(&e.name, video))
        .filter(|(_, e)| videos <= 1 || (!stem.is_empty() && e.name.to_lowercase().contains(&stem)))
        .map(|(i, _)| i)
        .take(MAX_TRACKS)
        .collect()
}

/// Reads and parses the subtitle files of the release that go with `video`. Files that cannot be
/// read, are not subtitles or hold no cue are left out.
pub async fn collect(contents: &Contents, video: &str) -> Vec<SideTrack> {
    let stem = file_stem(video).to_owned();
    let mut out = Vec::new();
    for id in candidates(contents, video) {
        let Some(entry) = contents.get(id) else { continue };
        let Some(format) = subfile::format_of_name(&entry.name) else { continue };
        let Ok(len) = usize::try_from(entry.size) else { continue };
        let name = entry.name.clone();
        let read = async {
            let opened = contents.open(id).await.ok()?;
            let mut buf = vec![0u8; len];
            let got = opened.reader.read_at(0, &mut buf).await.ok()?;
            buf.truncate(got);
            Some(buf)
        };
        let Ok(Some(bytes)) = tokio::time::timeout(READ_LIMIT, read).await else { continue };
        let Ok(cues) = subfile::parse(&bytes, format) else { continue };
        let g = subfile::guess(&name, Some(&stem));
        out.push(SideTrack::new(&g.language, g.forced, g.sdh, cues));
    }
    out
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::indexing_slicing)]
mod tests {
    use super::*;

    #[test]
    fn a_file_belongs_to_the_folder_of_its_video_or_its_subs_folder() {
        assert!(sits_with("a.srt", "a.mkv"));
        assert!(sits_with("Subs/2_English.srt", "a.mkv"));
        assert!(sits_with("Subs/a.S01E01/2_English.srt", "a.mkv"));
        assert!(sits_with("R/Subtitles/x.srt", "R/a.mkv"));
        assert!(sits_with("R/x.srt", "R/a.mkv"));
        assert!(!sits_with("Other/x.srt", "R/a.mkv"));
        assert!(!sits_with("Subs/x.srt", "R/a.mkv"), "a Subs folder of another folder");
        assert!(!sits_with("Extras/Stuff/x.srt", "a.mkv"));
    }

    #[test]
    fn names_show_the_language_never_the_file() {
        let t = SideTrack::new("deu", true, false, Vec::new());
        assert_eq!(t.name, "German (forced) (file)");
        assert_eq!(SideTrack::new("und", false, false, Vec::new()).name, "Subtitles (file)");
        assert_eq!(SideTrack::new("eng", false, true, Vec::new()).name, "English (SDH) (file)");
    }
}
