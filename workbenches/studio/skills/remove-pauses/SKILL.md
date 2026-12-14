---
name: remove-pauses
description: Cut the pauses and silent gaps out of an edit's speech, as one undo step.
---

1. `studio_draft_query` "track <id>" for the lane the speech is on: its clips as id@start+length.
2. `studio_transcribe` over the range: one word a line, "<start_us> <end_us> <word>", on the timeline clock.
3. A pause runs from one word's end to the next word's start when it is longer than the threshold (500000 unless the
   person names one). Keep 100000 of air on each side of it.
4. Cut each pause out, from the LAST pause to the first so the earlier times stay true: `split` the clip at the
   pause's start (right_id a new id), `split` that right piece at the pause's end (another new id), and `remove` the
   piece between. On the main track the magnet closes the gap; on another lane move the later clips left by the
   pause's length.
5. Put every split and remove in one `studio_draft_apply`, so it is one undo step. With many pauses, send it with
   dry_run true first.
6. `studio_draft_query` the track again and say how many pauses went and how much shorter the cut is.

`studio_draft_query` "ops split remove move" shows the exact JSON.
