import { useEffect, useState, type ReactNode } from "react";
import { createPortal } from "react-dom";

/** A responsive labelled row for provider and SSH host forms. */
export function SettingsFieldRow({
  label,
  htmlFor,
  children,
}: {
  label: string;
  htmlFor?: string;
  children: ReactNode;
}) {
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

// The settings footer, which the add and edit forms fill with their own buttons.
export function SettingsFormFooter({ children }: { children: ReactNode }) {
  const [el, setEl] = useState<HTMLElement | null>(null);
  useEffect(() => setEl(document.getElementById("settings-footer")), []);
  return el ? createPortal(children, el) : null;
}
