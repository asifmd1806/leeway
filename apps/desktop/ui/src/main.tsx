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
