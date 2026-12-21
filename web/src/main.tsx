import { StrictMode } from "react";
import { createRoot } from "react-dom/client";
import { BrowserRouter } from "react-router";
import { basePath } from "./api/client";
import { App, appPath, makeQueryClient, preloadRoute } from "./app/App";
import { installBackGuard } from "./lib/hooks";
import { startInstallSupport } from "./lib/install";
import { applyDensity, followDensityChanges, loadDensity } from "./lib/density";
import { applyTheme, followThemeChanges, loadTheme } from "./lib/theme";
// Self-hosted (the CSP allows only this origin): bundled into /assets with the rest.
import "@fontsource-variable/geist";
import "@fontsource-variable/geist-mono";
import "./styles.css";

applyTheme(loadTheme());
followThemeChanges();
applyDensity(loadDensity());
followDensityChanges();
startInstallSupport();
// Before the router mounts: its popstate listener must come second (see installBackGuard).
installBackGuard();
// The page at the address starts loading now, beside the sign-in check, instead of after it.
preloadRoute(appPath(window.location.href) ?? "/");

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
