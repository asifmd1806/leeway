import { ArrowLeft, Search } from "lucide-react";
import type { ReactNode } from "react";
import { Button } from "@/components/ui/button";
import { showPage, useApp } from "@/store/app";

export function BackToChat() {
  const worker = useApp((s) => s.worker);
  if (!worker) return null;
  return <BackButton onClick={() => showPage(null)}>Back to the session</BackButton>;
}

export function BackButton({ onClick, children }: { onClick: () => void; children: ReactNode }) {
  return (
    <Button variant="ghost" className="self-start py-[5px] pl-1.5 pr-[9px] text-text-3" onClick={onClick}>
      <ArrowLeft />
      {children}
    </Button>
  );
}

export function PageHead({ title, sub, children }: { title: ReactNode; sub?: ReactNode; children?: ReactNode }) {
  return (
    <header className="flex flex-wrap items-center gap-2">
      <div className="flex min-w-0 flex-col gap-1">
        <h1 className="m-0 text-[22px] font-semibold tracking-[-.015em] [overflow-wrap:anywhere]">{title}</h1>
        {sub}
      </div>
      <span className="flex-1" />
      {children}
    </header>
  );
}

export function SearchBox({ value, onChange, label }: { value: string; onChange: (v: string) => void; label: string }) {
  return (
    <label className="flex min-w-[220px] flex-1 items-center gap-[7px] rounded-sm border border-border-strong bg-bg px-[9px] text-text-3 focus-within:border-text">
      <Search className="size-4 shrink-0" />
      <input
        type="search"
        value={value}
        placeholder={label}
        aria-label={label}
        spellCheck={false}
        onChange={(e) => onChange(e.target.value)}
        onKeyDown={(e) => {
          if (e.key === "Escape" && value) {
            e.preventDefault();
            onChange("");
          }
        }}
        className="flex-1 border-0 bg-transparent py-[7px] text-text outline-none"
      />
    </label>
  );
}

export const PageWrap = ({ children }: { children: ReactNode }) => (
  <div className="flex-1 overflow-y-auto px-8 pb-10 pt-7" aria-live="polite">
    <div className="mx-auto flex max-w-[860px] flex-col gap-[18px]">{children}</div>
  </div>
);
