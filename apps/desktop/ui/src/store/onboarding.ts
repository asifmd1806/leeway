import { create } from "zustand";
import { guideProgress, guideStep, initialGuide, type GuideProgress } from "@/lib/onboarding";
import { hasKept, load, save, type Kept } from "@/lib/persisted";

const KEPT: Kept<GuideProgress> = {
  key: "leeway-start-guide",
  fallback: initialGuide,
  read: (raw, version) => (version === 1 ? guideProgress(raw) : undefined),
};
type ReturnTo = "settings" | "bot" | "project";
type State = {
  open: boolean;
  progress: GuideProgress;
  waiting: ReturnTo | null;
};
export const useOnboarding = create<State>(() => ({
  open: false,
  progress: load(KEPT),
  waiting: null,
}));
const put = (progress: GuideProgress) => {
  save(KEPT, progress);
  useOnboarding.setState({ progress });
};
export const guideWasKept = () => hasKept(KEPT.key);

export function openGuide() {
  const { progress } = useOnboarding.getState();
  const next = progress.status === "finished" ? initialGuide : progress;
  put(next);
  useOnboarding.setState({ open: true, waiting: null });
}
export function hideGuide() {
  useOnboarding.setState({ open: false, waiting: null });
}
export function moveGuide(delta: number) {
  put(guideStep(useOnboarding.getState().progress.step, delta));
}
export function finishGuide() {
  put({ ...useOnboarding.getState().progress, status: "finished" });
  hideGuide();
}
export function suspendGuide(waiting: ReturnTo) {
  useOnboarding.setState({ open: false, waiting });
}
