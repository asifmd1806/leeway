import { useEffect, useState } from "react";
import { invoke } from "@/lib/transport";
import type { Catalog } from "@/lib/types";

// Both creation dialogs use the same installed-workbench list and the same fallback when the catalog is unavailable.
export function useInstalledWorkbenchChoices() {
  const [rows, setRows] = useState<{ name: string; title: string; summary?: string }[] | null>(null);
  useEffect(() => {
    let live = true;
    invoke<Catalog>("list_workbenches")
      .then((c) => {
        if (live)
          setRows(
            c.workbenches
              .filter((r) => r.installed)
              .map((r) => ({ name: r.name, title: r.title || r.name, summary: r.summary })),
          );
      })
      .catch(() => {
        if (live) setRows([]);
      });
    return () => {
      live = false;
    };
  }, []);
  const options = [{ value: "", label: "None" }, ...(rows || []).map((r) => ({ value: r.name, label: r.title }))];
  return { rows, options };
}
