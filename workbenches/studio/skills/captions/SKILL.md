---
name: captions
description: Write captions or subtitles for an edit from its speech, styled and placed, and translate them when asked.
---

1. `studio_draft_query` "project", then "track <id>" for the lanes with speech: each clip as id@start+length.
2. `studio_transcribe` over that stretch. It answers one word a line, "<start_us> <end_us> <word>", on the timeline
   clock. Hear again after any change to the timeline, since the times move.
3. Break the words into lines of three to seven words, at a sentence end or a gap over 400000.
4. Write every line in one `studio_draft_apply`:
   - `add_subtitles` puts them on a new text lane (its track_id must not exist yet). Each cue has a new segment_id and
     material_id, target {start, duration} in microseconds on the timeline, and words {start_time, end_time, text}
     with times in MILLISECONDS from the cue's own start. Cues must not overlap. face is a font file such as
     Inter[opsz,wght].ttf.
   - `add_caption`, once a line, ties a caption to the spoken clip (source_id) so it moves and is cut with it; span
     {start, duration} is the line's stretch inside that clip.
5. Style: `set_caption_style` (karaoke, highlight, pop, word-by-word, one-word, neon, bold-box, fade, rise, tilt,
   line-sweep, pill, wave, letters, keyword-punch, jelly, slam, drop, focus or new-word), `set_position` (y -0.7 is
   low on the frame), `set_text_size`.
6. `studio_look` at a time a line is on screen, and fix what is cut off or hard to read.
7. To translate, read the caption lane with "track <id>" and each caption's words with "segment <id>", then write
   every translated line in one `studio_draft_apply` with `translate_captions`: a new lane track_id named for the
   language, one line per caption with like set to that caption. The original captions stay.
8. For a subtitle file, write the lines as an .srt in the project's exports folder.

`studio_draft_query` "ops add_subtitles add_caption set_caption_style translate_captions" shows the exact JSON.
