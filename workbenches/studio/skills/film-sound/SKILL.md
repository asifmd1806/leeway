---
name: film-sound
description: Plan cinematic sound design, dialogue clarity, ambience, room tone, Foley, sound bridges, silence and original music direction; mix and check the sound against scene edits.
---

# Sound design and original music planning

Start with the sound's narrative role: perspective, clarity, atmosphere, tension or emotion. Plan layers rather than filling every gap.

- Prioritize intelligible dialogue and meaningful recorded sounds. Use continuous room tone/ambience to preserve acoustic geography between cuts, and silence when it has dramatic value.
- Place Foley and effects only where visible actions or story cues need them. Match onset, decay, distance, perspective and environment; one well-chosen sound can be stronger than a pile of generic effects. A J/L audio bridge can connect scenes without a visual transition.
- For original music, describe the intended mood, instrumentation, rhythmic energy, approximate cue length, entry/exit and dynamic shape in generic terms. Create an original cue or work with user-supplied/authorized media; do not recreate recognizable melodies, hooks, instrumental passages or protected recordings, or fetch them from external sources.
- Check the exact available media capability before generation. In current Studio, `media_generate` offers sound effects; do not claim it can produce a full score, stems, dialogue synchronization, or a music model unless that capability is actually available. If music generation is unavailable, provide a cue sheet or use authorized assets rather than substituting an unsupported provider.
- Where editing is requested, probe the media, import/place sound on appropriate tracks, align it to the intended timeline event, and use documented operation schemas for fades/levels. Use `studio_audio_normalize` judiciously for inconsistent speech and `studio_mix_loudness` to measure the mix against the requested delivery target. Measurement is not proof of intelligibility.

Review the join by ear, check dialogue, clipping/levels, ambience continuity and distracting score; if playback was not actually inspected, report that limit. Avoid extra paid generations; the media skill covers the execution workflow.
