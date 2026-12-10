import type { Option } from "@/components/ui/select";

type Effort = "" | "low" | "medium" | "high";

// Reasoning effort choices: the long words on the Model pane, the short ones in a tier's row.
export const EFFORTS_LONG: Option<Effort>[] = [
  { value: "", label: "The model's default" },
  { value: "low", label: "Low", hint: "Answers fast" },
  { value: "medium", label: "Medium" },
  { value: "high", label: "High", hint: "Thinks longest" },
];

export const EFFORTS: Option<Effort>[] = [
  { value: "", label: "The model's default" },
  { value: "low", label: "Low" },
  { value: "medium", label: "Medium" },
  { value: "high", label: "High" },
];
