import { create } from "zustand";
import { guideProgress, guideStep, initialGuide, type ChannelDraft, type GuideProgress } from "@/lib/onboarding";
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
  channelDraft: ChannelDraft | null;
};
export const useOnboarding = create<State>(() => ({
  open: false,
  progress: load(KEPT),
  waiting: null,
  channelDraft: null,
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
export function stageChannel(draft: ChannelDraft) {
  finishGuide();
  useOnboarding.setState({ channelDraft: draft });
}
export function takeChannelDraft(): ChannelDraft | null {
  const { channelDraft } = useOnboarding.getState();
  useOnboarding.setState({ channelDraft: null });
  return channelDraft;
}
