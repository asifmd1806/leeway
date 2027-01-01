# Spaces, Coordinator, and compatibility

This implementation supersedes the old immutable-mode draft (#374). A Space is a human-owned Project with its existing stable ID, description, selected machine and working folder. It has one designated primary Coordinator conversation **and** ordinary user-created conversations; there is no mode or ownership selector. Independent Bots are not Spaces, and retain their existing identities, purposes, routines, memory, permissions and chats. Existing Channels remain available through their legacy navigation and original storage.

## Primary lifecycle

For a supported local Project, the backend exposes a deterministic reserved primary session ID in the project row. Opening the primary materializes that ID under a cross-process reservation, then resumes the same session. A new local Space attempts to open its primary after the project and selected resources have been saved. If opening fails, the Space remains created once; it can be opened later. Existing project rows do not need to be rewritten or sessions converted. No user message, paid model request or background agent is started merely by allocating the primary.

The primary uses a scoped internal Coordinator prompt, live Space name/objective, the selected project context, normal approvals and existing thread tools, where available. It is not a synthetic Bot and cannot acquire Bot authority or silently enroll Bots. Its objective is user-owned context, not authorization. Informational updates need not create tasks. The UI distinguishes completion from a thread's last response. Ordinary sessions, forks and child execution remain ordinary sessions; they do not inherit the primary role. Archive and delete guards protect the primary while its Space exists. Removing a Space retains its existing conversations/files under existing removal semantics.

## Creation and resource boundaries

The four-stage local setup captures name/objective, machine/folder, installed workbench, and a selected local resource inventory. Directory skills are shown according to the chosen folder's existing configuration; currently inherited machine defaults are labeled read-only. The explicit plugin choices are limited to valid, already installed, enabled, Space-scoped plugins; selection is persisted together with project creation and does not modify global settings or grant new tool/credential authority. No resources are automatically installed.

Remote Projects can continue their legacy creation and ordinary conversation flows. Remote primary sessions and creation-time resource inventory/selection are not yet supported: the UI reports the limitation and never substitutes the local machine's resources. Remote placement and existing ordinary-session configuration remain governed by the existing host protocols; this is not a new cross-machine isolation guarantee. Masking inherited global resources and explicit per-skill enablement would need a separate resource policy contract. No automatic channel conversion, history rewrite, host move or destructive migration is included.

## UX stack

The Space list and primary/background/ordinary session rows adapt existing native app navigation instead of introducing a parallel navigation store. Project detail pages and legacy Channels remain available. The companion floating Workspace Tools change is reviewable separately; the selected top-right floating dock is the only new resource affordance in an active conversation. It uses actual project-scoped resource APIs, closes on context change, and leaves the transcript and draft in place. Unsupported provider/host operations are explicitly unavailable, not simulated.

Acceptance: reopening the reserved primary returns the same ID; a newly created Space with a failed primary open is not created twice; normal sessions and existing Bots/Channels remain accessible; the Coordinator role does not leak into ordinary sessions; resource selection uses the chosen local machine/folder; no remote fallback; switching Space while reading a resource cannot display the previous Space's result.
