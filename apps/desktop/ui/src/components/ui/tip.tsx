import { Tooltip } from "radix-ui";
import type { ReactNode } from "react";

// A short label that shows on hover and keyboard focus. The trigger keeps its own aria-label; this is for sighted users.
export function Tip({
  label,
  children,
  side = "bottom",
  delay,
}: {
  label: ReactNode;
  children: ReactNode;
  side?: "top" | "bottom" | "left" | "right";
  /** ms before it shows; the provider's 450 unless said. */
  delay?: number;
}) {
  if (!label) return <>{children}</>;
  return (
    <Tooltip.Root delayDuration={delay}>
      <Tooltip.Trigger asChild>{children}</Tooltip.Trigger>
      <Tooltip.Portal>
        <Tooltip.Content
          side={side}
          sideOffset={6}
          collisionPadding={8}
          className="float z-50 max-w-72 whitespace-pre-line rounded-sm bg-invert px-2 py-1 text-[12px] leading-snug text-invert-text shadow-pop"
        >
          {label}
        </Tooltip.Content>
      </Tooltip.Portal>
    </Tooltip.Root>
  );
}

export const TipProvider = ({ children }: { children: ReactNode }) => (
  <Tooltip.Provider delayDuration={450} skipDelayDuration={200}>
    {children}
  </Tooltip.Provider>
);
