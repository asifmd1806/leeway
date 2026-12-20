//! What Studio's Edit panel reads and changes: an edit's lanes and clips to draw, a frame at a time, its sound over a
//! stretch, and the person's timeline changes. Changes go through the same `draft.apply`, `draft.undo` and
//! `draft.redo` the agent calls, so the panel and the chat share one undo history.

use std::path::Path;

use cutlass_model::{Draft, MaterialRef, Micros, Segment, SegmentId, TrackAttribute, TrackType};
use cutlass_session::{Request, TrimEdge};
use serde::Deserialize;
use serde_json::{json, Value};

/// A change the person made in the panel. Each is one undo step, refused when the edit moved past `revision`.
#[derive(Clone, Debug, Deserialize, PartialEq)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Change {
    /// Move clips, each keeping its length, to a lane (its own or another of the same kind) and a start.
    Move {
        moves: Vec<Moved>,
    },
    /// Move one edge of a clip to `time`.
    Trim {
        clip: String,
        edge: Edge,
        time: i64,
    },
    /// Slide a clip's media under it by `by` microseconds of the timeline: the clip keeps its place and length.
    Slip {
        clip: String,
        by: i64,
    },
    /// Cut clips in two at `at`; a clip the time isn't on is left alone.
    Split {
        clips: Vec<String>,
        at: i64,
    },
    /// Take clips off the timeline; with `ripple`, the clips after them on their lanes move up to close the gap.
    Delete {
        clips: Vec<String>,
        #[serde(default)]
        ripple: bool,
    },
    /// Turn clips off (not drawn or heard) or on again.
    Enable {
        clips: Vec<String>,
        on: bool,
    },
    /// Put a whole media file in the edit. With `at`, it starts there: on `lane` when that lane is of its kind and
    /// free for its length, else on the first such lane that is, else on a new lane. Without, at the end of its lane:
    /// footage and pictures after the main lane's last clip, sound after the last clip of the first sound lane (a new
    /// one when there is none).
    Add {
        path: String,
        #[serde(default)]
        at: Option<i64>,
        #[serde(default)]
        lane: Option<String>,
    },
    /// Put the transition `name` (an id from [`transitions`]) on the cut after `clip`, a main-lane clip, in place of
    /// the one there; it is shortened to fit the two clips.
    Transition {
        clip: String,
        name: String,
    },
    /// Make the transition on the cut after `clip` last `duration` microseconds, held to what the two clips allow.
    TransitionLength {
        clip: String,
        duration: i64,
    },
    /// Take the transition off the cut after `clip`.
    RemoveTransition {
        clip: String,
    },
    /// Put a title saying `text` at `at`, on the first title lane free there, else a new one.
    Title {
        text: String,
        at: i64,
    },
    Undo,
    Redo,
}

#[derive(Clone, Debug, Deserialize, PartialEq)]
pub struct Moved {
    pub clip: String,
    pub lane: String,
    pub start: i64,
}

#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Edge {
    Start,
    End,
}

/// The tool and argument text a change runs as, on the draft it was made on.
pub(crate) fn tool_call(draft: &Draft, revision: u64, change: &Change) -> Result<(&'static str, String), String> {
    let requests: Vec<Request> = match change {
        Change::Undo => return Ok(("draft.undo", revision.to_string())),
        Change::Redo => return Ok(("draft.redo", revision.to_string())),
        Change::Move { moves } => moves
            .iter()
            .map(|m| Request::Move {
                segment_id: SegmentId::from(m.clip.as_str()),
                track_id: m.lane.as_str().into(),
                start: Micros(m.start.max(0)),
            })
            .collect(),
        Change::Trim { clip, edge, time } => vec![Request::Trim {
            segment_id: SegmentId::from(clip.as_str()),
            edge: match edge {
                Edge::Start => TrimEdge::Start,
                Edge::End => TrimEdge::End,
            },
            time: Micros(*time),
        }],
        Change::Slip { clip, by } => {
            let id = SegmentId::from(clip.as_str());
            let window = cutlass_editor::slip_window(draft, &id).ok_or("only a clip of video or sound can slip")?;
            let source_start = window.start_after(*by as f64).ok_or("the clip can't slip that far")?;
            vec![Request::Slip { segment_id: id, source_start }]
        }
        Change::Split { clips, at } => {
            let mut ids = cutlass_editor::FreshIds::new(draft, 0);
            clips
                .iter()
                .filter_map(|c| find(draft, c))
                .filter(|s| s.target.start.0 < *at && *at < s.target.end().0)
                .map(|s| Request::Split {
                    segment_id: s.id.clone(),
                    at: Micros(*at),
                    right_id: SegmentId::from(ids.make(s.id.as_str()).as_str()),
                })
                .collect()
        }
        Change::Delete { clips, ripple } => {
            let ids: Vec<SegmentId> = clips.iter().map(|c| SegmentId::from(c.as_str())).collect();
            if *ripple {
                cutlass_editor::ripple_delete(draft, &ids)
            } else {
                ids.into_iter()
                    .filter(|id| find(draft, id.as_str()).is_some())
                    .map(|segment_id| Request::Remove { segment_id })
                    .collect()
            }
        }
        Change::Enable { clips, on } => {
            clips.iter().map(|c| Request::SetActive { segment_id: SegmentId::from(c.as_str()), active: *on }).collect()
        }
        Change::Add { path, at, lane } => return add(draft, revision, Path::new(path), *at, lane.as_deref()),
        Change::Transition { clip, name } => {
            let offer = cutlass_editor::transition_offers()
                .into_iter()
                .find(|o| o.id == name)
                .ok_or_else(|| format!("there is no transition {name}"))?;
            let material = cutlass_model::MaterialId::new(cutlass_editor::FreshIds::new(draft, 0).make("transition"));
            let request = cutlass_editor::transition_on_cut(draft, offer, &SegmentId::from(clip.as_str()), material)
                .map_err(|miss| transition_miss(miss).to_string())?;
            vec![request]
        }
        Change::TransitionLength { clip, duration } => {
            let id = SegmentId::from(clip.as_str());
            if cutlass_editor::transition_limits(draft, &id).is_none() {
                return Err("there's no transition on that cut".into());
            }
            cutlass_editor::transition_length_request(draft, &id, Micros(*duration)).into_iter().collect()
        }
        Change::RemoveTransition { clip } => {
            if !cutlass_editor::transition_bars(draft).iter().any(|b| b.segment_id.as_str() == clip) {
                return Err("there's no transition on that cut".into());
            }
            vec![Request::RemoveTransition { segment_id: SegmentId::from(clip.as_str()) }]
        }
        Change::Title { text, at } => {
            let words = text.trim();
            if words.is_empty() {
                return Err("a title needs words".into());
            }
            let at = Micros((*at).max(0));
            let length = cutlass_editor::TITLE_LENGTH;
            let mut ids = cutlass_editor::FreshIds::new(draft, 0);
            let lane = cutlass_editor::free_row(draft, TrackType::Text, at, length)
                .unwrap_or_else(|| ids.make("titles").as_str().into());
            let segment = ids.make("title");
            vec![Request::AddText {
                track_id: lane,
                segment_id: SegmentId::from(segment.as_str()),
                material_id: cutlass_model::MaterialId::new(format!("{segment}-text")),
                start: at,
                duration: length,
                content: words.to_owned(),
                face: TITLE_FACE.to_owned(),
            }]
        }
    };
    if requests.is_empty() {
        return Err(match change {
            Change::Split { .. } => "the playhead isn't on a selected clip".into(),
            Change::TransitionLength { .. } => "the transition is that long already".into(),
            _ => "nothing to change".into(),
        });
    }
    let requests = serde_json::to_value(&requests).map_err(|e| e.to_string())?;
    Ok(("draft.apply", json!({"expected_revision": revision, "requests": requests}).to_string()))
}

/// How long a still lasts when it is added.
const STILL: i64 = 5_000_000;

/// The face a title from the panel is set in: one that comes with Cutlass, so it is there on every computer.
const TITLE_FACE: &str = "Inter[opsz,wght].ttf";

/// The transitions the panel offers: `{id, name, group}`, in the order Cutlass's shelf shows them.
pub fn transitions() -> Vec<Value> {
    cutlass_editor::transition_offers()
        .into_iter()
        .map(|o| json!({"id": o.id, "name": o.name, "group": o.category}))
        .collect()
}

/// Why a transition can't go on a cut, in a few words.
fn transition_miss(miss: cutlass_editor::TransitionMiss) -> &'static str {
    use cutlass_editor::TransitionMiss as M;
    match miss {
        M::NotMain => "transitions go between clips on the main lane",
        M::Locked => "the main lane is locked",
        M::TooShort => "the clips are too short for a transition",
        _ => "that clip has no clip right after it",
    }
}

/// The requests that bring `path` into the edit, unless it is in already, and put it at `at` (see [`Change::Add`])
/// or at the end of its lane.
fn add(
    draft: &Draft,
    revision: u64,
    path: &Path,
    start: Option<i64>,
    lane: Option<&str>,
) -> Result<(&'static str, String), String> {
    let facts = crate::facts(path).map_err(|e| format!("{e:#}"))?;
    let at = path.to_string_lossy().to_string();
    let sound_only = !facts.picture;
    let known = if sound_only {
        draft.materials.audios.iter().find(|m| m.path == at).map(|m| m.id.as_str().to_owned())
    } else {
        draft.materials.videos.iter().find(|m| m.path == at).map(|m| m.id.as_str().to_owned())
    };
    let still = facts.picture && facts.duration_us <= 0;
    let length = if still { STILL } else { facts.duration_us };
    if length <= 0 {
        return Err(format!("{} has no length to add", path.display()));
    }
    let mut requests: Vec<Value> = Vec::new();
    let material = match known {
        Some(id) => id,
        None => {
            let stem = path.file_stem().map(|s| s.to_string_lossy().to_string()).unwrap_or_else(|| "media".into());
            let taken = |id: &str| {
                draft.materials.videos.iter().any(|m| m.id.as_str() == id)
                    || draft.materials.audios.iter().any(|m| m.id.as_str() == id)
            };
            let base =
                format!("m-{}", stem.chars().filter(|c| c.is_ascii_alphanumeric() || *c == '-').collect::<String>());
            let id = (1..)
                .map(|n| if n == 1 { base.clone() } else { format!("{base}-{n}") })
                .find(|id| !taken(id))
                .unwrap_or(base);
            let medium = if sound_only {
                json!({"audio": {"id": id, "type": "music", "path": at}})
            } else {
                json!({"video": {"id": id, "type": if still { "photo" } else { facts.kind.as_str() }, "path": at}})
            };
            requests.push(json!({"op": "import", "medium": medium}));
            id
        }
    };
    let kind = if sound_only { TrackType::Audio } else { TrackType::Video };
    let place = match start {
        None => cutlass_editor::append_placement(draft, kind.clone()),
        Some(start) => {
            let at = Micros(start.max(0));
            let fits = |id: &str| {
                draft.tracks.iter().any(|t| {
                    t.id.as_str() == id
                        && t.kind == kind
                        && !t.attribute.contains(TrackAttribute::LOCK)
                        && t.segments.iter().all(|s| s.target.end().0 <= at.0 || s.target.start.0 >= at.0 + length)
                })
            };
            let lane = match lane.filter(|id| fits(id)) {
                Some(id) => cutlass_editor::AppendLane::Track(id.into()),
                None => cutlass_editor::free_row(draft, kind.clone(), at, Micros(length))
                    .map_or(cutlass_editor::AppendLane::New(kind.clone()), cutlass_editor::AppendLane::Track),
            };
            cutlass_editor::Append { lane, start: at }
        }
    };
    let (lane, new_lane) = match place.lane {
        cutlass_editor::AppendLane::Track(id) => (id, None),
        cutlass_editor::AppendLane::New(k) => {
            let base = if sound_only { "sound" } else { "video" };
            let id = (1..)
                .map(|n| format!("{base}-{n}"))
                .find(|id| !draft.tracks.iter().any(|t| t.id.as_str() == id))
                .unwrap_or_else(|| base.into());
            (id.as_str().into(), Some(k))
        }
    };
    let mut ids = cutlass_editor::FreshIds::new(draft, 0);
    let segment = SegmentId::from(ids.make(&material).as_str());
    let place = cutlass_editor::MediaPlace {
        track_id: lane,
        segment_id: segment,
        material_id: material,
        start: place.start,
        duration: Micros(length),
        new_lane,
    };
    let placed =
        serde_json::to_value(cutlass_editor::media_requests(draft, &place, false)).map_err(|e| e.to_string())?;
    requests.extend(placed.as_array().cloned().unwrap_or_default());
    Ok(("draft.apply", json!({"expected_revision": revision, "requests": requests}).to_string()))
}

fn find<'a>(draft: &'a Draft, id: &str) -> Option<&'a Segment> {
    draft.tracks.iter().flat_map(|t| &t.segments).find(|s| s.id.as_str() == id)
}

/// The edit as the panel draws it: its size and length, and its lanes top to bottom with their clips.
pub(crate) fn state(draft: &Draft, revision: u64, can_undo: bool, can_redo: bool) -> Value {
    let mut riding = cutlass_editor::effects_by_clip(draft);
    let lanes: Vec<Value> = cutlass_editor::lanes_for(draft, false)
        .into_iter()
        .filter_map(|lane| {
            let track = draft.tracks.get(lane.track_index)?;
            let clips: Vec<Value> = track
                .segments
                .iter()
                .filter(|s| !cutlass_editor::rides_on_clip(draft, s))
                .map(|s| {
                    let effects: Vec<String> = riding.remove(&s.id).unwrap_or_default().into_iter().map(|e| e.name).collect();
                    json!({
                        "id": s.id.as_str(),
                        "name": clip_name(draft, s),
                        "start": s.target.start.0,
                        "duration": s.target.duration.0,
                        "on": s.visible,
                        "slips": cutlass_editor::slip_window(draft, &s.id).is_some(),
                        "effects": effects,
                    })
                })
                .collect();
            let bit = |b| track.attribute.contains(b);
            Some(json!({
                "id": track.id.as_str(),
                "kind": kind_name(&lane.kind),
                "main": lane.main,
                "name": if track.is_default_name || track.name.is_empty() { Value::Null } else { track.name.clone().into() },
                "muted": bit(TrackAttribute::MUTE) || bit(TrackAttribute::MUTE_BY_SOLO),
                "hidden": bit(TrackAttribute::HIDE),
                "locked": bit(TrackAttribute::LOCK),
                "clips": clips,
            }))
        })
        .collect();
    let transitions: Vec<Value> = cutlass_editor::transition_bars(draft)
        .into_iter()
        .map(|b| json!({"clip": b.segment_id.as_str(), "lane": b.track_id.as_str(), "name": b.name, "start": b.start.0, "end": b.end.0}))
        .collect();
    let mut end = draft.duration.0;
    for s in draft.tracks.iter().flat_map(|t| &t.segments) {
        end = end.max(s.target.end().0);
    }
    let canvas = &draft.canvas_config;
    json!({
        "revision": revision,
        "name": draft.name,
        "duration": end.max(0),
        "fps": draft.fps,
        "width": canvas.width,
        "height": canvas.height,
        "can_undo": can_undo,
        "can_redo": can_redo,
        "lanes": lanes,
        "transitions": transitions,
    })
}

/// A lane's kind as the panel names it.
fn kind_name(kind: &TrackType) -> &'static str {
    match kind {
        TrackType::Video | TrackType::Mixed | TrackType::Composition => "video",
        TrackType::Audio | TrackType::TextToVideoTextAudio => "audio",
        TrackType::Text | TrackType::TextToVideoText => "text",
        TrackType::Sticker => "sticker",
        TrackType::Effect | TrackType::Filter | TrackType::Adjust | TrackType::PluginEffect | TrackType::Adcube => {
            "effect"
        }
        TrackType::Camera => "camera",
        TrackType::None | TrackType::Other(_) => "other",
    }
}

/// A clip's name: its file, its words, or what it is.
fn clip_name(draft: &Draft, segment: &Segment) -> String {
    let file =
        |path: &str| Path::new(path).file_name().map_or_else(|| path.to_owned(), |n| n.to_string_lossy().into_owned());
    match draft.materials.get(segment.material_id.as_str()) {
        Some(MaterialRef::Video(video)) if video.freeze.is_some() => "Freeze".to_owned(),
        Some(MaterialRef::Video(video)) if !video.path.is_empty() => file(&video.path),
        Some(MaterialRef::Audio(audio)) if let Some(name) = audio.name() => name.to_owned(),
        Some(MaterialRef::Audio(audio)) if !audio.path.is_empty() => file(&audio.path),
        Some(MaterialRef::Text(text)) if !text.content.is_empty() => text.content.clone(),
        Some(MaterialRef::Draft(compound)) if !compound.name.is_empty() => compound.name.clone(),
        Some(MaterialRef::Shape(shape)) if !shape.name.is_empty() => shape.name.clone(),
        Some(MaterialRef::Camera(camera)) => {
            cutlass_model::camera_preset(&camera.preset).map_or("Camera", |p| p.name).to_owned()
        }
        Some(MaterialRef::Color(color)) => format!("Colour {}", color.solid_color),
        Some(MaterialRef::VideoEffect(_) | MaterialRef::Effect(_)) => cutlass_editor::effect_title(draft, segment),
        _ => segment.id.as_str().to_owned(),
    }
}

/// `pcm` (interleaved stereo `f32` at `rate`) as a 16-bit WAV file.
pub(crate) fn wav(pcm: &[f32], rate: u32) -> Vec<u8> {
    let data = (pcm.len() * 2) as u32;
    let mut out = Vec::with_capacity(44 + data as usize);
    out.extend_from_slice(b"RIFF");
    out.extend_from_slice(&(36 + data).to_le_bytes());
    out.extend_from_slice(b"WAVEfmt ");
    out.extend_from_slice(&16u32.to_le_bytes());
    out.extend_from_slice(&1u16.to_le_bytes()); // PCM
    out.extend_from_slice(&2u16.to_le_bytes()); // stereo
    out.extend_from_slice(&rate.to_le_bytes());
    out.extend_from_slice(&(rate * 4).to_le_bytes());
    out.extend_from_slice(&4u16.to_le_bytes());
    out.extend_from_slice(&16u16.to_le_bytes());
    out.extend_from_slice(b"data");
    out.extend_from_slice(&data.to_le_bytes());
    for s in pcm {
        let v = (s.clamp(-1.0, 1.0) * f32::from(i16::MAX)).round() as i16;
        out.extend_from_slice(&v.to_le_bytes());
    }
    out
}

/// The frame at `time` as the Edit panel shows it: a JPEG whose short side is `short_side` pixels at most, and its
/// size. The movies stay open in `frames`, so playing on asks each for its next picture instead of seeking again.
pub(crate) fn frame(
    frames: &mut cutlass_playback::FrameCache,
    session: &cutlass_session::Session,
    state: &crate::host::State,
    time: Micros,
    short_side: u32,
) -> Result<(Vec<u8>, u32, u32), String> {
    let canvas = &session.draft().canvas_config;
    let (cw, ch) = (canvas.width.max(1) as u32, canvas.height.max(1) as u32);
    let scale = (f64::from(short_side) / f64::from(cw.min(ch))).min(1.0);
    let (w, h) = (((f64::from(cw) * scale).round() as u32).max(1), ((f64::from(ch) * scale).round() as u32).max(1));
    let mut device = cutlass_renderer_software::SoftwareDevice::new();
    frames.set_patient(true);
    let root = Some(state.root.as_path());
    let rgba = match state.renderer_for(&cutlass_model::TimeRange::new(time.0, 1)) {
        // The GPU, or on the CPU a software GPU for a frame with effect clips: draw the layers there, already small.
        Some(renderer) => {
            let layers = frames
                .layers(session, &mut device, time, &state.readers, root, &*state.face)
                .map_err(|e| e.to_string())?;
            let small = renderer.canvas(w, h).map_err(|e| e.to_string())?;
            renderer.draw_frame_scaled(&small, &layers).map_err(|e| e.to_string())?;
            renderer.read(&small).map_err(|e| e.to_string())?
        }
        None => {
            let full = frames
                .frame(session, &mut device, time, &state.readers, root, &*state.face)
                .map_err(|e| e.to_string())?;
            if (full.width, full.height) == (w, h) {
                full.rgba
            } else {
                shrink(&full.rgba, full.width, full.height, w, h).ok_or("the frame is not its size")?
            }
        }
    };
    let jpeg = cutlass_export::picture_jpeg(&cutlass_playback::Thumb { width: w, height: h, rgba })
        .map_err(|e| e.to_string())?;
    Ok((jpeg, w, h))
}

/// A clip the timeline shows, for its pictures and sound wave: `width` pixels wide, of which `from` to `to` (pixels
/// from its left edge) are in view.
#[derive(Clone, Debug, Deserialize, PartialEq)]
pub struct LookClip {
    pub id: String,
    pub width: f64,
    pub from: f64,
    pub to: f64,
}

/// The workers that read clips' pictures and sound waves, on threads of their own, so a look never waits on them.
pub(crate) struct Looks {
    thumbs: cutlass_playback::Thumbnails,
    waves: cutlass_playback::Waveforms,
}

impl Looks {
    /// Start the workers. Pictures are kept on disk under `cache`, so an edit opened again shows them at once.
    pub(crate) fn start(readers: &cutlass_eval::ReaderFactory, cache: Option<&Path>) -> Looks {
        let kept = cache.map(|c| {
            Box::new(cutlass_playback::FilmCache::new(c.to_path_buf())) as Box<dyn cutlass_engine::ThumbCache>
        });
        Looks {
            thumbs: cutlass_playback::Thumbnails::start_with(readers.clone(), kept, || {}),
            waves: cutlass_playback::Waveforms::start(readers.clone(), || {}),
        }
    }
}

/// The pictures and sound waves of `clips` at `scale` pixels a microsecond, tiles `height` pixels tall: for each
/// clip, its tiles (`{left, width, key, picture}`, the picture a JPEG data address, left out when `have` holds the
/// key) and its wave (`{first, levels, under, muted}`, a level 0 to 100 a column from `first`), and `pending` while
/// a worker is still reading what they ask for. A tile with a stand-in picture has no key.
pub(crate) fn looks(
    draft: &Draft,
    root: &Path,
    looks: &Looks,
    clips: &[LookClip],
    scale: f64,
    height: u32,
    have: &std::collections::HashSet<String>,
) -> Value {
    let mut wanted = Vec::new();
    let mut wave_asks = Vec::new();
    let mut out = Vec::new();
    let height = f64::from(height.clamp(8, 160));
    for c in clips.iter().take(400) {
        let id = SegmentId::from(c.id.as_str());
        let visible = c.from.max(0.0)..c.to.min(c.width);
        let tiles: Vec<Value> = cutlass_playback::film_cells(
            draft,
            Some(root),
            &looks.thumbs,
            &id,
            c.width,
            height,
            visible.clone(),
            scale,
        )
        .into_iter()
        .map(|cell| {
            let key = format!("{}#{}", cell.key.path.display(), cell.key.time.0);
            if cell.waiting {
                wanted.push(cell.key.clone());
            }
            let own = !cell.waiting;
            let picture = match &cell.thumb {
                Some(t) if !(own && have.contains(&key)) => thumb_jpeg(t, (height * 2.0) as u32),
                _ => None,
            };
            json!({"left": cell.tile.left, "width": cell.tile.width, "key": own.then_some(key), "picture": picture})
        })
        .collect();
        let wave =
            cutlass_playback::clip_wave(draft, Some(root), &looks.waves, &id, scale, c.width, visible, &mut wave_asks)
                .map(|w| {
                    let levels: Vec<u8> = w.levels.iter().map(|l| (l.clamp(0.0, 1.0) * 100.0).round() as u8).collect();
                    json!({"first": w.first, "levels": levels, "under": w.under_picture, "muted": w.muted})
                });
        out.push(json!({"id": c.id, "tiles": tiles, "wave": wave}));
    }
    let pending = !wanted.is_empty() || !wave_asks.is_empty();
    looks.thumbs.want(wanted);
    looks.waves.want(wave_asks);
    json!({"clips": out, "pending": pending})
}

/// A stored picture as a JPEG data address, `rows` tall at most.
fn thumb_jpeg(t: &cutlass_playback::Thumb, rows: u32) -> Option<String> {
    use base64::Engine as _;
    let small = if t.height > rows && rows > 0 {
        let w = ((f64::from(t.width) * f64::from(rows) / f64::from(t.height)).round() as u32).max(1);
        let picture = image::RgbaImage::from_raw(t.width, t.height, t.rgba.clone())?;
        cutlass_playback::Thumb {
            width: w,
            height: rows,
            rgba: image::imageops::resize(&picture, w, rows, image::imageops::FilterType::Triangle).into_raw(),
        }
    } else {
        t.clone()
    };
    let jpeg = cutlass_export::picture_jpeg(&small).ok()?;
    Some(format!("data:image/jpeg;base64,{}", base64::engine::general_purpose::STANDARD.encode(jpeg)))
}

/// `rgba`, `width` by `height`, made `w` by `h` (no larger) by averaging the pixels each new one covers: as sharp as a
/// smooth filter for a picture made smaller, and quick enough to play on the CPU.
fn shrink(rgba: &[u8], width: u32, height: u32, w: u32, h: u32) -> Option<Vec<u8>> {
    let (sw, sh, w, h) = (width as usize, height as usize, w.clamp(1, width) as usize, h.clamp(1, height) as usize);
    if rgba.len() != sw * sh * 4 {
        return None;
    }
    // Where each new column starts and ends in the old picture.
    let cols: Vec<(usize, usize)> = (0..w).map(|x| (x * sw / w, ((x + 1) * sw / w).max(x * sw / w + 1))).collect();
    let mut out = vec![0u8; w * h * 4];
    let mut sums = vec![0u32; w * 4];
    for (y, row) in out.chunks_exact_mut(w * 4).enumerate() {
        let (y0, y1) = (y * sh / h, ((y + 1) * sh / h).max(y * sh / h + 1));
        sums.fill(0);
        for line in rgba[y0 * sw * 4..y1 * sw * 4].chunks_exact(sw * 4) {
            for (x, &(x0, x1)) in cols.iter().enumerate() {
                let sum = &mut sums[x * 4..x * 4 + 4];
                for px in line[x0 * 4..x1 * 4].chunks_exact(4) {
                    for c in 0..4 {
                        sum[c] += u32::from(px[c]);
                    }
                }
            }
        }
        for (x, &(x0, x1)) in cols.iter().enumerate() {
            let n = ((x1 - x0) * (y1 - y0)) as u32;
            for c in 0..4 {
                row[x * 4 + c] = ((sums[x * 4 + c] + n / 2) / n) as u8;
            }
        }
    }
    Some(out)
}

#[cfg(test)]
mod shrink_tests {
    use super::shrink;

    #[test]
    fn averages_the_pixels_each_new_one_covers() {
        // 4x2 → 2x1: each new pixel is the average of a 2x2 square.
        let rgba: Vec<u8> = [
            [0, 0, 0, 255],
            [100, 50, 10, 255],
            [200, 200, 200, 255],
            [255, 255, 255, 255],
            [10, 10, 10, 255],
            [30, 30, 30, 255],
            [0, 0, 0, 0],
            [5, 5, 5, 5],
        ]
        .concat();
        let small = shrink(&rgba, 4, 2, 2, 1).unwrap();
        assert_eq!(small, vec![35, 23, 13, 255, 115, 115, 115, 129]);
    }

    #[test]
    fn keeps_a_flat_colour_and_odd_sizes() {
        let rgba = [7u8, 80, 160, 255].repeat(1920 * 1080);
        let small = shrink(&rgba, 1920, 1080, 641, 361).unwrap();
        assert_eq!(small.len(), 641 * 361 * 4);
        assert!(small.chunks_exact(4).all(|p| p == [7, 80, 160, 255]));
        assert!(shrink(&rgba[4..], 1920, 1080, 640, 360).is_none());
    }
}
