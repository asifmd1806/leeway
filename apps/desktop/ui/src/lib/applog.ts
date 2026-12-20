// The window's own errors (a crash while drawing, an uncaught error or rejected promise) go to Leeway's app log, so
// they are kept beside the backend's instead of only in the browser console.
import { invoke } from "./transport";

let sent = 0;
let windowStart = Date.now();

export function logToApp(level: "error" | "warn" | "info", message: string, place?: string) {
  // At most 30 a minute, so a loop that throws can't flood the log.
  if (Date.now() - windowStart > 60_000) {
    windowStart = Date.now();
    sent = 0;
  }
  if (++sent > 30) return;
  invoke("log_message", { level, message: message.slice(0, 4000), place: place ?? "" }).catch(() => {});
}

const describe = (e: unknown) =>
  e instanceof Error ? `${e.name}: ${e.message}${e.stack ? `\n${e.stack}` : ""}` : String(e);

export function startAppLog() {
  window.addEventListener("error", (ev) =>
    logToApp("error", describe(ev.error ?? ev.message), ev.filename ? `${ev.filename}:${ev.lineno}` : undefined),
  );
  window.addEventListener("unhandledrejection", (ev) => logToApp("error", describe(ev.reason), "promise"));
}

// For createRoot: a component that threw while drawing.
export const onReactError = (e: unknown, info: { componentStack?: string }) => {
  console.error(e);
  logToApp("error", `${describe(e)}${info.componentStack ? `\nin:${info.componentStack}` : ""}`, "react");
};
