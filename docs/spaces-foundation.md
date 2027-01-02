# Spaces: independent workspaces

A Space is a human-owned, machine-bound workspace with one stable Primary conversation and ordinary user-created conversations. It is not a Project alias or a Bot. There is no mode selector. Bots retain their independent identities, purpose, permissions, routines and conversations.

## Storage and ownership

New Spaces are stored in `~/.leeway/spaces.json` with stable `space-` identities. Their resource data and memory live under `~/.leeway/spaces/<id>/`, and Space-specific archive, pin and transcript preferences live in the Space store. Session metadata and schedule configuration explicitly identify a Space with a separate `space` field. A Space owner and Project owner are mutually exclusive; an ordinary standalone session has neither. Resource selection, artifact/canvas visibility, memory and scheduled work use that typed owner, not folder/name heuristics or a generated Project record.

The retired Channel routes/runtime are removed. Old Channel records and their hidden interaction-session files are not loaded into the new app experience. Old human Project records and conversations are not imported, converted, rewritten or reclassified as standalone sessions. They are not presented in the default Space/conversation UI. Existing files are not deleted as a side effect of this change.

Some explicit Project APIs and `projects.json` remain for autonomous Bots and existing direct remote/CLI workbench plumbing. They do not supply Space identities or resources. Retiring the remaining direct Project/CLI interfaces or changing Bot storage is separate work. No live-data migration is performed.

## Primary lifecycle

A local Space reserves its own deterministic Primary session ID. Opening creates it once under a cross-process reservation and subsequently reopens that same session. It cannot adopt another session with the reserved name. Nothing is sent, no paid model request made and no background agent started merely by opening it. Failure to open does not create another Space.

The Primary has a scoped built-in Coordinator prompt with the Space's objective, normal approvals and existing thread tools. It is not a Bot and does not enroll or assume Bot authority. Informational messages need not create background tasks. Ordinary sessions and copied conversations retain their Space identity but not the Primary role. Primary archive/delete guards protect the reservation while the Space exists. Removing a Space leaves its data and sessions on disk without silently reclassifying them.

## Creation and resources

The four-stage creation flow captures the name and objective, selected machine and working folder, installed workbench, and explicitly selected local skills and plugins. New Spaces attach no optional resources by default, including the bundled browser and computer-use skills. The catalog lists selectable skills and enabled valid installed plugins; selecting a machine-wide installed plugin attaches it only to this Space and never changes its global flag. Skill references identify the chosen source and lexical catalog path; unavailable or externally linked skill files are not substituted by a different same-named skill. Selected skill and plugin identities persist atomically with the Space record. Explicitly configured Space MCP servers and intrinsic capabilities of the selected workbench remain available. Existing Spaces retain their explicit attachments, but do not import previously inherited resources. The installed plugin bundle can be shared, but its writable Space data directory is separate from other Spaces and global plugin data. Machine, working folder and workbench remain fixed for a Space. Space Settings may update the model and explicit attachments. Active work or approvals prevent resource changes, and retained idle desktop workers refresh resources before their next command. A CLI resume holds the Space execution claim until the session closes. Provider configuration, essential tools, approval/sandbox policy and repository AGENTS.md guidance remain available. An unavailable explicit model does not silently substitute another provider/model. Reopening an existing Primary retains the saved model.

Remote Space creation and Primary execution remain unavailable, as before. A remote machine cannot be substituted by the local machine's inventory or a shadow Project. Existing explicit remote Bot/Project/standalone workflows remain separate. Directory-local configuration and machine settings retain their documented meanings; a Space is an ownership boundary, not an operating-system credential sandbox.

The floating Workspace Tools dock loads actual Space-owned resources and opens the chosen item directly; Settings is a modal. Its scope changes when the active Space changes. The UI does not invent preview data, mount a second session or discard the conversation draft when switching resources.

Acceptance: a fresh Space works without reading any old Project conversation; Primary reopens under one ID; ordinary and background sessions inherit Space ownership without Primary role; Bot and standalone scopes remain separate; memory/artifact/canvas access cannot cross Space ownership; invalid/deleted Space fails closed; no remote fallback; no legacy-data deletion or migration.
