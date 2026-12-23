// Lets the app start at once, and say so when the server is away. Keeps only the app itself:
// nothing about the household, and no covers.
const CACHE = "otonari";
const HASHED = /[-_.][0-9a-f]{16}[_.]/;

self.addEventListener("install", () => self.skipWaiting());
self.addEventListener("activate", (event) => event.waitUntil(self.clients.claim()));

self.addEventListener("fetch", (event) => {
  const { request } = event;
  const url = new URL(request.url);
  if (request.method !== "GET" || url.origin !== location.origin) return;
  if (HASHED.test(url.pathname)) event.respondWith(file(request));
  else if (request.mode === "navigate" && !/^\/(api|auth)\//.test(url.pathname))
    event.respondWith(page(request));
});

async function file(request) {
  const cache = await caches.open(CACHE);
  const known = await cache.match(request);
  if (known) return known;
  const answer = await fetch(request);
  if (answer.ok) await cache.put(request, answer.clone());
  return answer;
}

async function page(request) {
  const cache = await caches.open(CACHE);
  try {
    const answer = await fetch(request);
    if (answer.ok && answer.headers.get("content-type")?.startsWith("text/html")) {
      const text = await answer.clone().text();
      await cache.put("/", answer.clone());
      await forget(cache, text);
    }
    return answer;
  } catch (error) {
    const known = await cache.match("/");
    if (known) return known;
    throw error;
  }
}

// Drops the files of older versions.
async function forget(cache, text) {
  for (const { url } of await cache.keys()) {
    const name = url.split("/").pop();
    if (name && !text.includes(name)) await cache.delete(url);
  }
}
