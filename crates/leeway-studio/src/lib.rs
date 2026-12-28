//! The video engine of Leeway's Studio workbench.
//!
//! Studio edits video with Cutlass's code, taken into `vendor/cutlass` from
//! <https://github.com/1mrnewton/cutlass> under MIT OR Apache-2.0. This crate
//! is Leeway's own layer over it: it makes, opens and saves edits ([`edit`]),
//! and runs Cutlass's agent tools on them ([`engine`]), which edit, undo, look
//! at a frame and export, drawing on the GPU or the CPU ([`render`]).

pub mod codecs;
pub mod continuity;
pub mod details;
pub mod edit;
pub mod engine;
pub mod fonts;
mod host;
pub mod panel;
pub mod preview;
pub mod render;
pub use leeway_providers::media;
pub mod speech;

pub use engine::{call, close, panel as panel_ask, Answer, Ask, Options, Reply};
pub use host::EXPORTS_RECORD;
pub use render::RenderOn;

use std::path::{Path, PathBuf};

use anyhow::{Context, Result};
use cutlass_encode::EncodeFactory;
use cutlass_eval::{NoFonts, ReaderFactory};
use cutlass_export::MovieSources;
use cutlass_model::{Draft, Micros};

/// The commit of Cutlass that `vendor/cutlass` holds.
pub const CUTLASS_COMMIT: &str = "c11b163";

/// Cutlass's version at that commit.
pub const CUTLASS_VERSION: &str = "0.8.0";

/// A media file's header, as the import needs it: `type=video duration=<us> width=<px> height=<px>
/// streams=video,audio`.
pub fn probe(path: &Path) -> Result<String> {
    use cutlass_agent::Media;
    let info = host::Probe.probe(&path.to_string_lossy()).map_err(|e| anyhow::anyhow!("{e}"))?;
    Ok(format!(
        "type={} duration={} width={} height={} streams={}",
        info.kind,
        info.duration_us,
        info.width,
        info.height,
        info.streams.join(",")
    ))
}

/// What a media file holds, read from its header without decoding it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Facts {
    /// `video`, `photo`, `gif`, `music` and the like: Cutlass's kind of material.
    pub kind: String,
    pub duration_us: i64,
    pub width: i32,
    pub height: i32,
    /// It carries sound: a recording, or a movie with a sound track.
    pub sound: bool,
    /// It carries a picture: a movie or a still.
    pub picture: bool,
}

/// What the media file at `path` holds.
pub fn facts(path: &Path) -> Result<Facts> {
    use cutlass_agent::Media;
    let info = host::Probe.probe(&path.to_string_lossy()).map_err(|e| anyhow::anyhow!("{e}"))?;
    let has = |s: &str| info.streams.iter().any(|x| x == s);
    Ok(Facts {
        sound: has("audio"),
        picture: has("video"),
        kind: info.kind,
        duration_us: info.duration_us,
        width: info.width,
        height: info.height,
    })
}

/// Movies being written now: the file, the edit's folder it is written from, and how far along it is (0 to 1).
pub fn exports_running() -> Vec<(PathBuf, PathBuf, f32)> {
    host::running().into_iter().collect()
}

/// The effects, filters, transitions and animations Studio ships that `query` finds, each as `<kind> <id> <name>`.
pub fn catalog_search(query: &str) -> Vec<String> {
    cutlass_editor::catalog_search(query)
}

/// Make a new, empty edit in a folder of its own under `root`, and answer
/// that folder. The edit is 1920×1080 at 30 frames a second, with one empty
/// main track.
pub fn create_edit(root: &Path) -> Result<PathBuf> {
    cutlass_store::create_project(root)
        .map_err(|error| anyhow::anyhow!("{error}"))
        .with_context(|| format!("making an edit under {}", root.display()))
}

/// Read the edit in `folder`, upgraded to the current format.
pub fn open_edit(folder: &Path) -> Result<Draft> {
    let opened = cutlass_store::open(folder)
        .map_err(|error| anyhow::anyhow!("{error}"))
        .with_context(|| format!("opening the edit in {}", folder.display()))?;
    Ok(opened.folder.draft)
}

/// The picture of `draft` at `time` in microseconds, drawn on the CPU at the
/// canvas size: its width, height and straight RGBA pixels. `root` is the
/// edit's folder, which relative media paths start from.
pub fn frame_rgba(draft: &Draft, root: &Path, time: i64) -> Result<(u32, u32, Vec<u8>)> {
    let readers = ReaderFactory::new();
    let encoders = EncodeFactory::new();
    let sources = MovieSources {
        draft,
        root: Some(root),
        readers: &readers,
        fonts: &NoFonts,
        renderer: None,
        encoders: &encoders,
    };
    cutlass_export::still_picture(&sources, Micros(time))
        .map_err(|error| anyhow::anyhow!("{error}"))
        .context("drawing the frame")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_new_edit_opens_and_draws_an_empty_frame() {
        let dir = tempfile::tempdir().unwrap();
        let folder = create_edit(dir.path()).unwrap();
        assert!(folder.starts_with(dir.path()));

        let draft = open_edit(&folder).unwrap();
        assert_eq!(draft.duration, Micros(0));

        let (width, height, rgba) = frame_rgba(&draft, &folder, 0).unwrap();
        assert_eq!((width, height), (1920, 1080));
        assert_eq!(rgba.len(), 1920 * 1080 * 4);
    }
}
