import { AnimatePresence, motion } from "motion/react";
import { useToast } from "@/store/toast";

// One short message at the bottom of the window, replaced by the next.
export function Toast() {
  const { text, id } = useToast();
  return (
    <div className="pointer-events-none fixed inset-x-0 bottom-[22px] z-50 flex justify-center" role="status" aria-live="polite">
      <AnimatePresence>
        {text && (
          <motion.div
            key={id}
            initial={{ opacity: 0, y: 8 }}
            animate={{ opacity: 1, y: 0 }}
            exit={{ opacity: 0, y: 4 }}
            transition={{ duration: 0.15 }}
            className="max-w-[70vw] whitespace-pre-wrap rounded-md bg-invert px-4 py-[9px] text-[13px] text-invert-text shadow-pop"
          >
            {text}
          </motion.div>
        )}
      </AnimatePresence>
    </div>
  );
}
