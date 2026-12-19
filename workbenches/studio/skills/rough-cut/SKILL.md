---
name: rough-cut
description: Make a first cut from a folder of footage and a brief: pick the best moments, order them and join them.
---

1. Read the brief for length, audience, tone and must-have moments. Ask only if the length or the point is missing.
2. `studio_media_probe` every clip, and `studio_edit_new` an edit when there is none.
3. Place all the footage in one `studio_draft_apply` (`import` each, then `place` it on main), so the material can be
   heard and looked at on one timeline.
4. `studio_transcribe` the whole edit for what is said, and `studio_look` at a few times in each clip for what is
   shown. Note each usable moment as its clip, its start and end, and what it gives the story.
5. Choose the moments that tell the brief's story within its length: a strong opening, the must-haves, an ending.
   Leave out repeats, false starts and anything off-brief.
6. Build the cut from the last change to the first in one `studio_draft_apply` (`split`, `remove`, `move`), with
   dry_run true first when it is long. Cuts land at word gaps from the transcript, not mid-word.
7. `studio_audio_normalize` the speech clips to one loudness, and `studio_mix_loudness` the whole.
8. `studio_look` across the cut and say what is in it, its length, and what you left out and why. Titles, music and
   captions come when the person asks.

For a shot, a picture or a sound the footage doesn't have, follow the media skill to make it.
