---
name: project-setup
description: Set an edit's canvas size and shape (vertical, square, wide), frame rate, background and name.
---

1. `studio_draft_query` "project" shows the canvas, frame rate and background as they are.
2. One `studio_draft_apply` with what should change:
   - `set_canvas_size` width, height and ratio: vertical 1080 by 1920 "9:16", square 1080 by 1080 "1:1", wide 1920
     by 1080 "16:9", 1080 by 1350 "4:5". Give a size that has that ratio.
   - `set_frame_rate` fps 24, 25, 30 or 60 (or 23.976, 29.97, 59.94), with drop_frame false.
   - `set_canvas_background` color "#rrggbb".
   - `set_project_name` name.
3. A clip that no longer fills the new canvas: `set_letterbox_blur` fills behind it with a blurred copy, `set_scale`
   enlarges it.
4. `studio_draft_query` "project" again to confirm, and `studio_look` at a frame.
