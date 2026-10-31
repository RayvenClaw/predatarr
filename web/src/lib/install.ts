/**
 * Installing predatarr as an app: registers the service worker and keeps what the browser says
 * about installing, which arrives once, early, whatever page is open.
 */
import { useSyncExternalStore } from "react";

/** Chromium's install offer; no other browser has it, so it is not in the DOM types. */
interface InstallOffer extends Event {
  prompt(): Promise<unknown>;
}

export interface InstallState {
  /** This page runs as the installed app, or was just installed from this tab. */
  installed: boolean;
  /** The browser offers an install that `install()` can open. */
  offered: boolean;
  /** The browser refused the service worker over the certificate, so it will not install. */
  untrusted: boolean;
}

let state: InstallState = { installed: false, offered: false, untrusted: false };
let offer: InstallOffer | undefined;
const listeners = new Set<() => void>();

function update(change: Partial<InstallState>) {
  state = { ...state, ...change };
  listeners.forEach((l) => l());
}

function runsInstalled(): boolean {
  const iosStandalone = (navigator as Navigator & { standalone?: boolean }).standalone === true;
  return iosStandalone || window.matchMedia?.("(display-mode: standalone)").matches === true;
}

async function registerWorker() {
  try {
    // Beside <base href>, which is also its scope: everything below the base path and nothing else.
    await navigator.serviceWorker.register(new URL("sw.js", document.baseURI));
  } catch (e) {
    // How a browser that was talked past a certificate warning answers. Anything else (the server
    // restarting, say) says nothing about installing; the next load tries again.
    if (e instanceof DOMException && e.name === "SecurityError") update({ untrusted: true });
  }
}

/** Call once at startup: the browser's offer fires only once, however early. */
export function startInstallSupport(): void {
  update({ installed: runsInstalled() });
  window.addEventListener("beforeinstallprompt", (e) => {
    offer = e as InstallOffer;
    update({ offered: true });
  });
  window.addEventListener("appinstalled", () => {
    offer = undefined;
    update({ installed: true, offered: false });
  });
  if (!("serviceWorker" in navigator)) return;
  // After the load, so it never competes with the page's own requests.
  if (document.readyState === "complete") void registerWorker();
  else window.addEventListener("load", () => void registerWorker(), { once: true });
}

/** Opens the browser's install dialog. An offer works once; a new one fires if it is declined. */
export async function install(): Promise<void> {
  const current = offer;
  offer = undefined;
  update({ offered: false });
  await current?.prompt();
}

function subscribe(onChange: () => void) {
  listeners.add(onChange);
  return () => {
    listeners.delete(onChange);
  };
}

export function useInstall(): InstallState {
  return useSyncExternalStore(subscribe, () => state);
}

export type Platform = "android" | "ios" | "other";

/** Which steps to show. iPadOS calls itself a Mac, but a Mac has no touch screen. */
export function platform(): Platform {
  const agent = navigator.userAgent;
  if (/android/i.test(agent)) return "android";
  if (/iphone|ipad|ipod/i.test(agent)) return "ios";
  return /macintosh/i.test(agent) && navigator.maxTouchPoints > 1 ? "ios" : "other";
}
