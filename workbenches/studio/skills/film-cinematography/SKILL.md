---
name: film-cinematography
description: Choose shot size, lens character, perspective, composition, motivated camera moves and cinematic coverage; translate camera intent into supported generation or editing tools.
---

# Cinematography and camera movement

Tie the view to the story: what information must be visible, whose perspective is it, and what should change during this shot?

- Wide/establishing shots reveal geography; medium shots show relationships and action; close-ups emphasize a choice or reaction; detail inserts reveal relevant clues. Vary scale because the beat changes, not to add visual noise.
- Control subject position, looking room, depth, foreground/background separation, and visual hierarchy. Keep focal point and screen direction compatible across adjacent shots. Choose lens *character* (wide proximity, compressed distance, intimate normal perspective) rather than insisting on numeric focal length a generation model may ignore.
- Choose stillness when attention belongs to performance. Use a motivated pan or tilt to reveal, a push-in to intensify, a pull-back to expose context, tracking to accompany movement, or a handheld feel only if useful. Give each shot a clear starting composition, movement and landing composition. Do not pile on conflicting moves.
- For generated video, describe the actual intended motion and stable subject/setting. Consult `media_video_capabilities` before using anchors or appearance references, and use model-specific controls only when documented. Prompt language for framing or movement is creative direction, not a guaranteed camera API.
- For existing footage, consider a restrained crop or reframe; avoid fake depth or tracking that distorts the frame. Follow the motion-graphics skill when purposefully moving flat layers. Inspect operations with `studio_draft_query` before editing.

Check horizons, focal-point readability, motion direction, framing at start/middle/end, and how the next image reads. If the model does not deliver the shot, simplify the instruction or change the coverage, rather than asserting a move happened.
