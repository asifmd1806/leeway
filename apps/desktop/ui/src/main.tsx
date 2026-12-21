import { StrictMode } from "react";
import { createRoot } from "react-dom/client";
import "./styles/index.css";
import { App } from "./App";
import { onReactError, startAppLog } from "./lib/applog";
import { start } from "./store/app";
import { startReviewComments } from "./components/review/comments";
import { startReviewStore } from "./store/compare";
import { startFiles } from "./store/files";
import { startWorkbenches } from "./store/workbench";
import { startArtifacts } from "./store/artifacts";
import { applyUi } from "./store/ui";
import { Island } from "./components/talk/Island";
import { SignIn } from "./components/shell/SignIn";
import { WEB, webSignedIn, windowLabel } from "./lib/transport";

// The island (components/talk/Island.tsx) is a window of its own showing only itself: no stores to start.
if (windowLabel() === "island" || location.hash === "#island") {
  document.documentElement.classList.add("island");
  createRoot(document.getElementById("root")!, { onUncaughtError: onReactError, onCaughtError: onReactError }).render(
    <StrictMode>
      <Island />
    </StrictMode>,
  );
} else if (WEB) {
  // The web app: a browser that hasn't signed in to `leeway serve` sees only the sign-in.
  void webSignedIn().then((ok) => (ok ? boot() : signIn()));
} else {
  boot();
}

function signIn() {
  applyUi();
  createRoot(document.getElementById("root")!, { onUncaughtError: onReactError, onCaughtError: onReactError }).render(
    <StrictMode>
      <SignIn />
    </StrictMode>,
  );
}

function boot() {
  // The window's own look and chat width, kept in its storage.
  applyUi();

  startAppLog();

  createRoot(document.getElementById("root")!, { onUncaughtError: onReactError, onCaughtError: onReactError }).render(
    <StrictMode>
      <App />
    </StrictMode>,
  );

  startWorkbenches();
  startArtifacts();
  startReviewStore();
  startReviewComments();
  startFiles();
  void start();
}
