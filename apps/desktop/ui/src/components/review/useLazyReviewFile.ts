// Read one file from the shared review store. In a scrolling list, start when its card comes within 600px of
// its own scroll pane. A selected file (no root) is read immediately. The store owns request deduplication,
// the comparison generation and the file's loading/error/result; failed reads are retried only explicitly.
import { useEffect, useRef, type RefObject } from "react";
import { loadFile, useReview } from "@/store/compare";

export function useLazyReviewFile(path: string, root?: RefObject<HTMLDivElement | null>) {
  const state = useReview((s) => s.files[path]);
  const compared = useReview((s) => s.compared);
  const comparing = useReview((s) => s.loading);
  const ref = useRef<HTMLElement>(null);
  useEffect(() => {
    const node = ref.current;
    if (!compared || comparing || state?.diff || state?.loading || state?.error || (root && !node)) return;

    let live = true;
    const read = () => {
      if (!live) return;
      // IntersectionObserver delivery can be queued before a comparison change or another view's read. Do not
      // fetch for the previous comparison, while a new one loads, or after the shared state has resolved/failed.
      const current = useReview.getState();
      const file = current.files[path];
      if (current.compared !== compared || current.loading || file?.diff || file?.loading || file?.error) return;
      void loadFile(path);
    };
    if (!root || typeof IntersectionObserver !== "function") {
      read();
      return;
    }
    const observer = new IntersectionObserver(
      (entries) => {
        if (entries.some((e) => e.isIntersecting)) {
          observer.disconnect();
          read();
        }
      },
      { root: root.current, rootMargin: "600px 0px" },
    );
    // The early guard above established a mounted card when there is a root.
    if (node) observer.observe(node);
    return () => {
      live = false;
      observer.disconnect();
    };
  }, [path, root, compared, comparing, state?.diff, state?.loading, state?.error]);
  return { state, ref };
}
