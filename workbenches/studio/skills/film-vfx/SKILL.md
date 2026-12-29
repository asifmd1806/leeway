---
name: film-vfx
description: Plan motivated VFX, compositing, matte/keying, layering, cleanup, motion graphics, tracking, integration and honest verification of available effects.
---

# Visual effects and compositing

Use effects to communicate story or remedy a specific visible problem, not to hide weak direction. First decide the desired result, what existing footage to preserve, and whether a simpler practical shot or edit would work.

## Plan integration
- Break the image into foreground, subject, background, atmosphere and necessary effect layers. Identify occlusions, matte edges, perspective, depth, motion, lighting, shadows, reflections, grain, blur and color relationships. Define the frame range to alter and what must stay unchanged.
- Keying/mattes isolate elements; inspect fine edges, transparency, spill and motion. Masking can hide/reveal an area if supported. Tracking should attach an element to the intended movement; do not treat a static placement or prompt as an actual track. Plan match-moving or stabilization only if the actual tool supports it.
- Composite with correct scale, vanishing lines, light/shadow direction, color, motion blur, edge softness and believable contact. For cleanup, identify the exact defect, preserve identity and neighboring approved frames. Avoid fake floating elements and inconsistent shadows.
- For titles or graphic elements, use film-storyboard and motion-graphics skills; establish readable hierarchy, safe areas and timing. Use deliberate animation/easing; don't assume every catalog effect supports every parameter.
- Read actual operation schemas with studio_draft_query and find installed effects using studio_catalog_search. Inspect before applying, then use studio_draft_apply in a coherent undo step. Current rendering may omit unsupported effect clips; report what studio_look or export says was left out. Never invent tracking, segmentation, rotoscoping, cleanup or model APIs.

## Verify
Inspect at normal speed plus start/middle/end, edges, occlusions, tracking drift, flicker, contact and joins; compare a clean frame to the original. Verify effect remains in the exported result rather than merely in the plan. Keep a simpler fallback or preserve originals when a tool is unavailable. Coordinate film-cinematography, film-lighting-art, film-continuity and film-editing.
