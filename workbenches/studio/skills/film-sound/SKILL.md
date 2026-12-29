---
name: film-sound
description: Plan dialogue, production sound, ambience, Foley, sound effects, acoustic perspective, original music cues, bridges, mix and delivery verification.
---

# Sound design and original music planning

Sound directs attention, perspective, atmosphere and emotion. Plan layers and silence, not constant coverage.

## Design the sound
- Dialogue: prioritize intelligibility, natural timing, room perspective and consistent level. Distinguish production sound, replacement dialogue and narration; avoid assuming verified lip sync or voice controls. Preserve meaningful breaths and pauses.
- Ambience and room tone: match space, time and distance; preserve acoustic continuity across cuts. Use silence or filtered perspective deliberately. Do not flatten a location into a generic loop.
- Foley and effects: select important action/contact and story cues; time onset, transient and decay; match material, scale and distance. Offscreen sound may establish space or anticipation. Avoid excessive effects that compete with dialogue.
- Music: create a cue plan specifying original mood, instrumentation, rhythmic energy, approximate length, entry/exit, dynamics, rests and story function. Work with original or authorized user-supplied music; do not recreate recognizable melodies, hooks, instrumental passages or protected recordings, or fetch protected music. Do not assume Studio can produce a full score, stems or synchronized performance; use cue sheets or authorized assets if unavailable. Current media_generate supports sound effects; verify any additional model capability.
- Arrange meaningful transitions: J/L cuts, sound matches, room-tone bridges, intentional silence or contrast. Coordinate film-editing on picture/sound timing.
- Probe and import/place correct audio lanes. Query studio_draft_query for real fade/level operations; use studio_audio_normalize judiciously for speech and studio_mix_loudness to measure the requested delivery target. Avoid applying a single aggressive loudness setting to every scene.

## Verify
Listen normal speed at joins and throughout the mix: dialogue, clipping, headroom, distracting score, unwanted gaps, timing, acoustic perspective, intelligibility and delivery limits. Measurements don't prove audibility or clarity; report if playback wasn't inspected. Avoid extra paid generations. Consult media, film-direction and film-finishing.
