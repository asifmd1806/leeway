// Settings > Providers: models entered by hand, with their kind, context size and costs.
import { LoaderCircle, Plus, X } from "lucide-react";
import { useEffect, useRef, useState } from "react";
import { Button } from "@/components/ui/button";
import { Dialog } from "@/components/ui/dialog";
import { Select } from "@/components/ui/select";
import { cn } from "@/lib/cn";
import type { OwnModel, ProviderInfo } from "@/lib/types";
import { useApp } from "@/store/app";
import { providerName } from "./ModelPane";
import { kindNamed, kindOf, MODEL_KINDS, UNITS } from "./modelKinds";
import { Help, Setting } from "./parts";
import { size, parseSize, pickerOf, type useModelCheck, CheckFailed } from "./providerParts";

// config.json's form of a model the person listed: a chat model's context window and prices per million tokens, or
// what a media model takes in and makes and its price for each use.
export function ownEntry(m: OwnModel) {
  const e: Record<string, unknown> = {};
  if (m.name?.trim()) e.name = m.name.trim();
  if (m.makes) {
    e.input = m.takes || [];
    e.output = m.makes;
    if (m.price) e.price = m.price;
    return e;
  }
  if (m.context_window) e.context_window = m.context_window;
  if (m.input != null && m.output != null) e.pricing_per_million = { input: m.input, output: m.output };
  return e;
}

// A model being added or edited, as its fields read.
export interface ManualRow {
  id: string;
  name: string;
  kind: string;
  takes: string[];
  makes: string;
  context: string;
  input: string;
  output: string;
  price: string;
  per: string;
}

export const blankRow = (kind = "chat"): ManualRow => {
  const k = kindNamed(kind);
  return {
    id: "",
    name: "",
    kind,
    takes: k.takes || [],
    makes: k.makes || "",
    context: "",
    input: "",
    output: "",
    price: "",
    per: k.per || "run",
  };
};

// The row with another kind picked: what it takes in and makes, and the unit its price is usually in.
export const withKind = (r: ManualRow, kind: string): ManualRow => {
  const k = kindNamed(kind);
  return { ...r, kind, takes: k.takes || [], makes: k.makes || "", per: k.per || r.per };
};

export const toRow = (m: OwnModel): ManualRow => {
  const kind = kindOf(m.takes, m.makes);
  return {
    ...blankRow(kind),
    id: m.id,
    name: m.name || "",
    takes: m.takes || kindNamed(kind).takes || [],
    makes: m.makes || "",
    context: m.context_window ? size(m.context_window) : "",
    input: m.input != null ? String(m.input) : "",
    output: m.output != null ? String(m.output) : "",
    price: m.price ? String(m.price.usd) : "",
    per: m.price?.per || kindNamed(kind).per || "run",
  };
};

export const num = (s: string) =>
  s.trim() && Number.isFinite(Number(s.trim())) && Number(s.trim()) >= 0 ? Number(s.trim()) : null;

export const fromRow = (r: ManualRow): OwnModel => {
  if (r.kind === "chat")
    return {
      id: r.id.trim(),
      name: r.name,
      context_window: parseSize(r.context),
      input: num(r.input),
      output: num(r.output),
    };
  const usd = num(r.price);
  return {
    id: r.id.trim(),
    name: r.name,
    takes: r.takes,
    makes: r.makes,
    price: usd == null ? null : { usd, per: r.per },
  };
};

export const KIND_OPTIONS = MODEL_KINDS.map((k) => ({ value: k.value, label: k.label }));
export const UNIT_OPTIONS = UNITS.map((u) => ({ value: u, label: `per ${u}` }));

// What a model costs: a chat model's context window and prices per million tokens in and out, or a media model's
// price for each use and its unit.
export function Costs({
  r,
  set,
  onBlur,
  cell,
}: {
  r: ManualRow;
  set: (r: Partial<ManualRow>) => void;
  onBlur?: () => void;
  cell: string;
}) {
  if (r.kind === "chat")
    return (
      <>
        <input
          className={cn(cell, "w-[64px] tabular-nums")}
          placeholder="Context"
          aria-label="Context window"
          value={r.context}
          onChange={(e) => set({ context: e.target.value })}
          onBlur={onBlur}
        />
        <input
          className={cn(cell, "w-[64px] tabular-nums")}
          placeholder="In $/1M"
          aria-label="Input price per million tokens"
          value={r.input}
          onChange={(e) => set({ input: e.target.value })}
          onBlur={onBlur}
        />
        <input
          className={cn(cell, "w-[64px] tabular-nums")}
          placeholder="Out $/1M"
          aria-label="Output price per million tokens"
          value={r.output}
          onChange={(e) => set({ output: e.target.value })}
          onBlur={onBlur}
        />
      </>
    );
  const units = UNIT_OPTIONS.some((u) => u.value === r.per)
    ? UNIT_OPTIONS
    : [...UNIT_OPTIONS, { value: r.per, label: `per ${r.per}` }];
  return (
    <>
      <input
        className={cn(cell, "w-[64px] tabular-nums")}
        placeholder="$"
        aria-label="Price in US dollars"
        value={r.price}
        onChange={(e) => set({ price: e.target.value })}
        onBlur={onBlur}
      />
      <Select
        size="sm"
        label="What the price is for"
        value={r.per}
        onChange={(per) => {
          set({ per });
        }}
        options={units}
        className="w-[136px] shrink-0"
      />
    </>
  );
}

// A row with Add model, which opens a dialog that asks what the model does first, then its ID, name, context size
// and what it costs.
export function AddModel({
  lead,
  busy,
  onAdd,
  className,
}: {
  lead?: string;
  busy: (id: string) => boolean;
  onAdd: (r: ManualRow) => Promise<unknown>;
  className?: string;
}) {
  const [open, setOpen] = useState(false);
  const [row, setRow] = useState<ManualRow>(blankRow());
  const [adding, setAdding] = useState(false);
  const idField = useRef<HTMLInputElement>(null);
  const id = row.id.trim();
  const set = (r: Partial<ManualRow>) => setRow((x) => ({ ...x, ...r }));
  const add = async () => {
    if (!id || busy(id) || adding) return;
    setAdding(true);
    try {
      await onAdd({ ...row, id });
      setOpen(false);
      setRow(blankRow(row.kind));
    } finally {
      setAdding(false);
    }
  };
  const field = "field w-full py-[6px] text-[13px] text-text";
  const chat = row.kind === "chat";
  return (
    <div className={cn("flex items-center gap-2 bg-side px-3.5 py-2", className)}>
      {lead && <span className="flex-1 text-[12.5px] text-text-3">{lead}</span>}
      <Button size="sm" className={cn(!lead && "ml-auto")} onClick={() => setOpen(true)}>
        <Plus /> Add model
      </Button>
      <Dialog
        open={open}
        onClose={() => setOpen(false)}
        title="Add a model"
        initialFocus={idField}
        footer={
          <>
            <Button variant="ghost" onClick={() => setOpen(false)}>
              Cancel
            </Button>
            <Button variant="primary" disabled={!id || adding || busy(id)} onClick={() => void add()}>
              {adding || busy(id) ? <LoaderCircle className="animate-spin" /> : <Plus />}
              {adding || busy(id) ? "Checking" : "Add model"}
            </Button>
          </>
        }
      >
        <form
          onSubmit={(e) => {
            e.preventDefault();
            void add();
          }}
        >
          <Setting label="What it does">
            <Select
              label="What the model does"
              value={row.kind}
              onChange={(k) => setRow((x) => withKind(x, k))}
              options={KIND_OPTIONS}
            />
          </Setting>
          <Setting label="Model ID" htmlFor="add-model-id">
            <input
              id="add-model-id"
              ref={idField}
              className={cn(field, "font-code text-[12.5px]")}
              placeholder="acme/private-model"
              value={row.id}
              onChange={(e) => set({ id: e.target.value })}
              spellCheck={false}
            />
          </Setting>
          <Setting label="Name" htmlFor="add-model-name">
            <input
              id="add-model-name"
              className={field}
              placeholder="Shown in the picker"
              value={row.name}
              onChange={(e) => set({ name: e.target.value })}
            />
          </Setting>
          {chat ? (
            <>
              <Setting label="Context window" htmlFor="add-model-context">
                <input
                  id="add-model-context"
                  className={cn(field, "tabular-nums")}
                  placeholder="200K"
                  value={row.context}
                  onChange={(e) => set({ context: e.target.value })}
                />
              </Setting>
              <Setting label="Price per million tokens, in US dollars">
                <div className="flex gap-2">
                  <input
                    className={cn(field, "tabular-nums")}
                    placeholder="In"
                    aria-label="Input price per million tokens"
                    value={row.input}
                    onChange={(e) => set({ input: e.target.value })}
                  />
                  <input
                    className={cn(field, "tabular-nums")}
                    placeholder="Out"
                    aria-label="Output price per million tokens"
                    value={row.output}
                    onChange={(e) => set({ output: e.target.value })}
                  />
                </div>
              </Setting>
            </>
          ) : (
            <Setting label="Price, in US dollars">
              <div className="flex gap-2">
                <input
                  className={cn(field, "tabular-nums")}
                  placeholder="0.04"
                  aria-label="Price in US dollars"
                  value={row.price}
                  onChange={(e) => set({ price: e.target.value })}
                />
                <Select
                  label="What the price is for"
                  value={row.per}
                  onChange={(per) => set({ per })}
                  options={
                    UNIT_OPTIONS.some((u) => u.value === row.per)
                      ? UNIT_OPTIONS
                      : [...UNIT_OPTIONS, { value: row.per, label: `per ${row.per}` }]
                  }
                  className="w-[160px] shrink-0"
                />
              </div>
            </Setting>
          )}
          <button type="submit" hidden />
        </form>
      </Dialog>
    </div>
  );
}

// The models of a provider whose list the person keeps: each saved when its field loses focus.
export function ManualModels({
  p,
  picked,
  checks,
  onSave,
}: {
  p: ProviderInfo;
  picked: string[];
  checks: ReturnType<typeof useModelCheck>;
  onSave: (entry: Record<string, unknown>) => Promise<void>;
}) {
  const [rows, setRows] = useState<ManualRow[]>(() => (p.own_models || []).map(toRow));
  const saved = useRef(JSON.stringify(rows));
  useEffect(() => {
    const next = (p.own_models || []).map(toRow);
    saved.current = JSON.stringify(next);
    setRows(next);
  }, [p.own_models]);

  const commit = (next: ManualRow[], pick: string[] = picked) => {
    const clean = next.filter((r) => r.id.trim());
    if (JSON.stringify(clean) === saved.current && pick === picked) return;
    const models: Record<string, unknown> = {};
    for (const r of clean) models[r.id.trim()] = ownEntry(fromRow(r));
    const ids = clean.filter((r) => r.kind === "chat").map((r) => r.id.trim());
    return onSave({ models, picker: pick.filter((x) => ids.includes(x)) });
  };
  const set = (i: number, r: Partial<ManualRow>) => setRows((rs) => rs.map((x, j) => (j === i ? { ...x, ...r } : x)));
  // A model is listed at once; a chat model is ticked for the picker once its test request answers.
  const addModel = async (r: ManualRow) => {
    if (rows.some((x) => x.id.trim() === r.id)) return;
    const next = [...rows, r];
    setRows(next);
    // Finish saving the model before checking it, and keep the dialog open until the picker write lands.
    await commit(next);
    if (r.kind === "chat" && (await checks.check(r.id))) {
      const latest = useApp.getState().info?.providers.find((x) => x.name === p.name) || p;
      await commit(next, [...new Set([...pickerOf(latest), r.id])]);
    }
  };
  const togglePick = async (id: string) => {
    if (picked.includes(id)) {
      checks.forget(id);
      return commit(
        rows,
        picked.filter((x) => x !== id),
      );
    }
    if (await checks.check(id)) {
      const latest = useApp.getState().info?.providers.find((x) => x.name === p.name) || p;
      await commit(rows, [...new Set([...pickerOf(latest), id])]);
    }
  };
  const cell = "field min-w-0 py-[5px] text-[12.5px] text-text";
  const grid = "grid grid-cols-[22px_minmax(0,1.3fr)_136px_minmax(0,1fr)_minmax(0,auto)_28px] items-center gap-2";
  return (
    <div className="flex flex-col gap-2">
      <Help>
        Leeway won't ask {p.custom ? "the endpoint" : providerName(p)} for its models. Use this when it has no model
        list, or lists more than your team may use.
      </Help>
      <div className="flex flex-col overflow-hidden rounded-md border border-border">
        <div
          className={cn(
            grid,
            "border-b border-border bg-side px-3.5 py-2 text-[11px] font-semibold uppercase tracking-[.06em] text-text-3",
          )}
        >
          <span />
          <span>Model ID</span>
          <span>Does</span>
          <span>Name in the picker</span>
          <span>Context and price</span>
          <span />
        </div>
        {rows.map((r, i) => (
          <div key={i} className="border-b border-border bg-bg">
            <div className={cn(grid, "px-3.5 py-2")}>
              {r.kind !== "chat" ? (
                <span />
              ) : checks.checking.includes(r.id.trim()) ? (
                <LoaderCircle className="size-[13px] animate-spin text-text-3" aria-label={`Checking ${r.id}`} />
              ) : (
                <input
                  type="checkbox"
                  checked={picked.includes(r.id.trim())}
                  aria-label={`Show ${r.id} in the model picker`}
                  onChange={() => void togglePick(r.id.trim())}
                />
              )}
              <input
                className={cn(cell, "font-code")}
                aria-label="Model ID"
                value={r.id}
                onChange={(e) => set(i, { id: e.target.value })}
                onBlur={() => commit(rows)}
                spellCheck={false}
              />
              <Select
                size="sm"
                label={`What ${r.id} does`}
                value={r.kind}
                onChange={(k) => {
                  const next = rows.map((x, j) => (j === i ? withKind(x, k) : x));
                  setRows(next);
                  commit(next);
                }}
                options={KIND_OPTIONS}
                className="w-full"
              />
              <input
                className={cell}
                placeholder="Display name"
                aria-label="Name in the picker"
                value={r.name}
                onChange={(e) => set(i, { name: e.target.value })}
                onBlur={() => commit(rows)}
              />
              <span className="flex items-center gap-2">
                <Costs
                  r={r}
                  set={(x) => {
                    set(i, x);
                    // A unit is picked, not typed, so it is saved at once.
                    if (x.per) commit(rows.map((y, j) => (j === i ? { ...y, ...x } : y)));
                  }}
                  onBlur={() => commit(rows)}
                  cell={cell}
                />
              </span>
              <Button
                variant="ghost"
                size="act"
                aria-label={`Remove ${r.id}`}
                onClick={() => {
                  const next = rows.filter((_, j) => j !== i);
                  setRows(next);
                  commit(next);
                }}
              >
                <X />
              </Button>
            </div>
            {checks.failed[r.id.trim()] && (
              <CheckFailed id={r.id.trim()} why={checks.failed[r.id.trim()]} className="pl-[42px] pt-0" />
            )}
          </div>
        ))}
        {!rows.length && (
          <p className="m-0 border-b border-border px-3.5 py-3 text-[12.5px] text-text-3">
            No models yet. Add the IDs the endpoint takes.
          </p>
        )}
        <AddModel busy={(id) => checks.checking.includes(id)} onAdd={addModel} />
      </div>
      <Help>
        Leave a detail empty and Leeway fills it in when it knows the model, like the context window and prices of
        Claude Opus. Prices need both in and out.
      </Help>
    </div>
  );
}
