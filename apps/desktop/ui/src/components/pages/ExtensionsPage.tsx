// The rail's Plugins and skills page: what new sessions get beyond Leeway's own tools. The skills the agent is told
// about (the person's own, a project's, and those workbenches and plugins bring), the plugins with a switch each, and
// the installed workbenches. Adding and removing plugins and workbenches is in Settings.
import { Puzzle, Sparkles, SquareSlash, Wrench } from "lucide-react";
import { useEffect, useState, type ReactNode } from "react";
import { Button } from "@/components/ui/button";
import { Tag } from "@/components/ui/misc";
import { Switch } from "@/components/ui/switch";
import { plural } from "@/lib/format";
import { invoke } from "@/lib/transport";
import type { Catalog } from "@/lib/types";
import { openSettings, saveSettings, showPage, useApp } from "@/store/app";
import { toast } from "@/store/toast";
import { BackToChat, PageHead, PageWrap, SearchBox } from "./common";

type SkillRow = { name: string; description: string; path: string; model_invocation: boolean; kind: string; from: string };
type Skills = { workdir: string; skills: SkillRow[]; dirs: string[] };
type Installed = { id: string; version?: string | null; format: string; enabled: boolean; summary?: { description?: string; format_label?: string; skills?: string[]; commands?: string[]; mcp_servers?: string[] } | null };

const ORIGIN: Record<string, string> = { yours: "Yours", project: "This project", workbench: "Workbench", plugin: "Plugin", other: "Other" };

function origin(s: SkillRow) {
  const word = ORIGIN[s.kind] || s.kind;
  return s.from ? `${word}: ${s.from}` : word;
}

// Start a message with the skill's slash command in the chat.
function startWithSkill(name: string) {
  const s = useApp.getState();
  showPage(null);
  useApp.setState({ draft: `/${name} `, focusInput: s.focusInput + 1 });
}

export function ExtensionsPage() {
  const info = useApp((s) => s.info);
  const [skills, setSkills] = useState<Skills | null>(null);
  const [plugins, setPlugins] = useState<Installed[] | null>(null);
  const [benches, setBenches] = useState<Catalog | null>(null);
  const [query, setQuery] = useState("");
  const [busy, setBusy] = useState(false);

  const load = async () => {
    const [k, p, w] = await Promise.all([
      invoke<Skills>("list_skills").catch((e) => ({ workdir: "", skills: [], dirs: [], error: String(e) }) as Skills),
      invoke<{ installed: (Installed & { project_only?: boolean })[] }>("plugin_market", { action: "list", args: {} }).then((d) => d.installed.filter((r) => !r.project_only)).catch(() => [] as Installed[]),
      invoke<Catalog>("list_workbenches").catch(() => null),
    ]);
    setSkills(k);
    setPlugins(p);
    setBenches(w);
  };
  useEffect(() => {
    void load();
  }, []);

  const q = query.trim().toLowerCase();
  const has = (...t: (string | null | undefined)[]) => !q || t.some((x) => (x || "").toLowerCase().includes(q));
  const skillRows = (skills?.skills || []).filter((s) => has(s.name, s.description, s.from));
  const builtIn = (info?.plugins || []).filter((p) => has(p.name, p.description));
  const on = new Set(info?.settings.plugins || []);
  const market = (plugins || []).filter((p) => has(p.id, p.summary?.description));
  const installedBenches = (benches?.workbenches || []).filter((w) => w.installed && has(w.title, w.name, w.summary));

  const run = async (fn: () => Promise<unknown>, done?: string) => {
    setBusy(true);
    try {
      await fn();
      if (done) toast(done);
    } catch (e) {
      toast(String(e), 8000);
    } finally {
      await load();
      setBusy(false);
    }
  };

  const toggleBuiltIn = (name: string) =>
    run(async () => {
      const s = useApp.getState().info?.settings;
      if (!s) return;
      const list = s.plugins || [];
      await saveSettings({ ...s, plugins: list.includes(name) ? list.filter((x) => x !== name) : [...list, name] }, {});
    }, "Saved. New sessions use it.");

  return (
    <PageWrap>
      <BackToChat />
      <PageHead
        title="Plugins and skills"
        sub={<p className="m-0 text-[12.5px] text-text-3">What new sessions get beyond Leeway's own tools.</p>}
      >
        <Button onClick={() => void openSettings("plugins")}>
          <Puzzle />
          Add plugins
        </Button>
      </PageHead>
      <SearchBox value={query} onChange={setQuery} label="Search skills and plugins" />

      <Group
        icon={<Sparkles />}
        title="Skills"
        count={skills ? skillRows.length : null}
        help={
          <>
            The agent is told each skill's name and reads its SKILL.md when a task fits. Type <code className="font-code text-[12px]">/name</code> to use one
            yourself. Your own go in <code className="font-code text-[12px]">{skills?.dirs[0] || "~/.leeway/skills"}</code>, a project's in its{" "}
            <code className="font-code text-[12px]">.agents/skills</code>.
          </>
        }
      >
        {skills && !skillRows.length && <Nothing>{q ? "No skill matches." : "No skills yet."}</Nothing>}
        {skillRows.map((s) => (
          <Row
            key={s.path}
            title={<span className="font-code text-[12.5px]">/{s.name}</span>}
            tags={
              <>
                <Tag>{origin(s)}</Tag>
                {!s.model_invocation && <Tag title="Its SKILL.md keeps it for you: the agent isn't told about it">Only by /{s.name}</Tag>}
              </>
            }
            text={s.description}
            action={
              <Button size="sm" variant="ghost" onClick={() => startWithSkill(s.name)}>
                <SquareSlash />
                Use
              </Button>
            }
          />
        ))}
      </Group>

      <Group
        icon={<Puzzle />}
        title="Plugins"
        count={plugins ? market.length + builtIn.length : null}
        help="Plugins add tools, skills, commands and MCP servers. Switching one off keeps it installed; new sessions go without it."
      >
        {plugins && !market.length && !builtIn.length && <Nothing>{q ? "No plugin matches." : "No plugins installed yet."}</Nothing>}
        {market.map((p) => {
          const s = p.summary || {};
          const bits = [
            s.skills?.length ? plural(s.skills.length, "skill", "skills") : "",
            s.commands?.length ? plural(s.commands.length, "command", "commands") : "",
            s.mcp_servers?.length ? plural(s.mcp_servers.length, "MCP server", "MCP servers") : "",
          ].filter(Boolean);
          return (
            <Row
              key={p.id}
              title={p.id}
              tags={
                <>
                  <Tag>{s.format_label || p.format}</Tag>
                  {p.version && <span className="text-[12px] text-text-3">v{p.version}</span>}
                </>
              }
              text={[s.description, bits.join(", ")].filter(Boolean).join(" · ")}
              action={
                <Switch
                  label={`${p.id} on for new sessions`}
                  on={p.enabled}
                  disabled={busy}
                  onChange={() => void run(() => invoke("plugin_market", { action: "set_enabled", args: { id: p.id, enabled: !p.enabled } }))}
                />
              }
            />
          );
        })}
        {builtIn.map((p) => (
          <Row
            key={`built-in/${p.name}`}
            title={p.name}
            tags={<Tag>Leeway plugin</Tag>}
            text={p.description}
            action={<Switch label={`${p.name} on for new sessions`} on={on.has(p.name)} disabled={busy} onChange={() => void toggleBuiltIn(p.name)} />}
          />
        ))}
      </Group>

      <Group
        icon={<Wrench />}
        title="Workbenches"
        count={benches ? installedBenches.length : null}
        help="A workbench brings tools, skills and side panels for one kind of work. Its panels sit on the rail beside a session."
        more={
          <Button size="sm" variant="ghost" onClick={() => void openSettings("workbenches")}>
            Manage
          </Button>
        }
      >
        {benches && !installedBenches.length && <Nothing>{q ? "No workbench matches." : "No workbench installed."}</Nothing>}
        {installedBenches.map((w) => (
          <Row
            key={w.name}
            title={w.title || w.name}
            tags={w.version ? <span className="text-[12px] text-text-3">v{w.version}</span> : null}
            text={[w.summary || w.description, (w.panels || []).length ? `Panels: ${(w.panels || []).map((p) => p.title).join(", ")}` : ""].filter(Boolean).join(" · ")}
          />
        ))}
      </Group>
    </PageWrap>
  );
}

function Group({ icon, title, count, help, more, children }: { icon: ReactNode; title: string; count: number | null; help: ReactNode; more?: ReactNode; children: ReactNode }) {
  return (
    <section className="flex flex-col gap-2">
      <div className="flex items-center gap-2 [&_svg]:size-4 [&_svg]:text-text-3">
        {icon}
        <h2 className="m-0 text-[15px] font-semibold">{title}</h2>
        {count != null && <span className="text-[12.5px] text-text-3">{count}</span>}
        <span className="flex-1" />
        {more}
      </div>
      <p className="m-0 text-[12.5px] leading-normal text-text-2">{help}</p>
      <div className="flex flex-col overflow-hidden rounded-md border border-border">{count == null ? <Nothing>Loading…</Nothing> : children}</div>
    </section>
  );
}

function Row({ title, tags, text, action }: { title: ReactNode; tags?: ReactNode; text?: string; action?: ReactNode }) {
  return (
    <div className="flex items-center gap-3 border-b border-border bg-bg px-3.5 py-2.5 last:border-b-0">
      <div className="flex min-w-0 flex-1 flex-col gap-0.5">
        <div className="flex min-w-0 flex-wrap items-center gap-2">
          <strong className="text-[13.5px] font-semibold">{title}</strong>
          {tags}
        </div>
        {text && <span className="text-[12.5px] leading-snug text-text-2">{text}</span>}
      </div>
      {action}
    </div>
  );
}

const Nothing = ({ children }: { children: ReactNode }) => <p className="m-0 bg-bg px-3.5 py-3 text-[12.5px] text-text-3">{children}</p>;
