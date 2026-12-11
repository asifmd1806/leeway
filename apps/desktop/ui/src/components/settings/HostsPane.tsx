// Settings > SSH hosts: the other computers projects can live on. Each row shows the host, how it is reached, whether
// it is connected and the state of Leeway's relay there, with the one action that moves it on (Trust, Connect,
// Install, Stop). Import from SSH config adds hosts that ~/.ssh/config names, one by one; their fields keep coming
// from there, and editing one keeps only the changed fields in Leeway.
// Add and Edit open a form whose buttons take the settings footer, as the providers' form does.

import { ArrowLeft, Check, FileInput, LoaderCircle, Pencil, Plus, Trash2 } from "lucide-react";
import { useEffect, useState, type ReactNode } from "react";
import { createPortal } from "react-dom";
import { Button } from "@/components/ui/button";
import { Dialog } from "@/components/ui/dialog";
import { Segmented, Tag } from "@/components/ui/misc";
import { cn } from "@/lib/cn";
import { ask } from "@/store/app";
import { hostAction, refreshHosts, useHosts, type ConfigHost, type HostEntry, type HostRow, type HostStatus } from "@/store/hosts";
import { toast } from "@/store/toast";
import { PaneHead } from "./parts";

const WORKING = new Set(["connecting", "installing", "starting"]);

// What a host's status says, in a few words, and whether it is fine.
function describe(s: HostStatus): { text: string; ok: boolean; working: boolean } {
  const working = s.connection === "connecting" || WORKING.has(s.relay);
  switch (s.connection) {
    case "untrusted":
      return { text: "Host key not trusted yet", ok: false, working };
    case "key_changed":
      return { text: "Host key changed", ok: false, working };
    case "denied":
      return { text: "Sign-in refused", ok: false, working };
    case "offline":
      return { text: s.retry_in ? `Offline, retrying in ${s.retry_in} s` : "Offline", ok: false, working };
    case "connecting":
      return { text: "Connecting", ok: false, working };
    case "idle":
      return { text: s.relay === "stopped" ? "Relay stopped" : "Not connected", ok: false, working };
  }
  switch (s.relay) {
    case "running":
      return { text: `Relay running${s.version ? ` (${s.version})` : ""}`, ok: true, working };
    case "installing":
      return { text: "Installing relay", ok: false, working };
    case "starting":
      return { text: "Starting relay", ok: false, working };
    case "not_installed":
      return { text: "Relay not installed", ok: false, working };
    case "failed":
      return { text: "Relay failed", ok: false, working };
    case "stopped":
      return { text: "Relay stopped", ok: false, working };
    default:
      return { text: "Connected", ok: true, working };
  }
}

// user@host:port, and the jump host it is reached through, if any.
function address(h: { user?: string | null; hostname?: string | null; port?: number | null; name: string; proxy_jump?: string | null }) {
  const at = `${h.user ? `${h.user}@` : ""}${h.hostname || h.name}${h.port && h.port !== 22 ? `:${h.port}` : ""}`;
  return h.proxy_jump ? `${at} via ${h.proxy_jump}` : at;
}

async function act(action: string, name: string) {
  try {
    await hostAction(action, { name });
  } catch (e) {
    toast(String(e), 8000);
  }
}

function HostActions({ h }: { h: HostRow }) {
  const s = h.status;
  const busy = s.connection === "connecting" || WORKING.has(s.relay);
  if (busy) return null;
  if (s.connection === "untrusted")
    return (
      <Button size="sm" variant="primary" onClick={() => void act("trust", h.name)}>
        Trust
      </Button>
    );
  if (s.connection === "connected" && s.relay === "running")
    return (
      <Button size="sm" onClick={() => void act("stop", h.name)}>
        Stop
      </Button>
    );
  if (s.relay === "failed" || s.relay === "not_installed")
    return (
      <Button size="sm" onClick={() => void act("connect", h.name)}>
        Install
      </Button>
    );
  return (
    <Button size="sm" onClick={() => void act("connect", h.name)}>
      Connect
    </Button>
  );
}

function HostCard({ h }: { h: HostRow }) {
  const d = describe(h.status);
  const edit = () =>
    useHosts.setState({
      form: {
        original: h.leeway ? h.name : null,
        entry: { ...h.entry, name: h.name },
        password_saved: h.password_saved,
        // What ~/.ssh/config gives, shown in the empty fields.
        inherited: h.ssh_config ? { name: h.name, hostname: h.hostname, user: h.user, port: h.port, identity_file: h.identity_file, proxy_jump: h.proxy_jump } : undefined,
      },
    });
  const remove = async () => {
    if (!(await ask(`Remove ${h.name}?`, "Leeway stops connecting to it. Projects on it stay, offline.", "Remove"))) return;
    await act("remove", h.name);
  };
  return (
    <div className="flex flex-col gap-1.5 border-b border-border px-4 py-3 last:border-b-0">
      <div className="flex items-center gap-3">
        <span
          aria-hidden
          className={cn("size-2 shrink-0 rounded-full", d.ok ? "bg-text" : h.status.connection === "idle" ? "border border-text-3" : "border border-text-2 bg-surface-2")}
        />
        <div className="flex min-w-0 flex-1 flex-col">
          <div className="flex min-w-0 items-baseline gap-2">
            <strong className="truncate text-[14px]">{h.name}</strong>
            {h.ssh_config && (
              <Tag className="font-code font-medium normal-case tracking-normal" title="Named in ~/.ssh/config">
                ~/.ssh/config
              </Tag>
            )}
          </div>
          <span className="truncate font-code text-[12px] text-text-3 [font-variant-ligatures:none]">{address(h)}</span>
        </div>
        <span className={cn("flex shrink-0 items-center gap-1.5 text-[12.5px]", d.ok ? "text-text" : "text-text-2")}>
          {d.working && <LoaderCircle className="size-3.5 animate-spin" />}
          {d.text}
        </span>
        <div className="flex shrink-0 items-center gap-1">
          <HostActions h={h} />
          <Button variant="ghost" size="icon" aria-label={`Edit ${h.name}`} title="Edit" onClick={edit}>
            <Pencil />
          </Button>
          {h.leeway && (
            <Button variant="ghost" size="icon" aria-label={`Remove ${h.name}`} title="Remove" onClick={() => void remove()}>
              <Trash2 />
            </Button>
          )}
        </div>
      </div>
      {h.status.error && !d.ok && <span className="truncate pl-5 text-[12px] text-text-3" title={h.status.error}>{h.status.error}</span>}
    </div>
  );
}

function Downloads() {
  const list = useHosts((s) => s.list);
  const [url, setUrl] = useState(list?.downloads || "");
  useEffect(() => setUrl(list?.downloads || ""), [list?.downloads]);
  if (!list) return null;
  const changed = url.trim() !== (list.downloads || "");
  const save = async () => {
    try {
      await hostAction("set_downloads", { url: url.trim() || null });
      toast("Saved the download address.");
    } catch (e) {
      toast(String(e), 8000);
    }
  };
  return (
    <div className="flex flex-col overflow-hidden rounded-md border border-border">
      <Row label="Download from" htmlFor="hosts-downloads">
        <div className="flex gap-2">
          <input
            id="hosts-downloads"
            className="field min-w-0 flex-1 font-code text-[12.5px] text-text [font-variant-ligatures:none]"
            placeholder={list.default_downloads}
            value={url}
            onChange={(e) => setUrl(e.target.value)}
            onKeyDown={(e) => {
              if (e.key === "Enter") {
                e.preventDefault();
                if (changed) void save();
              }
            }}
            spellCheck={false}
          />
          {changed && (
            <Button size="sm" onClick={() => void save()}>
              Save
            </Button>
          )}
        </div>
      </Row>
      {list.version && (
        <Row label="Version">
          <span className="py-[7px] font-code text-[12.5px] text-text-2">{list.version}</span>
        </Row>
      )}
    </div>
  );
}

// Import from SSH config: the hosts ~/.ssh/config names that Leeway doesn't keep yet, each with its own Add.
function ImportDialog({ open, onClose }: { open: boolean; onClose: () => void }) {
  const list = useHosts((s) => s.list);
  // Added while the dialog is open: they leave `importable` but stay on screen, marked.
  const [added, setAdded] = useState<ConfigHost[]>([]);
  const [busy, setBusy] = useState<string | null>(null);
  useEffect(() => {
    if (open) setAdded([]);
  }, [open]);
  const rows = [...(list?.importable || []), ...added.filter((a) => !list?.importable.some((i) => i.name === a.name))].sort((a, b) =>
    a.name.localeCompare(b.name),
  );
  const add = async (h: ConfigHost) => {
    setBusy(h.name);
    try {
      await hostAction("import", { name: h.name });
      setAdded((a) => [...a, h]);
    } catch (e) {
      toast(String(e), 8000);
    } finally {
      setBusy(null);
    }
  };
  return (
    <Dialog
      open={open}
      onClose={onClose}
      title="Import from SSH config"
      footer={
        <Button variant="primary" onClick={onClose}>
          Done
        </Button>
      }
    >
      {!rows.length ? (
        <p className="m-0 text-[13px] text-text-2">Every host in ~/.ssh/config is added.</p>
      ) : (
        <div className="flex flex-col overflow-hidden rounded-md border border-border">
          {rows.map((h) => {
            const done = added.some((a) => a.name === h.name);
            return (
              <div key={h.name} className="flex items-center gap-3 border-b border-border px-4 py-2.5 last:border-b-0">
                <div className="flex min-w-0 flex-1 flex-col">
                  <strong className="truncate text-[14px]">{h.name}</strong>
                  <span className="truncate font-code text-[12px] text-text-3 [font-variant-ligatures:none]">{address(h)}</span>
                </div>
                {done ? (
                  <span className="flex items-center gap-1.5 text-[12.5px] text-text-2">
                    <Check className="size-3.5" />
                    Added
                  </span>
                ) : (
                  <Button size="sm" aria-label={`Add ${h.name}`} disabled={!!busy} onClick={() => void add(h)}>
                    {busy === h.name ? <LoaderCircle className="animate-spin" /> : <Plus />}
                    Add
                  </Button>
                )}
              </div>
            );
          })}
        </div>
      )}
    </Dialog>
  );
}

function List() {
  const list = useHosts((s) => s.list);
  const [importing, setImporting] = useState(false);
  const add = () => useHosts.setState({ form: { original: null, entry: { name: "", auth: "key" }, password_saved: false } });
  return (
    <div className="flex flex-col gap-3">
      <div className="flex items-center gap-2">
        <PaneHead>Hosts</PaneHead>
        <span className="flex-1" />
        {!!list?.importable.length && (
          <Button size="sm" onClick={() => setImporting(true)}>
            <FileInput />
            Import from SSH config
          </Button>
        )}
        <Button size="sm" onClick={add}>
          <Plus />
          Add host
        </Button>
      </div>
      <ImportDialog open={importing} onClose={() => setImporting(false)} />
      {!list ? (
        <p className="m-0 text-[12.5px] text-text-3">Loading…</p>
      ) : !list.hosts.length ? (
        <div className="flex flex-col items-center gap-2 rounded-md border border-dashed border-border-strong px-6 py-8 text-center">
          <span className="text-[14px] font-semibold">No SSH hosts</span>
          <div className="flex gap-2">
            {!!list.importable.length && (
              <Button size="sm" onClick={() => setImporting(true)}>
                <FileInput />
                Import from SSH config
              </Button>
            )}
            <Button size="sm" variant="primary" onClick={add}>
              <Plus />
              Add host
            </Button>
          </div>
        </div>
      ) : (
        <div className="flex flex-col overflow-hidden rounded-md border border-border">
          {list.hosts.map((h) => (
            <HostCard key={h.name} h={h} />
          ))}
        </div>
      )}
      <PaneHead>Relay</PaneHead>
      <Downloads />
    </div>
  );
}

// ---- the add and edit form ------------------------------------------------------------------------------------------

function Row({ label, htmlFor, children }: { label: string; htmlFor?: string; children: ReactNode }) {
  return (
    <div className="grid grid-cols-[120px_minmax(0,1fr)] items-start gap-3 border-b border-border px-4 py-3 text-[13px] last:border-b-0 max-sm:grid-cols-1 max-sm:gap-1.5">
      {htmlFor ? (
        <label htmlFor={htmlFor} className="pt-[7px] text-text-3">
          {label}
        </label>
      ) : (
        <span className="pt-[7px] text-text-3">{label}</span>
      )}
      <div className="flex min-w-0 flex-col gap-1.5">{children}</div>
    </div>
  );
}

function Footer({ children }: { children: ReactNode }) {
  const [el, setEl] = useState<HTMLElement | null>(null);
  useEffect(() => setEl(document.getElementById("settings-footer")), []);
  return el ? createPortal(children, el) : null;
}

const mono = "field w-full font-code text-[12.5px] text-text [font-variant-ligatures:none]";

function HostForm({
  original,
  start,
  passwordSaved,
  inherited,
}: {
  original: string | null;
  start: HostEntry;
  passwordSaved: boolean;
  inherited?: HostEntry;
}) {
  const passwords = useHosts((s) => s.list?.passwords ?? false);
  const [e, setE] = useState<HostEntry>(start);
  const [password, setPassword] = useState("");
  const [error, setError] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);
  const isNew = original === null && !start.name;
  const put = (p: Partial<HostEntry>) => setE((x) => ({ ...x, ...p }));
  const text = (k: keyof HostEntry) => ({
    value: (e[k] as string | undefined) ?? "",
    onChange: (ev: React.ChangeEvent<HTMLInputElement>) => put({ [k]: ev.target.value || undefined }),
    spellCheck: false,
    autoComplete: "off",
  });
  const close = () => useHosts.setState({ form: null });
  const save = async () => {
    setBusy(true);
    setError(null);
    try {
      const port = e.port ? Number(e.port) : undefined;
      if (port !== undefined && (!Number.isInteger(port) || port < 1 || port > 65535)) throw new Error("The port must be between 1 and 65535.");
      await hostAction("save", { entry: { ...e, port }, original: original ?? null, password: e.auth === "password" && password ? password : null });
      close();
      toast(isNew ? `Added ${e.name}.` : `Saved ${e.name}.`);
    } catch (err) {
      setError(String(err instanceof Error ? err.message : err));
    } finally {
      setBusy(false);
    }
  };
  return (
    <div className="flex flex-col gap-4">
      <Button variant="ghost" className="-ml-2 self-start py-[5px] pl-1.5 pr-[9px] text-text-3" onClick={close}>
        <ArrowLeft />
        All hosts
      </Button>
      <h3 className="m-0 text-[17px] font-semibold">{isNew ? "Add a host" : `Edit ${start.name}`}</h3>
      {/* Inside the settings form, so Enter saves the host here rather than submitting Settings. */}
      <div
        className="flex flex-col overflow-hidden rounded-md border border-border"
        onKeyDown={(ev) => {
          if (ev.key === "Enter" && ev.target instanceof HTMLInputElement) {
            ev.preventDefault();
            if (!busy && e.name?.trim()) void save();
          }
        }}
      >
        <Row label="Name" htmlFor="host-name">
          <input id="host-name" className={mono} placeholder="gpu-box" autoFocus={isNew} {...text("name")} />
        </Row>
        <Row label="Host name" htmlFor="host-hostname">
          <input id="host-hostname" className={mono} placeholder={inherited?.hostname || "10.0.0.5"} {...text("hostname")} />
        </Row>
        <Row label="User" htmlFor="host-user">
          <input id="host-user" className={mono} placeholder={inherited?.user || "ubuntu"} {...text("user")} />
        </Row>
        <Row label="Port" htmlFor="host-port">
          <input
            id="host-port"
            className={cn(mono, "max-w-[120px]")}
            inputMode="numeric"
            placeholder={String(inherited?.port || 22)}
            value={e.port ?? ""}
            onChange={(ev) => put({ port: ev.target.value ? (Number(ev.target.value.replace(/\D/g, "")) as number) || undefined : undefined })}
          />
        </Row>
        <Row label="Sign in with">
          <Segmented
            label="Sign in with"
            value={e.auth || "key"}
            onChange={(auth) => put({ auth })}
            options={[
              { value: "key", label: "Key" },
              { value: "password", label: "Password" },
            ]}
          />
        </Row>
        {(e.auth || "key") === "key" ? (
          <Row label="Identity file" htmlFor="host-identity">
            <input id="host-identity" className={mono} placeholder={inherited?.identity_file || "~/.ssh/id_ed25519"} {...text("identity_file")} />
          </Row>
        ) : (
          <Row label="Password" htmlFor="host-password">
            <input
              id="host-password"
              type="password"
              className={mono}
              placeholder={passwordSaved ? "Saved" : ""}
              value={password}
              onChange={(ev) => setPassword(ev.target.value)}
              autoComplete="new-password"
              disabled={!passwords}
            />
            {!passwords && <span className="text-[12px] text-text-3">Passwords need the desktop app.</span>}
          </Row>
        )}
        <Row label="Jump host" htmlFor="host-jump">
          <input id="host-jump" className={mono} placeholder={inherited?.proxy_jump || "me@bastion"} {...text("proxy_jump")} />
        </Row>
      </div>
      {error && <p className="m-0 rounded-sm border border-border-strong px-2.5 py-2 text-[12.5px]">{error}</p>}
      <Footer>
        <span className="flex-1" />
        <Button onClick={close}>Cancel</Button>
        <Button variant="primary" disabled={busy || !e.name?.trim()} onClick={() => void save()}>
          {isNew ? "Add host" : "Save"}
        </Button>
      </Footer>
    </div>
  );
}

export function HostsPane() {
  const form = useHosts((s) => s.form);
  useEffect(() => {
    void refreshHosts();
    return () => useHosts.setState({ form: null });
  }, []);
  if (form)
    return (
      <HostForm key={form.original ?? form.entry.name ?? "new"} original={form.original} start={form.entry} passwordSaved={form.password_saved} inherited={form.inherited} />
    );
  return <List />;
}
