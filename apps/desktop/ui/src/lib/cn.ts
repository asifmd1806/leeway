import { clsx, type ClassValue } from "clsx";
import { twMerge } from "tailwind-merge";

// Class names joined, with later Tailwind classes winning over earlier ones of the same kind.
export const cn = (...v: ClassValue[]) => twMerge(clsx(v));
