import { ArrowLeft, Search } from "lucide-react";
import type { ReactNode } from "react";
import { Button } from "@/components/ui/button";

export function BackButton({ onClick, children }: { onClick: () => void; children: ReactNode }) {
  return (
    <Button variant="ghost" className="self-start py-1 pl-2 pr-3 text-text-3" onClick={onClick}>
      <ArrowLeft />
      {children}
    </Button>
  );
}

export function PageHead({ title, sub, children }: { title: ReactNode; sub?: ReactNode; children?: ReactNode }) {
  return (
    <header className="flex flex-wrap items-center gap-3">
      <div className="flex min-w-0 flex-col gap-1">
        <h1 className="m-0 text-page-title [overflow-wrap:anywhere]">{title}</h1>
        {sub}
      </div>
      <span className="flex-1" />
      {children}
    </header>
  );
}

export function SearchBox({ value, onChange, label }: { value: string; onChange: (v: string) => void; label: string }) {
  return (
    <label className="control-field flex min-w-0 flex-1 items-center gap-2 px-3 text-text-3">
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
        className="min-w-0 flex-1 border-0 bg-transparent py-2 text-text outline-none"
      />
    </label>
  );
}

export const PageWrap = ({ children }: { children: ReactNode }) => (
  <div className="min-w-0 flex-1 overflow-y-auto px-8 pb-10 pt-6 max-[700px]:px-4" aria-live="polite">
    <div className="mx-auto flex max-w-[860px] flex-col gap-4">{children}</div>
  </div>
);
