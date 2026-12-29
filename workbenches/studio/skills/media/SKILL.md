---
name: media
description: Make pictures, video clips and sound effects with the media tools: which model to use, starting jobs and waiting for them, naming the files, and building a video from them.
---

# Making media

`media_generate` makes a picture, a video clip or a sound effect with a provider's model, into the project's
`media/images/`, `media/video/` or `media/sound/` folder. Every call is a paid request to the provider.

## Which model

- Leave `model` out. The model used is the project's own pick for that kind of media, else the one picked in
  Settings > Studio, else the first provider that makes it. If the scene needs structured references, inspect
  `media_video_capabilities` before choosing a model; query the exact protocol and model. The per-call model override
  is within the same provider. If a compatible provider is required, explain the constraint rather than silently
  dropping references. Unknown capabilities are not proof of support, and documented inputs do not guarantee quality.
- When no provider makes what was asked, say so and that a provider can be added in Settings > Providers. Never ask
  for an API key.

## How many

- For a structured video that requires another provider, get the person's agreement before its paid request.
  Supply both its configured provider id and its exact model on that call; no settings are changed.
  A null reference limit is unknown, not unlimited.
- Make what was asked for and nothing more: one picture when one was asked for, the clips the plan needs, no spares
  or variations to choose from unless the person asks for them.
- Before a run of paid calls (several video clips, say), say in one line what you are about to make.

## Starting and waiting

- A picture or a sound comes back within about a minute with its file's path.
- A video is a job: `media_generate` answers its job id at once and the provider works on it for minutes. Start
  independent clips together, then carry on with other work while they are made. For clips that depend on visual continuity, wait for their source frames. Gemini Omni is the exception: its call answers with the finished file, after a
  minute or two.
- When you need the files, call `media_wait` with the ids. A note also arrives with your next step when a job is
  done. `media_jobs` lists every job and where it stands.
- When the person changes their mind, `media_cancel` stops a job where the provider can (fal, Replicate, Runway).
  OpenAI's and Gemini's jobs can't be stopped and are charged anyway.
- A job that failed says why. Fix the prompt or the picture and try once more; don't retry the same call in a loop.

## Prompts and names

- Write the prompt as a short description of the shot: subject, action, setting, light, camera, style. For a clip
  that continues another, describe the same subject and setting in the same words.
- To animate a picture, or to change one, give it as `image` (PNG, JPEG or WebP from the project folder).
- For video, use `start_frame` and `end_frame` as temporal anchors, and `reference_images` with path, role,
  label and optional description for appearance. A continuous scene can start at the previous clip’s actual
  last frame. When regenerating a clip, use the next clip’s first frame as an ending anchor where needed.
  Preserve relevant characters, environment and story clues; apply the latest correction. Choose references
  that matter rather than a fixed workflow. Inspect generated clips and joins before accepting them.
- Give each file a `name` that says what it is, such as `intro-city-dusk` or `logo-whoosh`, so it is easy to find.
- Use `aspect_ratio` for the shape the result needs: 16:9 for a wide video, 9:16 for a phone, 1:1 for a square.

## Building a video from them

In a Studio project, once the clips are done:

1. `studio_edit_new` an edit when there is none, and `studio_media_probe` each new file.
2. One `studio_draft_apply`: `import` each file with its full path, then `place` the clips on main in order, and the
   sound on an audio track.
3. Join clips with clean cuts by default. Use a transition only for a motivated change (time, memory, distinct
   sequence or requested style); consult the film-editing skill, find an actual ID with `studio_catalog_search`, and
   add it with `set_transition` if it serves the story. Add titles with `add_text` when needed.
4. `studio_look` at the joins and titles, fix what is off, and `studio_export` when the person is happy.
