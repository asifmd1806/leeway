---
name: vertical-short
description: Turn footage or a long edit into a 9:16 short for Reels, Shorts or TikTok, with captions and the subject kept in frame.
---

1. Pick the moment: `studio_transcribe` the source and choose the strongest 15 to 60 seconds (or the length asked),
   starting on a line that hooks.
2. Make a new edit for the short with `studio_edit_new`, so the long one stays as it is, and place only that stretch.
3. Set the canvas to 1080 by 1920 "9:16" (the project-setup skill).
4. Keep the subject in frame: `studio_look` at the start, middle and end of each clip to see where the subject is,
   then `set_scale` so the picture fills the height and `set_position` x toward the subject. Where the subject moves,
   `key_pose` x at those times. `set_letterbox_blur` fills behind a clip that should stay whole.
5. Captions: follow the captions skill, with a short line (one to four words), a bold style such as pop or
   one-word, and y near -0.4 so the app's own buttons don't cover it.
6. Tighten with the remove-pauses skill when the speech drags.
7. `studio_look` at a few frames, then `studio_export` an .mp4 when asked.

For a shot, a picture or a sound the footage doesn't have, follow the media skill to make it.
