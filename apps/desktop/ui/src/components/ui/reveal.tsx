import { AnimatePresence, motion } from "motion/react";
import type { ReactNode } from "react";

// What a fold shows when it's open (a tool call's output, a thought, a group in the sidebar): it slides open to its
// height and back shut, instead of appearing all at once. The content is only there while it's open. With Reduce
// motion it opens and shuts at once (MotionConfig in App.tsx).
export function Reveal({ open, children, className }: { open: boolean; children: ReactNode; className?: string }) {
  return (
    <AnimatePresence initial={false}>
      {open && (
        <motion.div
          key="reveal"
          className={className}
          initial={{ height: 0, opacity: 0, overflow: "hidden" }}
          animate={{ height: "auto", opacity: 1, transitionEnd: { overflow: "visible" } }}
          exit={{ height: 0, opacity: 0, overflow: "hidden" }}
        >
          {children}
        </motion.div>
      )}
    </AnimatePresence>
  );
}
