// ApexOS PWA service worker — makes the web client installable + offline-capable.
// Network-first (cache: 'no-store') for the app shell so an apexos-update deploy
// shows up immediately when online, with CacheStorage as the offline fallback.
// API + WS endpoints are never intercepted (network-only).
const CACHE = 'apexos-web-v3';
const SHELL = [
  '/',
  '/index.html',
  '/style.css',
  '/lib/cockpit.js',
  '/app.js',
  '/manifest.json',
  '/icon.svg',
];

self.addEventListener('install', (e) => {
  e.waitUntil(
    caches.open(CACHE)
      .then((c) => Promise.all(SHELL.map((u) => fetch(u, { cache: 'no-store' }).then((r) => (r.ok ? c.put(u, r) : null)))))
      .then(() => self.skipWaiting())
  );
});

self.addEventListener('activate', (e) => {
  e.waitUntil(
    caches.keys()
      .then((keys) => Promise.all(keys.filter((k) => k !== CACHE).map((k) => caches.delete(k))))
      .then(() => self.clients.claim())
  );
});

self.addEventListener('fetch', (e) => {
  const url = new URL(e.request.url);
  // Never intercept the live agent or bridge surfaces — let API + WS hit network directly.
  if (
    url.pathname.startsWith('/api') ||
    url.pathname.startsWith('/ws') ||
    url.pathname.startsWith('/terminal-ws') ||
    url.pathname.startsWith('/sensor-bridge') ||
    url.pathname.startsWith('/mesh-bridge')
  ) {
    return;
  }
  if (e.request.method !== 'GET') return;

  e.respondWith(
    fetch(e.request, { cache: 'no-store' })
      .then((res) => {
        if (res && res.ok) {
          const copy = res.clone();
          caches.open(CACHE).then((c) => c.put(e.request, copy));
        }
        return res;
      })
      .catch(() => caches.match(e.request).then((hit) => hit || caches.match('/index.html')))
  );
});
