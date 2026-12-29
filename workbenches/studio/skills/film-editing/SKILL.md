---
name: film-editing
description: Apply comprehensive cinematic editing grammar: shot selection, straight/reaction/insert/match/jump cuts, parallel montage, J/L sound bridges, motivated transitions, pacing and verification.
---

# Film editing grammar and pacing

A cut redirects attention. Read the brief, edit revision, story beat, usable coverage and sound; choose the point that gives the viewer the intended information or feeling. Most joins need no transition effect.

## Cut selection and continuity
| Technique | Use when | Avoid or correct when |
|---|---|---|
| Straight/hard cut | The viewpoint or beat changes clearly; default for continuous action. | A confusing geography or unmatched motion needs better coverage, not decoration. |
| Cut on action | Match movement phase and screen direction across angles so the action carries the eye. | Avoid doubled or skipped gestures, pose and hand changes. |
| Reaction cut | Another person's response reveals consequence, subtext or humor. | Don't cut away from the meaningful action too early or show reactions with no causal cue. |
| Insert/detail | An object, gesture, text or clue matters. | Avoid gratuitous details and unreadable inserts; establish their spatial meaning. |
| Cutaway | Context or a parallel detail shifts attention, or conceals a legitimate compression. | Avoid unrelated filler that disrupts geography or masks an unresolved factual contradiction. |
| Eyeline match | A gaze establishes what is then seen; use an appropriate viewpoint or reveal. | Check gaze direction, distance and object position. |
| Shot/reverse-shot | Dialogue, confrontation or exchange; establish spatial and emotional relationships. | Avoid arbitrary alternation, axis errors and cutting every line; hold listening when useful. |
| Graphic match | Related shape, composition, color or silhouette bridges shots deliberately. | Don't confuse superficial similarity with motivated relationship. |
| Match on action / audio match | Continue movement or a related sound across space/time; create physical or thematic connection. | Avoid discontinuous movement or unrelated sounds falsely suggesting simultaneity. |
| Jump cut | Deliberate compression, fractured subjectivity or stylistic discontinuity. | A mistaken continuity jump is not an intentional style; use coverage or trim when clarity matters. |
| Smash cut | Abrupt contrasting image/sound yields surprise or a punchline. | Don't dilute contrast with a dissolve or use it everywhere. |
| Invisible cut | Conceal a join in motivated occlusion, motion or matching action when clips truly fit. | Don't force it where texture, exposure, geometry or audio expose the seam. |
| Crosscut / parallel edit | Build relationship between concurrent actions or thematic sequences, with clear time and place. | Do not imply simultaneity or factual causality without basis. Maintain each thread's own continuity. |
| Montage | Compress time, show progression or juxtapose meaningful ideas through a sequence. | Avoid interchangeable filler or obscuring necessary cause/effect; order images deliberately. |

## Audio timing and transitions
- J cut: incoming audio starts before the incoming picture; prepares the next space, line or idea. L cut: outgoing audio continues over the next image; preserves emotion, dialogue or context. Use appropriate audio lanes and timing, not a fictitious visual-effect ID. Check overlaps, speech collisions, room tone and synchronization.
- Dissolve: gradual overlap can suggest passage of time, memory, transformation or softened association. Avoid default dissolves throughout dialogue/action, punchlines, or faces/objects that ghost distractingly.
- Fade in/out or through black: opening, ending, chapter boundary, pause or significant temporal/emotional separation. Avoid accidental blank intervals or breaking a continuous scene.
- Wipe/iris/stylized transition: motivated change of graphic language, location or sequence; use only where the direction warrants. Match movement/geometry where helpful. Do not use a flashy transition as a universal seam repair.
- Audio bridge, silence, sound match or an intentional abrupt sound change may make a simple picture cut more effective. See film-sound.

## Work and assess pacing
1. Assemble indispensable beats; remove redundancy, not useful breathing room. Shape rhythm by anticipation, action, reaction and consequence. Hold a revealing performance or readable clue; shorten redundant setup. Vary sequence rhythm rather than imposing fixed shot lengths.
2. Read actual revision and operation schemas with studio_draft_query. Apply coherent changes as an undo step with studio_draft_apply; use dry_run for large changes. Discover actual transition IDs with studio_catalog_search, never invent effects. Preserve accepted versions; if a generated seam fails, consult film-continuity before regenerating.
3. Watch normal speed and inspect a few frames on each side using studio_look; verify screen direction, gaze, motion phase, graphic eye trace, spatial/time clarity, first and last usable frames, sound overlap and the cut's dramatic reason. Use larger previews for details. If something fails, try a crisp cut, trim, valid coverage or correctly anchored replacement before reaching for effects.

Cross-reference film-direction, film-storyboard, film-performance, film-continuity and film-sound.
