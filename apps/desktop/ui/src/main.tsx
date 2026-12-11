import { StrictMode } from "react";
import { createRoot } from "react-dom/client";
import "./styles/index.css";
import { applyAppearance, applyWidth, storedLook, storedSession } from "./lib/appearance";
import { App } from "./App";
import { start } from "./store/app";
import { startReviewComments } from "./components/review/comments";
import { startReviewStore } from "./store/compare";
import { startFiles } from "./store/files";
import { startWorkbenches } from "./store/workbench";
import { startArtifacts } from "./store/artifacts";

// The last look, so the window opens in it before the settings arrive.
applyAppearance(storedLook());
applyWidth(storedSession());

createRoot(document.getElementById("root")!).render(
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
