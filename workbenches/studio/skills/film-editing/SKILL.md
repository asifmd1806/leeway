---
name: film-editing
description: Choose motivated cuts and transitions, continuity editing, match cuts, J/L cuts, montage and pacing; know when NOT to use a transition; check neighboring scenes.
---

# Editing grammar and transitions

Read the current edit, the brief, and the intended beat before changing it. A cut is a decision about where the viewer's attention should go; most joins do not need a transition effect.

- **Straight cut:** default for continuous action and a clear change of viewpoint. Match action or cut on a meaningful movement; maintain eye trace, screen direction and geography.
- **Reaction cut:** shift attention to a consequence or unspoken thought. Hold a shot if the reaction needs time.
- **Match cut:** create a deliberate visual or thematic relation across shots (shape, motion, color, gesture), not merely matching any two images.
- **Jump cut:** use for intentional compression or style, not to hide an accidental mismatch. An insert, wider view or audio bridge often makes continuity clearer.
- **J/L cut:** let incoming audio precede the picture change, or outgoing audio carry across it. Use overlapping audio on appropriate lanes, not an invented transition API.
- **Dissolve/fade:** suggest meaningful passage of time, memory, a change of state, or a distinct opening/ending. Avoid on every join, rapid action, punchlines, or when two faces/objects would ghost together. Use wipes or stylized transitions only when the requested visual language benefits.

Use `studio_draft_query` to read the revision and the supported operation schemas, then `studio_draft_apply` for a coherent undo step. Use `studio_catalog_search` to find an actual transition ID only when an effect is warranted. For a continuity failure, first consider a clean cut, valid coverage, trim or regenerated neighboring-frame-aware clip; a dissolve is not a universal repair.

Inspect the picture and sound on both sides, a few frames around the cut, and the effect in context. Prefer the least intrusive join that communicates the story. Protect an accepted edit unless a change is requested.
