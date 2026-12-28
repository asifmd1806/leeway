import { Dialog as D } from "radix-ui";
import { X } from "lucide-react";
import type { ReactNode, RefObject } from "react";
import { cn } from "@/lib/cn";
import { Button } from "./button";

// A centred dialog with a title, a body that scrolls and a row of buttons at the foot. `initialFocus`: the field that
// takes the focus when it opens (otherwise the first button does).
export function Dialog({
  open,
  onClose,
  title,
  children,
  footer,
  className,
  describe,
  initialFocus,
  preventOutsideDismiss = false,
}: {
  open: boolean;
  onClose: () => void;
  title: ReactNode;
  children: ReactNode;
  footer?: ReactNode;
  className?: string;
  describe?: string;
  initialFocus?: RefObject<HTMLElement | null>;
  preventOutsideDismiss?: boolean;
}) {
  return (
    <D.Root open={open} onOpenChange={(o) => !o && onClose()}>
      <D.Portal>
        <D.Overlay className="backdrop fixed inset-0 z-30 bg-[var(--backdrop)]" />
        <D.Content
          aria-describedby={describe ? undefined : undefined}
          onInteractOutside={(e) => {
            if (preventOutsideDismiss) e.preventDefault();
          }}
          onOpenAutoFocus={(e) => {
            if (!initialFocus?.current) return;
            e.preventDefault();
            initialFocus.current.focus();
          }}
          className={cn(
            "fixed left-1/2 top-1/2 z-30 flex max-h-[min(86vh,760px)] w-[min(560px,calc(100vw-32px))] -translate-x-1/2 -translate-y-1/2 flex-col rounded-lg border border-border-strong bg-bg shadow-pop modal outline-none",
            className,
          )}
        >
          <div className="flex items-center gap-3 border-b border-border px-5 py-3.5">
            <D.Title className="flex-1 text-[15px] font-semibold">{title}</D.Title>
            <D.Close asChild>
              <Button variant="ghost" size="icon" aria-label="Close">
                <X />
              </Button>
            </D.Close>
          </div>
          {describe ? (
            <D.Description className="sr-only">{describe}</D.Description>
          ) : (
            <D.Description className="sr-only">{String(title)}</D.Description>
          )}
          <div className="min-h-0 flex-1 overflow-y-auto px-5 py-4">{children}</div>
          {footer && (
            <div className="flex items-center justify-end gap-2 border-t border-border px-5 py-3">{footer}</div>
          )}
        </D.Content>
      </D.Portal>
    </D.Root>
  );
}
