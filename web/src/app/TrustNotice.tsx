import { useState } from "react";
import { Link, useLocation } from "react-router";
import { Alert, Button } from "../components/ui";
import { platform, useInstall } from "../lib/install";

const HIDDEN_KEY = "predatarr.trustNotice.hidden";

function hiddenHere(): boolean {
  try {
    return localStorage.getItem(HIDDEN_KEY) === "1";
  } catch {
    return false;
  }
}

/**
 * A phone that does not trust the server's certificate cannot install predatarr: its browser's own
 * Install answers only "This app cannot be installed" and never says why. The steps live in
 * Settings, so every page points there until the device trusts the server or the notice is closed.
 */
export function TrustNotice() {
  const { installed, untrusted } = useInstall();
  const { pathname } = useLocation();
  const [hidden, setHidden] = useState(hiddenHere);
  // A desktop browser talked past the warning on purpose; Settings already shows the steps there.
  if (!untrusted || installed || hidden || platform() === "other") return null;
  if (pathname.startsWith("/settings/system")) return null;
  const hide = () => {
    setHidden(true);
    try {
      localStorage.setItem(HIDDEN_KEY, "1");
    } catch {
      // Private mode: it stays closed until the next load.
    }
  };
  return (
    <Alert>
      <span>
        This device does not trust predatarr's certificate, so your browser cannot install it as an
        app. <Link to="/settings/system#settings-install">Set up this device</Link>
      </span>
      <Button variant="ghost" size="sm" onClick={hide}>
        Not now
      </Button>
    </Alert>
  );
}
