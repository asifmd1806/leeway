# UI quality audit and reusable patterns

Scope: frequent desktop/browser UI (rail, shared page headings, bots, task panel and board, channels/thread/composer, settings). Preserve navigation, appearance choices, data and actions. The baseline and revision were rendered with fictional fixture data at the same viewport; the task board was rendered in isolation.

| Severity | Finding | Change |
| --- | --- | --- |
| High | Selected channel is almost indistinguishable from surrounding dark surfaces, and focus on text fields is subtle. | Use the existing selected surface token and a shared focus-within field pattern, including search and channel composer. |
| High | Three panes compete for width at medium sizes; page search and card minimums can overflow narrow screens. | Thread replaces main channel below the large breakpoint, list remains accessible; wrapping actions and min-width-safe grid/search. |
| Medium | Bot card metadata and footers drift vertically depending on description length. | Align metadata and footer through flex spacing; common card padding. |
| Medium | Thread and channel headers, message inset, and composers have competing edges. | Same 64px minimum header and 16px inset; matching avatar shape, timestamp scale and composer margins. |
| Medium | Board column height, typography and clipped status timestamps reduce scanability. | Consistent column gutters and height, stronger headers, wrapped metadata and inset task focus. |
| Low | Rail, shared page spacing and settings row rhythm use arbitrary half steps. | Normalize high-frequency gaps and padding; preserve compact toolbar and icon geometry where appropriate. |

## Rules

- Use Tailwind's existing 4px base spacing: 4px for tight grouping, 8px for controls/metadata, 12px for card interiors and local clusters, 16px for pane insets, 24px for sections, 32px for page padding. Use exceptions for icon geometry and fine optical alignment only.
- Page title: shared `text-page-title` (22px/1.25, 600, slightly tightened). Subsection headers: roughly 14–16px/600; body and card labels 13–14px; secondary metadata 12px. Keep configured UI/chat/code font preferences.
- Reuse `bg`, `side`, `surface`, `surface-2`, `text-2`, `text-3` and existing border/accent tokens. Keep 6px control, 10px card and 14px larger-composer radii; avoid new hard-coded colors. `control-field` sets consistent border/background and accented focus, applied to the input or its containing control.
- Preserve visible selected, hover, disabled and focus states in both appearance modes. Prefer intrinsic wrapping and local scrolling to clipping. Do not encode meaning in color alone.

## Implementation
- `styles/index.css`, `pages/common.tsx`: shared typography, fields and page layout.
- `pages/BotsPage.tsx`, `pages/BotPage.tsx`, `bots/BotTasks.tsx`: card/grid, details and task table/board.
- `pages/ChannelsPage.tsx`: aligned thread and composer, responsive layout and clear active channel.
- `shell/Rail.tsx`, `shell/railParts.tsx`, `settings/parts.tsx`: rhythm in navigation and settings.

Remaining: detailed audit of editor/workbench-specific surfaces, transcript rich content, all palettes and all native window/accessibility combinations; no measured contrast certification. Chat composer intentionally retains its specialized pill style and interaction model. This is a targeted improvement, not a global redesign.
