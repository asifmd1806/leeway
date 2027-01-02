// Settings > Skills: the skills every new session is told about, including bundled defaults, your own and those the plugins bring. A project's
// own skills (and its workbench's) are on that project's page, under Skills.
import { Search } from "lucide-react";
import { useEffect, useState } from "react";
import { OpenFolderButton } from "@/components/ui/misc";
import { plural } from "@/lib/format";
import { invoke } from "@/lib/transport";

type SkillRow = {
  name: string;
  description: string;
  path: string;
  model_invocation: boolean;
  kind: string;
  from: string;
};
type Skills = { workdir: string; skills: SkillRow[]; dirs: string[] };

const ORIGIN: Record<string, string> = { builtin: "Built-in", yours: "Yours", other: "Other" };

const origin = (s: SkillRow) => s.from || ORIGIN[s.kind] || s.kind;

export function SkillsPane() {
  const [data, setData] = useState<Skills | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [query, setQuery] = useState("");
  useEffect(() => {
    invoke<Skills>("list_skills")
      .then(setData)
      .catch((e) => setError(String(e)));
  }, []);

  const q = query.trim().toLowerCase();
  const all = (data?.skills || []).filter((s) => s.kind !== "project" && s.kind !== "workbench");
  const shown = all.filter(
    (s) => !q || [s.name, s.description, s.from].some((x) => (x || "").toLowerCase().includes(q)),
  );
  const own = data?.dirs[0];

  return (
    <div className="flex flex-col gap-3">
      <div className="flex items-center gap-2">
        <label className="flex min-w-[200px] flex-1 items-center gap-[7px] rounded-sm border border-border-strong bg-bg px-[9px] text-text-3 focus-within:border-text">
          <Search className="size-4 shrink-0" />
          <input
            type="search"
            value={query}
            placeholder="Search skills"
            aria-label="Search skills"
            spellCheck={false}
            onChange={(e) => setQuery(e.target.value)}
            className="flex-1 border-0 bg-transparent py-[7px] text-text outline-none"
          />
        </label>
        {own && <OpenFolderButton path={own} label="Open your skills folder" />}
        {data && <span className="shrink-0 text-[12px] text-text-3">{plural(shown.length, "skill", "skills")}</span>}
      </div>
      <div className="flex flex-col overflow-hidden rounded-md border border-border">
        {error ? (
          <p className="m-0 px-4 py-6 text-center text-[12.5px] text-text-2">{error}</p>
        ) : !data ? (
          <p className="m-0 px-4 py-6 text-center text-[12.5px] text-text-3">Loading…</p>
        ) : !shown.length ? (
          <p className="m-0 px-4 py-6 text-center text-[12.5px] text-text-3">
            {q ? "No skill matches." : "No skills."}
          </p>
        ) : (
          shown.map((s) => (
            <div
              key={s.path}
              className="flex min-w-0 flex-col gap-0.5 border-b border-border bg-bg px-4 py-2.5 last:border-b-0"
            >
              <span className="flex min-w-0 items-baseline gap-2">
                <strong className="truncate font-code text-[13px]">/{s.name}</strong>
                <span className="min-w-0 truncate text-[11.5px] text-text-3">{origin(s)}</span>
              </span>
              {s.description && <span className="truncate text-[12.5px] text-text-2">{s.description}</span>}
            </div>
          ))
        )}
      </div>
    </div>
  );
}
