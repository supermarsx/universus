// The service worker of the player site (UIX-022). `install.rs` puts BUILD,
// SHELL, PAGES and LANGUAGES in front of it and serves it as `/sw.js`.
//
// It keeps files of the site, the page that says "offline", and help pages that
// were read. It never keeps an answer of the game, a page of a player or
// anything about signing in or paying: it leaves those requests to the browser.
// It never sends anything later either.
'use strict';

const FILES = `universus-files-${BUILD}`;
const LOCAL = 'universus-local';
const HELP = 'universus-help-';
/** Files of a build that are kept besides the shell: scripts, texts, pictures of the site. */
const MOST_FILES = 300;
/** Large views of pictures are not kept. */
const MOST_BYTES = 300 * 1024;

self.addEventListener('install', (event) => {
  // Every file name has a digest in it and pages always come from the server,
  // so old and new never mix, and the new worker need not wait.
  self.skipWaiting();
  event.waitUntil(caches.open(FILES).then((kept) => kept.addAll([...SHELL, ...Object.values(LANGUAGES)])));
});

self.addEventListener('activate', (event) => {
  event.waitUntil((async () => {
    // Pages of the build before may still be open.
    const builds = (await caches.keys()).filter((name) => name.startsWith('universus-files-') && name !== FILES);
    // Help pages name files of their own build.
    const help = (await caches.keys()).filter((name) => name.startsWith(HELP));
    await Promise.all([...builds.slice(0, -1), ...help].map((name) => caches.delete(name)));
    // No navigation preload: it would ask twice for each page that the worker
    // leaves alone, and the way back from a provider has a code for one use.
    await self.clients.claim();
  })());
});

/** Without storage, as in some private windows, everything comes from the server. */
const quietly = (work) => work.catch(() => undefined);

async function file(request) {
  const found = await quietly(caches.match(request));
  if (found) return found;
  const answer = await fetch(request);
  if (answer.ok && (answer.headers.get('cache-control') || '').includes('immutable')) {
    const copy = answer.clone();
    quietly((async () => {
      // Counted, because a proxy may leave out the length.
      const isPicture = (copy.headers.get('content-type') || '').startsWith('image/');
      if (isPicture && (await copy.clone().blob()).size > MOST_BYTES) return;
      const kept = await caches.open(FILES);
      if ((await kept.keys()).length < SHELL.length + MOST_FILES) await kept.put(request, copy);
    })());
  }
  return answer;
}

/** The language of the page that was open last. */
async function language() {
  const noted = await quietly(caches.match('/language', { cacheName: LOCAL }).then((found) => found?.text()));
  if (Object.hasOwn(LANGUAGES, noted)) return noted;
  const [wanted] = self.navigator.language.split('-');
  return Object.keys(LANGUAGES).find((tag) => tag.startsWith(wanted)) || Object.keys(LANGUAGES)[0];
}

async function offline() {
  const page = await quietly(caches.match(LANGUAGES[await language()]));
  return page || Response.error();
}

async function page(event, address) {
  try {
    const answer = await fetch(event.request);
    // A password in front of the whole site: a browser asks for it only where
    // no worker stands between.
    if (answer.status === 401 && answer.headers.has('www-authenticate')) {
      return Response.redirect(`/app/enter?next=${encodeURIComponent(address.pathname + address.search)}`);
    }
    if (isHelp(address)) event.waitUntil(quietly(keepHelp(answer.clone(), address)));
    return answer;
  } catch {
    const copy = isHelp(address) && await quietly(caches.match(address.pathname, { cacheName: HELP + await language() }));
    return copy || offline();
  }
}

const isHelp = (address) => /^\/help(\/|$)/.test(address.pathname) && !address.search;

/** Only a page that says itself that it names nobody, with the index of its search. */
async function keepHelp(answer, address) {
  const tag = /^help-(.+)$/.exec(answer.headers.get('x-offline-copy') || '')?.[1];
  if (!answer.ok || !Object.hasOwn(LANGUAGES, tag)) return;
  const html = answer.clone().text();
  await (await caches.open(HELP + tag)).put(address.pathname, answer);
  // The page asks for it only when somebody searches.
  const files = /data-indexes="([^"]*)"/.exec(await html)?.[1].split(' ') || [];
  await Promise.all(files.filter((name) => name.startsWith('/static/')).map((name) => file(new Request(name))));
}

self.addEventListener('fetch', (event) => {
  const { request } = event;
  const address = new URL(request.url);
  if (request.method !== 'GET' || address.origin !== self.location.origin) return;
  // An explicit refresh must reach the network. Normal requests use the full
  // content-addressed URL, so an updated file can never hit an older entry.
  if (address.pathname.startsWith('/static/')) {
    if (!['reload', 'no-store', 'no-cache'].includes(request.cache)) event.respondWith(file(request));
  } else if (request.mode === 'navigate' && (PAGES.includes(address.pathname) || isHelp(address))) event.respondWith(page(event, address));
});

/** A page tells its language, and only that. */
self.addEventListener('message', (event) => {
  const tag = event.data?.language;
  if (!Object.hasOwn(LANGUAGES, tag)) return;
  event.waitUntil(quietly((async () => {
    await (await caches.open(LOCAL)).put('/language', new Response(tag));
    const others = (await caches.keys()).filter((name) => name.startsWith(HELP) && name !== HELP + tag);
    await Promise.all(others.map((name) => caches.delete(name)));
  })()));
});

// A notification never supplies an external URL. Use a fresh authenticated
// navigation so expired sessions take the normal login path.
self.addEventListener('notificationclick', event => {
  event.notification.close();
  const address = event.notification.data?.address;
  const url = new URL('/notifications', self.location.origin);
  if (typeof address === 'string' && /^\/[a-z][a-z0-9/-]*(?:[?#].*)?$/.test(address)) {
    const candidate = new URL(address, url);
    if (candidate.origin === url.origin && PAGES.includes(candidate.pathname)) url.href = candidate.href;
  }
  event.waitUntil(self.clients.openWindow(url.href));
});
