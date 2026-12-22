// The Security workbench's Engagement (view "engagement", the app's own; store/security.ts): the project's targets,
// scope and rules of engagement on one page. The person edits it with Edit; the agent reads it and adds targets, and
// Leeway stops any of its tool calls that names a target outside it.
import { Ban, Check, Clock, Pencil, Plus, X } from "lucide-react";
import { useEffect, useState, type ReactNode } from "react";
import { Button } from "@/components/ui/button";
import { Caption, Empty } from "@/components/ui/misc";
import { Select } from "@/components/ui/select";
import { cn } from "@/lib/cn";
import { useApp } from "@/store/app";
import {
  blank,
  KIND_LABEL,
  loadEngagement,
  saveEngagement,
  useSec,
  type Engagement,
  type Target,
  type TargetKind,
} from "@/store/security";
import { toast } from "@/store/toast";

export function EngagementView() {
  const e = useSec((s) => s.engagement);
  const error = useSec((s) => s.error);
  const project = useApp((s) => s.projectId);
  const [editing, setEditing] = useState<Engagement | null>(null);

  useEffect(() => {
    setEditing(null);
    void loadEngagement();
  }, [project]);

  if (!project)
    return (
      <Pad>
        <Empty>An engagement belongs to a project. Open a chat in a security project to see its engagement.</Empty>
      </Pad>
    );
  if (error && !e)
    return (
      <Pad>
        <Empty>{error}</Empty>
      </Pad>
    );
  if (!e)
    return (
      <Pad>
        <Empty>Loading…</Empty>
      </Pad>
    );
  if (editing) return <EngagementForm start={editing} version={e.version} onDone={() => setEditing(null)} />;
  if (blank(e))
    return (
      <Pad>
        <Empty>
          Add the engagement's targets, scope and rules. The agent works only on the targets marked in scope.
        </Empty>
        <Button variant="primary" size="sm" className="mt-3" onClick={() => setEditing(structuredClone(e))}>
          <Pencil /> Fill in the engagement
        </Button>
      </Pad>
    );
  return <EngagementPage e={e} onEdit={() => setEditing(structuredClone(e))} />;
}

const Pad = ({ children }: { children: ReactNode }) => (
  <div className="h-full overflow-y-auto px-4 pb-4 pt-3">{children}</div>
);

function Section({ title, children }: { title: string; children: ReactNode }) {
  return (
    <section className="flex flex-col gap-2">
      <Caption>{title}</Caption>
      {children}
    </section>
  );
}

// "8 to 19 Dec 2026" from two YYYY-MM-DD dates (either may be missing).
const MONTHS = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"];
function dateRange(a: string, b: string): string {
  const parse = (d: string) => {
    const m = /^(\d{4})-(\d{2})-(\d{2})$/.exec(d);
    return m ? { y: m[1], m: MONTHS[Number(m[2]) - 1] || m[2], d: String(Number(m[3])) } : null;
  };
  const x = parse(a);
  const y = parse(b);
  const full = (p: { y: string; m: string; d: string }) => `${p.d} ${p.m} ${p.y}`;
  if (x && y) {
    if (x.y === y.y && x.m === y.m) return `${x.d} to ${full(y)}`;
    if (x.y === y.y) return `${x.d} ${x.m} to ${full(y)}`;
    return `${full(x)} to ${full(y)}`;
  }
  if (x) return `From ${full(x)}`;
  if (y) return `Until ${full(y)}`;
  return [a, b].filter(Boolean).join(" to ");
}

function EngagementPage({ e, onEdit }: { e: Engagement; onEdit: () => void }) {
  const sub = [e.client, dateRange(e.starts, e.ends), e.type].filter(Boolean);
  const contacts = e.contacts.filter((c) => c.name);
  return (
    <div className="h-full overflow-y-auto">
      <div className="flex flex-col gap-5 px-4 pb-5 pt-3">
        <div className="flex flex-col gap-1">
          <div className="flex items-start gap-2">
            <h3 className="m-0 min-w-0 flex-1 text-[15px] font-semibold [overflow-wrap:anywhere]">
              {e.name || "Engagement"}
            </h3>
            <Button size="sm" onClick={onEdit}>
              <Pencil /> Edit
            </Button>
          </div>
          {!!sub.length && <div className="text-[12.5px] text-text-2">{sub.join(" · ")}</div>}
          {e.window && (
            <div className="flex items-start gap-1.5 text-[12.5px] text-text-2 [&_svg]:mt-[3px] [&_svg]:size-3 [&_svg]:shrink-0">
              <Clock />
              <span>{e.window}</span>
            </div>
          )}
        </div>

        <Section title="Targets">
          {e.targets.length ? (
            <div className="overflow-hidden rounded-md border border-border" role="table" aria-label="Targets">
              {e.targets.map((t, i) => (
                <TargetRow key={i} t={t} />
              ))}
            </div>
          ) : (
            <Empty>No targets yet.</Empty>
          )}
        </Section>

        {e.scope && (
          <Section title="Scope">
            <p className="m-0 whitespace-pre-wrap text-[13px] leading-[1.55] text-text-2">{e.scope}</p>
          </Section>
        )}

        {(!!e.allowed.length || !!e.not_allowed.length || e.rules) && (
          <Section title="Rules of engagement">
            {(!!e.allowed.length || !!e.not_allowed.length) && (
              <div className="grid grid-cols-2 gap-2.5">
                <RuleBox title="Allowed" icon={<Check />} items={e.allowed} mark={<Check />} />
                <RuleBox title="Not allowed" icon={<Ban />} items={e.not_allowed} mark={<X />} />
              </div>
            )}
            {e.rules && <p className="m-0 whitespace-pre-wrap text-[13px] leading-[1.55] text-text-2">{e.rules}</p>}
          </Section>
        )}

        {(!!contacts.length || e.authorisation) && (
          <Section title="Contacts and authorisation">
            {!!contacts.length && (
              <div className="grid grid-cols-[auto_minmax(0,1fr)] gap-x-4 gap-y-1 text-[13px]">
                {contacts.map((c, i) => (
                  <div key={i} className="contents">
                    <span className="text-text-3">{c.role || "Contact"}</span>
                    <span className="[overflow-wrap:anywhere]">{c.name}</span>
                  </div>
                ))}
              </div>
            )}
            {e.authorisation && (
              <p className="m-0 whitespace-pre-wrap text-[13px] leading-[1.55] text-text-2">{e.authorisation}</p>
            )}
          </Section>
        )}
      </div>
    </div>
  );
}

// A host name, URL, range or repository that may wrap only after its dots, slashes and colons, not mid-word.
export function breakable(v: string): ReactNode[] {
  // Not a lookbehind split: older Safari (the oldest webview the app supports) can't parse one.
  const out: ReactNode[] = [];
  v.split(/([./:])/).forEach((part, i) => {
    out.push(part);
    if (i % 2) out.push(<wbr key={i} />);
  });
  return out;
}

function TargetRow({ t }: { t: Target }) {
  const sub = [KIND_LABEL[t.kind] || t.kind, t.notes].filter(Boolean).join(" · ");
  return (
    <div
      role="row"
      className={cn(
        "flex items-start gap-2.5 border-b border-border px-3 py-2 last:border-b-0",
        !t.in_scope && "bg-surface",
      )}
    >
      <span role="cell" className="min-w-0 flex-1">
        <span
          className={cn("block font-code text-[12.5px] [overflow-wrap:break-word]", !t.in_scope && "text-text-3")}
          title={t.value}
        >
          {breakable(t.value)}
        </span>
        <span className="block text-[11.5px] text-text-3 [overflow-wrap:anywhere]">{sub}</span>
      </span>
      <span role="cell" className="shrink-0 pt-px">
        {t.in_scope ? (
          <span className="whitespace-nowrap rounded-full border border-invert bg-invert px-2 py-px text-[11px] font-semibold text-invert-text">
            In scope
          </span>
        ) : (
          <span className="inline-flex items-center gap-1 whitespace-nowrap rounded-full border border-border-strong px-2 py-px text-[11px] font-semibold text-text-2 [&_svg]:size-[11px]">
            <Ban /> Out of scope
          </span>
        )}
      </span>
    </div>
  );
}

function RuleBox({ title, icon, items, mark }: { title: string; icon: ReactNode; items: string[]; mark: ReactNode }) {
  return (
    <div className="flex min-w-0 flex-col gap-1.5 rounded-md border border-border p-2.5">
      <h5 className="m-0 flex items-center gap-1.5 text-[12.5px] font-semibold [&_svg]:size-[13px]">
        {icon}
        {title}
      </h5>
      {items.length ? (
        items.map((r, i) => (
          <div
            key={i}
            className="flex gap-1.5 text-[12.5px] text-text-2 [&_svg]:mt-[3px] [&_svg]:size-3 [&_svg]:shrink-0"
          >
            {mark}
            <span className="min-w-0 [overflow-wrap:anywhere]">{r}</span>
          </div>
        ))
      ) : (
        <span className="text-[12.5px] text-text-3">None listed</span>
      )}
    </div>
  );
}

const KINDS = Object.keys(KIND_LABEL) as TargetKind[];
const lines = (s: string) =>
  s
    .split("\n")
    .map((l) => l.trim())
    .filter(Boolean);

function EngagementForm({ start, version, onDone }: { start: Engagement; version: number; onDone: () => void }) {
  const [e, setE] = useState<Engagement>(start);
  const [allowed, setAllowed] = useState(start.allowed.join("\n"));
  const [notAllowed, setNotAllowed] = useState(start.not_allowed.join("\n"));
  const [contacts, setContacts] = useState(
    start.contacts.map((c) => (c.role ? `${c.name}, ${c.role}` : c.name)).join("\n"),
  );
  const [saving, setSaving] = useState(false);
  const set = <K extends keyof Engagement>(k: K, v: Engagement[K]) => setE((x) => ({ ...x, [k]: v }));
  const setTarget = (i: number, t: Partial<Target>) =>
    set(
      "targets",
      e.targets.map((x, j) => (j === i ? { ...x, ...t } : x)),
    );

  const save = async () => {
    setSaving(true);
    try {
      await saveEngagement(
        {
          ...e,
          targets: e.targets.filter((t) => t.value.trim()),
          allowed: lines(allowed),
          not_allowed: lines(notAllowed),
          contacts: lines(contacts).map((l) => {
            const at = l.indexOf(",");
            return at < 0 ? { name: l } : { name: l.slice(0, at).trim(), role: l.slice(at + 1).trim() };
          }),
        },
        version,
      );
      onDone();
    } catch (err) {
      toast(String(err));
    } finally {
      setSaving(false);
    }
  };

  const field = (label: string, k: "name" | "client" | "type" | "window", placeholder?: string) => (
    <label className="flex flex-col gap-1.5">
      <span className="font-semibold">{label}</span>
      <input className="field" value={e[k]} placeholder={placeholder} onChange={(ev) => set(k, ev.target.value)} />
    </label>
  );
  const area = (label: string, value: string, onChange: (v: string) => void, rows = 3, placeholder?: string) => (
    <label className="flex flex-col gap-1.5">
      <span className="font-semibold">{label}</span>
      <textarea
        className="field resize-y"
        rows={rows}
        value={value}
        placeholder={placeholder}
        onChange={(ev) => onChange(ev.target.value)}
      />
    </label>
  );

  return (
    <div className="flex h-full min-h-0 flex-col">
      <div className="min-h-0 flex-1 overflow-y-auto">
        <form
          className="flex flex-col gap-3.5 px-4 pb-4 pt-3 text-[13px]"
          onSubmit={(ev) => {
            ev.preventDefault();
            void save();
          }}
        >
          {field("Name", "name")}
          {field("Client", "client")}
          <div className="grid grid-cols-2 gap-2.5">
            <label className="flex flex-col gap-1.5">
              <span className="font-semibold">Starts</span>
              <input className="field" type="date" value={e.starts} onChange={(ev) => set("starts", ev.target.value)} />
            </label>
            <label className="flex flex-col gap-1.5">
              <span className="font-semibold">Ends</span>
              <input className="field" type="date" value={e.ends} onChange={(ev) => set("ends", ev.target.value)} />
            </label>
          </div>
          {field("Type", "type", "Web, network and code review")}
          {field("Testing window", "window", "Mon to Fri, 09:00 to 18:00 UTC")}

          <div className="flex flex-col gap-1.5">
            <span className="font-semibold">Targets</span>
            {e.targets.map((t, i) => (
              <div key={i} className="flex flex-col gap-1.5 rounded-md border border-border p-2">
                <div className="flex items-center gap-1.5">
                  <input
                    className="field min-w-0 flex-1 font-code text-[12.5px]"
                    aria-label="Target"
                    placeholder="app.example.com, 10.0.0.0/24 or a repository"
                    value={t.value}
                    onChange={(ev) => setTarget(i, { value: ev.target.value })}
                  />
                  <Button
                    size="icon"
                    variant="ghost"
                    aria-label="Remove the target"
                    onClick={() =>
                      set(
                        "targets",
                        e.targets.filter((_, j) => j !== i),
                      )
                    }
                  >
                    <X />
                  </Button>
                </div>
                <div className="grid grid-cols-2 gap-1.5">
                  <Select<TargetKind>
                    size="sm"
                    label="Kind"
                    value={t.kind}
                    onChange={(kind) => setTarget(i, { kind })}
                    options={KINDS.map((k) => ({ value: k, label: KIND_LABEL[k] }))}
                  />
                  <Select<"in" | "out">
                    size="sm"
                    label="Scope"
                    value={t.in_scope ? "in" : "out"}
                    onChange={(v) => setTarget(i, { in_scope: v === "in" })}
                    options={[
                      { value: "in", label: "In scope" },
                      { value: "out", label: "Out of scope" },
                    ]}
                  />
                </div>
                <input
                  className="field"
                  aria-label="Notes"
                  placeholder="Notes"
                  value={t.notes || ""}
                  onChange={(ev) => setTarget(i, { notes: ev.target.value })}
                />
              </div>
            ))}
            <div>
              <Button
                size="sm"
                onClick={() => set("targets", [...e.targets, { value: "", kind: "web", in_scope: true }])}
              >
                <Plus /> Add target
              </Button>
            </div>
          </div>

          {area("Scope", e.scope, (v) => set("scope", v), 4)}
          {area("Allowed", allowed, setAllowed, 3, "One per line")}
          {area("Not allowed", notAllowed, setNotAllowed, 3, "One per line")}
          {area("Other rules", e.rules, (v) => set("rules", v), 3)}
          {area("Contacts", contacts, setContacts, 2, "Name, role")}
          {area("Authorisation", e.authorisation, (v) => set("authorisation", v), 2)}
          <button type="submit" hidden />
        </form>
      </div>
      <div className="flex items-center justify-end gap-2 border-t border-border px-3 py-2.5">
        <Button size="sm" onClick={onDone} disabled={saving}>
          Cancel
        </Button>
        <Button variant="primary" size="sm" onClick={() => void save()} disabled={saving}>
          {saving ? "Saving…" : "Save"}
        </Button>
      </div>
    </div>
  );
}
