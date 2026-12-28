---
name: product-demo
description: Cut a product demo or walkthrough from screen recordings and clips, with titles, callouts, zooms and captions.
---

1. `studio_media_probe` each file: its type to import it as, its length, size and streams.
2. One `studio_draft_apply`: `import` each file with those numbers (a new id each, full paths), then `place` them on
   main one after another. A placed clip has id, material_id, target_timerange {start, duration} on the timeline and
   source_timerange for the part of the file it plays.
3. Trim and split to the moments that matter (`trim`, `split`, `remove`).
4. Titles: `add_text` at the start and before each part. Callouts: `add_shape` (arrow or rectangle) and `add_text`
   over the stretch they point at, each on its own lane.
5. Zooms: on the clip, `add_keyframe` where the zoom starts, `key_pose` a little later with scale 1.3 and x, y moved
   toward the detail, then `key_pose` back to scale 1 and 0, 0.
6. Joins: use straight cuts for connected actions. When a deliberate chapter or time change benefits from a
   transition, find an effect with `studio_catalog_search` and use `set_transition` on the outgoing clip.
7. Captions: follow the captions skill.
8. `studio_look` at each title, callout and zoom, and fix what is off.

`studio_draft_query` "ops import place add_text add_shape key_pose set_transition" shows the exact JSON.

For a shot, a picture or a sound the footage doesn't have, follow the media skill to make it.
