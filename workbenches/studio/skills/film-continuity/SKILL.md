---
name: film-continuity
description: Plan connected shots, character and location consistency, screen direction, matched action and eyelines; regenerate a middle scene using actual neighboring frames and labelled appearance references.
---

# Shot coverage and continuity

Keep a lightweight scene record: intended beat; character identity, wardrobe and pose; geography, props and story clues; light/time; camera direction; actual first/last usable image and current version. Keep only details relevant to the scene and its joins.

- Cover the action with the minimum useful establishing view, relationship view, close-up, insert or reaction. Maintain eyelines and screen direction; cross the action axis deliberately with an establishing, neutral or motivated shot.
- **First pass:** if a shot must continue the previous one, wait for that clip and inspect its actual last usable frame. Use it as `start_frame` only when the intended join requires the same visual moment. A new angle or time jump needs a motivated cut, not an identical frame.
- **Correction pass:** keep the neighboring clips. Inspect the previous clip's actual last frame and the following clip's actual first frame; when the corrected shot must meet both, use those as start and end anchors. Include the latest correction and only the relevant appearance references. Do not force an anchor from an unrelated angle.
- Use real project picture paths, not a preview or a guessed frame. `studio_draft_query` identifies timeline boundaries; `studio_look` checks frames, and `studio_export` with a new .png path and `time_us` can save a needed clean frame from an edit. Check that the chosen frame is inside the shot, free of transition overlays, and not from the neighbor by mistake.
- Before any structured video generation, call `media_video_capabilities` for the exact protocol/model. `start_frame` and `end_frame` are temporal anchors; `reference_images` entries use path, role (character, environment, object or style), label and optional description. Identify the appearance detail or clue to preserve. Do not send both `image` and `start_frame`. No silent dropping, field guessing or treating unknown capability as supported.
- If the current model cannot combine required inputs, explain the constraint and choose a supported strategy/model consistent with the user's settings. If a first-and-last anchor is not possible, keep the required continuity explicit and seek a compatible approach rather than claiming it was enforced.

Verify the resulting clip and both joins at several moments: identity, motion phase, eye trace, geography, lighting, props and clues. Reuse accepted shots; fix only what fails. A supported input does not guarantee visual consistency.
