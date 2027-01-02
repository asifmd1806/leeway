// The open worker's model picker is a catalog, not a frozen part of its transcript.
import type { ModelChoice } from "@/lib/types";
import { invoke } from "@/lib/transport";
import { useApp } from "./state";

let requested = 0;

/** Even a reopening of the same worker supplies a newer catalog snapshot. */
export function invalidateSessionModels() {
  requested++;
}

export async function refreshSessionModels() {
  const { worker } = useApp.getState();
  if (!worker) return;
  const generation = ++requested;
  const stillHere = () => generation === requested && useApp.getState().worker === worker;
  useApp.setState({ modelsLoading: true, modelsError: false });
  try {
    const reply = await invoke<{ worker: number; models: ModelChoice[] }>("session_model_choices");
    if (!stillHere()) return;
    if (reply.worker !== worker) {
      useApp.setState({ modelsLoading: false, modelsError: true });
      return;
    }
    const { model, models: previous } = useApp.getState();
    const value = model && `${model.provider}/${model.model}`;
    const old = previous.find((m) => m.value === value);
    const models =
      model && value && !reply.models.some((m) => m.value === value)
        ? [{ ...model, value, name: old?.name, unlisted: true }, ...reply.models]
        : reply.models;
    // The selection is owned by the worker's model event, not by a settings refresh.
    useApp.setState({ models, modelsLoading: false, modelsError: false });
  } catch {
    if (stillHere()) useApp.setState({ modelsLoading: false, modelsError: true });
  }
}
