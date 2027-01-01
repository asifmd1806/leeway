// Semantic navigation tones shared by the rail and Settings. The SVG alone is colored;
// labels, selected surfaces, focus rings, and badges retain their existing behavior.
import "./navigation-icons.css";

export type NavigationTone = "blue" | "teal" | "green" | "violet" | "amber" | "orange" | "rose" | "slate";

export const navigationIconClass = (tone: NavigationTone) => `navigation-icon navigation-icon-${tone}`;
