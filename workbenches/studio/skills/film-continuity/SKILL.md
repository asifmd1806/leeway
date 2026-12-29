---
name: film-continuity
description: Maintain temporal, spatial, character, wardrobe, prop, lighting, action and sound continuity; regenerate only affected shots with actual neighboring frames and model-aware references.
---

# Continuity across coverage and generation

Maintain a lightweight scene record: beat, accepted version, character identity/pose/wardrobe, physical geography, props and clues, light/time, axis, motion phase, audio state and actual usable first/last images. Distinguish continuity of a moment from an intentional change of angle, time or mood.

## Plan and execute
- Map positions, gaze, screen direction, motion phase, entrances/exits and prop states. Match action and eyelines across coverage; re-establish the axis with a neutral/wider or motivated view when crossing.
- Initial continuous generation: finish the prior shot and inspect its actual last usable frame before using it as start_frame. Retain relevant character, environment, object or style references. Do not use a hypothetical next shot or demand identical frames for an intentional change of view.
- Repair a middle shot: keep accepted neighboring clips. Use the prior clip's actual final frame and following clip's actual first frame as anchors when both joins require continuity. Use the latest correction, not stale instructions, and preserve relevant appearances and clues. At a boundary only the existing neighbor may apply.
- Query the current edit and revision with studio_draft_query; inspect neighboring frames using studio_look. Export a needed clean frame with studio_export to a new PNG at the correct time_us. Confirm it belongs to the intended clip, isn't on an exclusive end, composite transition, overlay or old target. Use a dedicated anchor tool only if actually available.
- Consult media_video_capabilities for the exact protocol/model. Temporal anchors use start_frame/end_frame; appearance reference_images use path, role, label and optional description. Never combine image with start_frame. Check combined mode, image limits and duration constraints; unknown is not supported. A compatible model input is not a quality guarantee. Never silently drop references, invent provider fields or switch providers without agreement.
- If a model cannot support all essential anchors/appearances, explain the tradeoff and choose compatible coverage, a documented alternative with approval, or a deliberate cut. Distinguish an API constraint from observed model failure.

## Verify and correct
Inspect both actual joins, motion before/after, identity, face, wardrobe, geography, props/clues, light, timing and acoustic continuity. Only retain a generated shot if the requested correction and both applicable seams work. Regenerate only affected footage; use editing coverage rather than hiding accidental mismatch with a dissolve. Coordinate film-production-design, film-performance, film-cinematography, film-editing and media.
