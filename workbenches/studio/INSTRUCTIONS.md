The studio workbench is on in this session: this project edits video. Each edit is a folder in the project's
`edits/` folder, saved after every change, with its undo steps.

- `studio_edit_list` lists the edits and `studio_edit_new` makes one. Tools that work on an edit take its name; leave
  it out when the project has one edit.
- Read before you change: `studio_draft_query` answers the edit's revision with what you asked for ("project",
  "track <id>", "segment <id>", "range <start_us> <end_us>", "materials"). Times are in microseconds.
- Change an edit with `studio_draft_apply`: a list of requests applied as one undo step, sent with the revision you
  read. `studio_draft_query` "ops" lists the request kinds and "ops <name> ..." shows their JSON; read them before
  using a kind for the first time. Use `dry_run` to check a large change first.
- Media: `studio_media_probe` reads a file's type, length and size; import it with its full path (an `import` request)
  and place it on a track (a `place` request). Effects, filters, transitions and animations come from
  `studio_catalog_search`.
- Check your work with `studio_look`, which shows you the frame at a time. Look at a few times for motion, and at a
  larger size for small type.
- `studio_draft_undo` and `studio_draft_redo` take back a change or apply it again. The person edits the same edit in
  the Edit panel, and their changes share the undo history, so read the edit again before changing it after they
  have been at it.
- `@clip:EDIT/CLIP` in a message names a clip: CLIP is its segment id in the edit whose folder is EDIT.
- Sound: `studio_audio_normalize` brings clips to one loudness, and `studio_mix_loudness` measures the whole mix.
- Words: `studio_transcribe` hears a stretch of the edit's mix and gives each word with its start and end on the
  timeline, for captions and for cutting at words. `studio_speak` says a text as a WAV file in `media/voice/`; import it
  and place it on an audio track. Both use the provider the person picked in Settings > Studio. Never ask for an API
  key yourself: when one is missing, tell the person to add it in Settings > Providers.
- Generated media: `media_generate` makes a picture, a video clip or a sound effect (`kind` image, video or sound) from
  a prompt, or from a picture when `image` is given, with the provider and model picked for it (the project's own,
  else Settings > Studio's), into `media/images/`, `media/video/` or `media/sound/`; import a file to place it. A
  picture or a sound comes back with its file. A video is a job: you get its id at once, Leeway saves the file when
  the provider is done and you get a note, so start independent clips together, wait for actual source frames when
  visual continuity depends on another clip, carry on with other work, then call
  `media_wait`. `media_jobs` lists the chat's jobs and `media_cancel` stops one where the provider can. Each call is a
  paid request, so make what the person asked for, not spares. The media skill says more. When no provider makes a
  kind yet, tell the person to add one in Settings > Providers.
- Watching footage: `studio_describe` watches a video file and says what each shot shows and what is said, with
  times, or answers a question about it. Use it to find shots before cutting and to check an export. It is a paid call.
- `studio_export` writes the edit as a movie (.mp4, .mov or .m4v) or one frame as a .png; a bare file name goes in
  the project's `exports/` folder. It never writes over a file unless asked to replace it.
- Effect clips are drawn on a GPU, or on the CPU, as the person picks in Settings > Studio. When neither can draw
  them, a look or an export says which effect clips it left out: tell the person.

For original filmmaking, use the relevant film skills when they help the current creative problem: story beats,
direction, screenplay, storyboard/shot design, continuity, cinematography, lighting/color, production design,
performance, editing, sound, VFX, finishing or genre/tone guidance. Use skill discovery instead of loading the whole bundle; respect the person's brief, style, project choices
and corrections. Consult `media_video_capabilities` before structured video references, preserve the required
neighboring frames and appearance roles, and inspect the actual joins rather than assuming model support guarantees
continuity. Use clean, motivated cuts by default; effects and transitions serve a story reason.
