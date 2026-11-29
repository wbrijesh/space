import { StrictMode } from "react";
import { createRoot } from "react-dom/client";

import "./styles.css";
import { App } from "./ui/App";
import { followViewport } from "./ui/viewport";

followViewport();
// Ask for storage that isn't cleared when space runs low: the pairing tokens live there.
void navigator.storage?.persist?.();

createRoot(document.getElementById("root")!).render(
  <StrictMode>
    <div className="app">
      <App />
    </div>
  </StrictMode>,
);
