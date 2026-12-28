//! Local temporal anchors for generation. These are the selected raw clip frames, not an edit
//! composite that may include a transition, caption, overlay or the shot being replaced.

use cutlass_engine::{frames_of, map_timeline, segment_plan_in, ReaderFactory};
use cutlass_model::{Draft, FrameRate, MaterialRef, MetaType, Micros, Segment, TimeRange, TrackAttribute};
use serde::Serialize;
use std::path::{Path, PathBuf};

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Mode {
    /// A new shot following an explicitly identified prior clip.
    Initial { previous_clip: String },
    /// A replacement between the immediate preceding and following clips on the target's main lane.
    Repair { target_clip: String },
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Anchor {
    pub clip: String,
    pub material: String,
    pub source_path: PathBuf,
    pub timeline_us: i64,
    pub source_us: i64,
    pub width: u32,
    pub height: u32,
    /// The generated reference image, written to a new file by the workbench rather than exposed as JSON bytes.
    #[serde(skip)]
    pub jpeg: Vec<u8>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Anchors {
    pub revision: u64,
    pub start: Option<Anchor>,
    pub end: Option<Anchor>,
}

fn ordered_lane<'a>(draft: &'a Draft, id: &str) -> Result<(Vec<&'a Segment>, usize), String> {
    // Do not accidentally take an overlay or a duplicate ID. Ambiguous overlapping main clips
    // have no single neighboring seam, so the agent can explicitly export a desired frame instead.
    let mut matches = draft.tracks.iter().filter(|track| track.segments.iter().any(|s| s.id.as_str() == id));
    let lane = matches.next().ok_or_else(|| format!("no clip {id:?} in this edit"))?;
    if matches.next().is_some() || lane.segments.iter().filter(|s| s.id.as_str() == id).count() != 1 {
        return Err(format!("clip {id:?} is ambiguous"));
    }
    if !lane.is_main() {
        return Err(
            "continuity anchors require a clip on a main picture lane; export a specific frame for an overlay".into()
        );
    }
    if lane.attribute.contains(TrackAttribute::HIDE) {
        return Err("the main picture lane is hidden; choose a visible reference".into());
    }
    if lane.segments_overlap().map_err(|e| format!("invalid main lane range: {e:?}"))? {
        return Err("main lane has overlapping clips; choose explicit reference frames instead".into());
    }
    let mut clips: Vec<_> = lane.segments.iter().collect();
    clips.sort_by_key(|s| s.target.start);
    let at = clips.iter().position(|s| s.id.as_str() == id).ok_or("clip no longer exists")?;
    Ok((clips, at))
}

/// First/last frame start actually sampled by export's edit grid, inside the half-open clip range.
/// Compute the boundary in constant space, rather than building a list of every frame of a long clip.
fn boundary_time(rate: FrameRate, range: &TimeRange, last: bool) -> Result<Micros, String> {
    let end = range
        .start
        .0
        .checked_add(range.duration.0)
        .filter(|end| *end > range.start.0)
        .ok_or("invalid clip duration")?;
    let mut index = rate.frame_index(if last { Micros(end - 1) } else { range.start }).ok_or("invalid clip frame")?;
    if !last && rate.frame_start(index).ok_or("invalid initial frame")?.0 < range.start.0 {
        index = index.checked_add(1).ok_or("invalid initial frame")?;
    }
    if rate.contains_frame(range, index) != Ok(true) {
        return Err("clip contains no edit-frame starts; export an explicit reference frame".into());
    }
    rate.frame_start(index).ok_or_else(|| "invalid boundary frame".into())
}

fn read(draft: &Draft, root: &Path, readers: &ReaderFactory, clip: &Segment, last: bool) -> Result<Anchor, String> {
    let fail = |e: &dyn std::fmt::Display| format!("clip {}: {e}", clip.id.as_str());
    if !clip.visible {
        return Err(format!("clip {} is hidden; choose a visible reference", clip.id.as_str()));
    }
    if draft.tracks.iter().flat_map(|t| &t.segments).filter(|s| s.id == clip.id).count() != 1 {
        return Err(format!("neighboring clip {} has an ambiguous id", clip.id.as_str()));
    }
    let Some(MaterialRef::Video(material)) = draft.materials.get(clip.material_id.as_str()) else {
        return Err(format!("clip {} is not a picture file", clip.id.as_str()));
    };
    let still = material.kind == MetaType::Photo.as_str() || material.kind == MetaType::Image.as_str();
    if !still && (material.kind != MetaType::Video.as_str() || clip.is_loop) {
        return Err(format!(
            "clip {} is not an ordinary non-looping movie or still; export a specific reference frame",
            clip.id.as_str()
        ));
    }
    let timeline = boundary_time(draft.frame_rate().ok_or("invalid edit frame rate")?, &clip.target, last)?;
    let plan = segment_plan_in(draft, &clip.id, Some(root)).map_err(|e| fail(&e))?;
    let source = if still {
        Micros(0)
    } else {
        map_timeline(&plan.map, timeline)
            .map_err(|e| format!("clip {}: source mapping failed ({e:?})", clip.id.as_str()))?
    };
    // Refuse an out-of-date trim against a shorter replacement file instead of relying on
    // frames_of's documented past-end clamping. Record the real mapped source timestamp.
    let media = readers.open(&plan.path).map_err(|e| fail(&e))?;
    if still && media.info().duration.is_some() {
        return Err(format!(
            "clip {} contains timed still-image animation; export a specific reference frame",
            clip.id.as_str()
        ));
    }
    if !still {
        let duration = media
            .info()
            .duration
            .ok_or_else(|| format!("clip {} has no verified source duration", clip.id.as_str()))?;
        if source.0 >= duration.0 {
            return Err(format!("clip {} refers past the source file's end", clip.id.as_str()));
        }
    }
    let pictures = frames_of(readers, &plan.path, &[source], 1080).map_err(|e| fail(&e))?;
    if !media.unchanged() {
        return Err(format!("clip {}'s source changed during extraction; retry", clip.id.as_str()));
    }
    let picture = pictures.first().ok_or("reference decoder returned no picture")?;
    let jpeg = cutlass_export::picture_jpeg(picture).map_err(|e| fail(&e))?;
    Ok(Anchor {
        clip: clip.id.as_str().into(),
        material: clip.material_id.as_str().into(),
        source_path: media.opened().to_path_buf(),
        timeline_us: timeline.0,
        source_us: source.0,
        width: picture.width,
        height: picture.height,
        jpeg,
    })
}

/// Derive neighbors from one current draft snapshot. A repair never uses the replaced shot itself.
/// At the start/end of an edit only the existing neighbor is returned; an isolated clip has no neighbors.
pub(crate) fn extract(
    draft: &Draft,
    revision: u64,
    root: &Path,
    readers: &ReaderFactory,
    mode: &Mode,
) -> Result<Anchors, String> {
    let (previous, next) = match mode {
        Mode::Initial { previous_clip } => {
            let (clips, at) = ordered_lane(draft, previous_clip)?;
            (Some(clips[at]), None)
        }
        Mode::Repair { target_clip } => {
            let (clips, at) = ordered_lane(draft, target_clip)?;
            (at.checked_sub(1).and_then(|i| clips.get(i)).copied(), clips.get(at + 1).copied())
        }
    };
    if previous.is_none() && next.is_none() {
        return Err("the repair target has no neighboring main-lane clips".into());
    }
    let start = previous.map(|c| read(draft, root, readers, c, true)).transpose()?;
    let end = next.map(|c| read(draft, root, readers, c, false)).transpose()?;
    Ok(Anchors { revision, start, end })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn boundary_samples_only_visible_edit_frame_starts() {
        let rate = FrameRate::FPS_30;
        let unsnapped = TimeRange::new(1_010_000, 90_000);
        assert_eq!(boundary_time(rate, &unsnapped, false), Ok(Micros(1_033_334)));
        assert_eq!(boundary_time(rate, &unsnapped, true), Ok(Micros(1_066_667)));
        let too_short = TimeRange::new(1_010_000, 5_000);
        assert!(boundary_time(rate, &too_short, false).is_err());
        assert!(boundary_time(rate, &too_short, true).is_err());
        let exact = TimeRange::new(0, 1_000_000);
        assert_eq!(boundary_time(rate, &exact, false), Ok(Micros(0)));
        assert_eq!(boundary_time(rate, &exact, true), Ok(Micros(966_667)));
    }
}
