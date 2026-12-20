import { shortcutLabel } from "@/lib/shortcuts";
import { IS_MAC } from "@/lib/transport";
import type { TerminalInfo } from "@/lib/types";
import { TermView } from "./TermView";

export const TERMINAL_KEY = shortcutLabel("terminal", IS_MAC);

// The terminals in the side panel, each in a tab of its own (every session's Terminal view opens them). All
// of them stay mounted while the panel shows, the ones in other tabs hidden, so each keeps its screen and scrollback;
// terminals belong to the backend, so they keep running with no panel, and a view filled again from a terminal's
// buffer picks up where it was.
export function TerminalsLayer({ list, shown }: { list: TerminalInfo[]; shown: number | null }) {
  if (!list.length) return null;
  return (
    <section
      aria-label="Terminals"
      className="absolute inset-0 bg-bg"
      style={{ display: shown == null ? "none" : undefined }}
    >
      {list.map((t) => (
        <TermView key={t.id} t={t} visible={t.id === shown} />
      ))}
    </section>
  );
}
