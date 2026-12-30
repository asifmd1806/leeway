# Spaces: compatibility foundation (draft)

This first change deliberately does not replace the Projects or Channels navigation, run a Coordinator, or move data. It establishes the creation-time mode contract before changing execution.

| Mode | Intended behavior | This draft |
| --- | --- | --- |
| Collaborative | Human-led; separate user-created conversations, shared project memory, context, canvases and artifacts. | Existing project behavior, explicit immutable mode for new spaces. |
| Managed | One primary conversation for the objective; built-in coordination, background tasks/routines, and independent specialist bots invoked when useful. | Reserved schema and explanatory preview only; creation is rejected until the runtime exists. No user-selectable coordinator or bot membership. |

## Persistence and compatibility

- Keep project IDs, session metadata, work folders, and `projects/ID` memory and artifacts unchanged. A non-bot project saved before this change has no `space_mode`; it is read as Collaborative without rewriting the record. Newly created spaces persist a mode. Bots are independent and do not have one.
- `create_space` requires an explicit `space_mode`; invalid, missing, null, unsupported Managed, or bot drafts fail before persistence. `update_project` rejects mode change or removal even if combined with other changes; same mode is idempotent. The new wizard never selects a mode automatically and never offers Managed creation while it is unimplemented.
- `create_project` is a **legacy compatibility path** for pre-Spaces clients and older host relays. Its known semantics are Collaborative; all new non-bot records created through it explicitly persist Collaborative. It cannot create a Managed space. New UI creation uses `create_space`. A host counterpart with no mode is legacy Collaborative; incompatible modes cannot be silently adopted. Remote bot creation is unchanged.
- Legacy Channels stay in `bot-channels.json`, which contains their participants, message/reply trees and durable delivery receipts. Hidden channel interactions and ordinary tasks are linked to that data. It is not equivalent to a Managed conversation; do not collapse, delete or reassign those records. Preserve legacy Channels through a compatibility adapter until their migration is designed and approved.

## Followups in dependency order

1. **Conversation lifecycle:** add a stable per-space primary conversation invariant and transactional create/resume for Managed; Collaborative remains user-led. Define how old project sessions and legacy Channels are presented without converting them automatically.
2. **Built-in orchestration:** implement objective-driven, scoped internal coordinator behavior, specialist selection/communication, dependency-aware task/routine lifecycle, durable outcome reports and current authorization. Determine runtime identity/location and host compatibility before enabling Managed creation. This is not a user-created bot role.
3. **Shared surfaces and navigation:** replace Projects/Channels navigation with Spaces; mode-specific conversation views, task/artifact/memory panels, read-only legacy compatibility and explicit data migration only after review.
4. **Verification:** test primary uniqueness across races/restarts, task and permission boundaries, mode-specific runtime behavior, host compatibility, and migration of actual synthetic legacy records. Enable the Managed card only when those invariants are implemented.

Neither an existing space's mode nor a bot's identity should change just because the app is upgraded.
