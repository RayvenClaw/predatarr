// The service worker that lets browsers offer predatarr as an installed app. It only answers a page
// load the server cannot reach, with one static page. It stores nothing else on purpose: API answers
// are private to whoever is signed in and must end with the session, and hashed bundle files already
// sit in the HTTP cache for good.

const CACHE = "predatarr-1";
const OFFLINE = "offline.html";

self.addEventListener("install", (event) => {
  event.waitUntil(
    Promise.all([
      caches.open(CACHE).then((cache) => cache.add(OFFLINE)),
      // Everything but a page load skips this worker, so an API call, a poster or a video segment
      // never wakes it. Where the browser has no such routes the handler below lets them pass.
      event.addRoutes?.({ condition: { not: { requestMode: "navigate" } }, source: "network" }),
    ]).then(() => self.skipWaiting()),
  );
});

self.addEventListener("activate", (event) => {
  event.waitUntil(
    (async () => {
      for (const name of await caches.keys()) {
        if (name !== CACHE) await caches.delete(name);
      }
      // Starts the page's fetch alongside this worker's own start-up instead of after it.
      await self.registration.navigationPreload?.enable();
      await self.clients.claim();
    })(),
  );
});

self.addEventListener("fetch", (event) => {
  if (event.request.mode !== "navigate") return;
  event.respondWith(
    (async () => {
      try {
        return (await event.preloadResponse) ?? (await fetch(event.request));
      } catch {
        return (await caches.match(OFFLINE)) ?? Response.error();
      }
    })(),
  );
});
