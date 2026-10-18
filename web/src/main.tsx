import { StrictMode } from "react";
import { createRoot } from "react-dom/client";
import { BrowserRouter } from "react-router";
import { basePath } from "./api/client";
import { App, makeQueryClient } from "./app/App";
import { applyCspNonce } from "./lib/nonce";
import { applyTheme, loadTheme } from "./lib/theme";
import "./styles.css";

applyCspNonce();
applyTheme(loadTheme());

const root = document.getElementById("root");
if (root) {
  createRoot(root).render(
    <StrictMode>
      {/* The server rewrites <base href> to PREDATARR_BASE_PATH; routes live below it. */}
      <BrowserRouter basename={basePath()}>
        <App queryClient={makeQueryClient()} />
      </BrowserRouter>
    </StrictMode>,
  );
}
