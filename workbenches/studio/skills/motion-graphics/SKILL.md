---
name: motion-graphics
description: Build motion graphics (title cards, lower thirds, logo reveals, intros) with shapes, text, keyframes, effects and a 3D camera.
---

- Shapes: `add_shape` (rectangle, circle, triangle, line, arrow) or `draw_shape` on a sticker lane, then
  `set_shape_size`, `set_shape_fill`, `set_shape_stroke`, `set_shape_corners`. To draw a line or outline on along its
  path, key its stroke's end with `key_values`: KFTypeShapeTrimEnd 0 where it starts and 1 where it is finished. A
  frosted card is `set_shape_frost` 1 on a rectangle with a pale see-through fill. A fast move that should streak gets
  `set_move_blur` 1 to 2.
- Text: `add_text` on a text lane (face a font file such as Inter[opsz,wght].ttf, never empty), then `set_text_size`,
  `set_text_color`, `set_text_background`, `set_text_outline`.
- Place: `set_position` (x and y are fractions of half the canvas from the middle, y up), `set_scale`,
  `set_rotation`, `set_opacity`; `set_pivot` moves the point it turns and sizes about.
- Move: `set_animation` gives an in, out or loop animation; `studio_catalog_search` "animation" lists them with their
  kind, and some are for text only. For a move of your own, `key_pose` with key true at each offset keys the parts
  it names (x, y, scale, rotation). `set_keyframe_graph` eases the span ending at a key ("Ease Out").
- Effects: `studio_catalog_search` finds ids. `add_effect` takes "recipe/<name>", `add_filter` "look/<name>",
  `set_transition` effect_id "cutlass-<key>" on the outgoing clip. Rows are drawn bottom first, so an effect changes
  every row under its own; `bind_effect` it to one clip to touch only that.
- Depth: stack flat layers on their own lanes (backdrop lowest) and `add_camera` with a preset
  (cutlass-camera-push-in, pull-out, orbit-left, orbit-right, tilt-reveal, fly-through, dolly-zoom). `set_space`
  gives a clip its depth and tilts; `set_camera_focus` picks what stays sharp.
- Two clips may not overlap on one lane: give each layer its own track_id. New ids for every segment_id and
  material_id.
- One `studio_draft_apply` for each finished idea (a background, a title, one shape with its motion), not the whole
  piece at once, then `studio_look` at a time it is on screen, not mid-fade, and fix what is off before the next.

`studio_draft_query` "ops <kind> ..." shows the exact JSON of any request; read it before a kind's first use.
