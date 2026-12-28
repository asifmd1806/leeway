import { Search, X } from "lucide-react";

/** The compact controlled search field in a side-panel toolbar. The caller owns the query and results. */
export function PanelSearch({
  label,
  value,
  onChange,
}: {
  label: string;
  value: string;
  onChange: (value: string) => void;
}) {
  return (
    <label className="flex min-w-0 flex-1 items-center gap-1.5 rounded-sm border border-border bg-bg px-2 py-1 focus-within:border-border-strong">
      <Search className="size-3.5 shrink-0 text-text-3" />
      <input
        value={value}
        onChange={(e) => onChange(e.target.value)}
        onKeyDown={(e) => e.key === "Escape" && onChange("")}
        placeholder={label}
        aria-label={label}
        className="min-w-0 flex-1 bg-transparent text-[12.5px] outline-none placeholder:text-text-3"
      />
      {value && (
        <button type="button" aria-label="Clear" className="text-text-3 hover:text-text" onClick={() => onChange("")}>
          <X className="size-3.5" />
        </button>
      )}
    </label>
  );
}
