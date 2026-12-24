// What a page change costs: the time until the contents can be used, requests,
// bytes, layout shift and long tasks. Used by measure.mjs and budgets.mjs.
import { sleep } from '../admin-configuration/driver.mjs';

/** Runs in every document before its own scripts. Times are since 1970, so they compare across documents. */
const SPY = `(() => {
  const now = () => performance.timeOrigin + performance.now();
  const tell = (event) => { try { window.speedEvent(JSON.stringify(event)); } catch {} };
  tell({ kind: 'document', at: now() });
  addEventListener('click', (event) => {
    const link = event.target.closest?.('a[href]');
    if (link) { told = ''; tell({ kind: 'click', at: now(), path: link.pathname }); }
  }, true);
  addEventListener('popstate', () => { told = ''; tell({ kind: 'click', at: now(), path: location.pathname }); }, true);
  let told = '';
  let waiting = false;
  const usable = () => {
    const content = document.querySelector('#content') || document.querySelector('main');
    if (!content || document.readyState === 'loading') return false;
    if (content.dataset.route && content.dataset.route !== location.pathname) return false;
    const view = content.querySelector('[data-view]');
    return !content.querySelector('.loading-state') && (!view || view.children.length > 0) && content.textContent.trim() !== '';
  };
  const look = () => {
    if (waiting || told === location.pathname || !usable()) return;
    waiting = true;
    const path = location.pathname;
    // After the frame with the contents was drawn.
    requestAnimationFrame(() => setTimeout(() => {
      waiting = false;
      if (usable() && told !== path && location.pathname === path) { told = path; tell({ kind: 'usable', at: now(), path }); }
    }, 0));
  };
  new MutationObserver(look).observe(document, { childList: true, subtree: true, attributes: true, attributeFilter: ['aria-busy', 'data-route'] });
  addEventListener('DOMContentLoaded', look);
  const observe = (type, use) => { try { new PerformanceObserver((list) => list.getEntries().forEach(use)).observe({ type, buffered: true }); } catch {} };
  observe('layout-shift', (entry) => { if (!entry.hadRecentInput) tell({ kind: 'shift', at: performance.timeOrigin + entry.startTime, value: entry.value, nodes: (entry.sources || []).slice(0, 3).map(({ node }) => node?.nodeName + '.' + (node?.className?.baseVal ?? node?.className ?? '')) }); });
  observe('longtask', (entry) => tell({ kind: 'long', at: performance.timeOrigin + entry.startTime, value: entry.duration }));
  observe('paint', (entry) => { if (entry.name === 'first-contentful-paint') tell({ kind: 'paint', at: performance.timeOrigin + entry.startTime }); });
})();`;

/** Watches a page of the driver. `run(deed, path)` does something and tells what it cost until `path` was usable. */
export async function watch(page) {
  let events = [];
  let requests = new Map();
  let lastTraffic = Date.now();
  page.heard = (method, params) => {
    if (method === 'Runtime.bindingCalled' && params.name === 'speedEvent') events.push(JSON.parse(params.payload));
    if (method === 'Network.requestWillBeSent') {
      lastTraffic = Date.now();
      requests.set(params.requestId, { url: params.request.url, method: params.request.method, type: params.type, bytes: 0, isOpen: params.type !== 'WebSocket', at: params.wallTime * 1000 });
    }
    const request = requests.get(params.requestId);
    if (!request) return;
    if (method === 'Network.requestServedFromCache') request.isCached = true;
    if (method === 'Network.responseReceived') { request.status = params.response.status; request.isCached ||= params.response.fromDiskCache || (params.response.fromServiceWorker && request.url.includes('/static/')); request.headers = params.response.headers; }
    if (method === 'Network.loadingFinished') { request.bytes = params.encodedDataLength; request.isOpen = false; lastTraffic = Date.now(); }
    if (method === 'Network.loadingFailed') { request.isOpen = false; request.failed = params.errorText; }
  };
  await page.cdp('Runtime.addBinding', { name: 'speedEvent' });
  await page.cdp('Page.addScriptToEvaluateOnNewDocument', { source: SPY });

  const quiet = async (still = 400, limit = 15000) => {
    for (const end = Date.now() + limit; Date.now() < end; await sleep(40)) {
      if (Date.now() - lastTraffic > still && ![...requests.values()].some(({ isOpen }) => isOpen)) return true;
    }
    return false;
  };

  return {
    quiet,
    async run(deed, path, { limit = 20000 } = {}) {
      await quiet(300, 4000);
      events = [];
      requests = new Map();
      const began = Date.now();
      await deed();
      let end;
      for (const last = Date.now() + limit; !end && Date.now() < last; await sleep(10)) {
        end = events.find((event) => event.kind === 'usable' && event.path === path);
      }
      await quiet();
      await sleep(150);
      const click = events.find((event) => event.kind === 'click' && event.path === path);
      const start = click?.at ?? began;
      const sent = [...requests.values()].filter(({ url }) => url.startsWith('http'));
      const network = sent.filter(({ isCached }) => !isCached);
      const documents = events.filter(({ kind }) => kind === 'document').length;
      const blocking = await page.js("performance.getEntriesByType('resource').filter(e=>e.renderBlockingStatus==='blocking').map(e=>new URL(e.name).pathname)").catch(() => []);
      return {
        path, time: end ? Math.round(end.at - start) : null,
        paint: Math.round((events.find(({ kind }) => kind === 'paint')?.at ?? NaN) - start) || null,
        documents, blocking: documents ? blocking : [],
        requests: network.length, api: network.filter(({ url }) => url.includes('/game-api/')).length,
        bytes: network.reduce((sum, { bytes }) => sum + bytes, 0),
        shift: events.filter(({ kind }) => kind === 'shift').reduce((sum, { value }) => sum + value, 0),
        shifted: events.filter(({ kind }) => kind === 'shift').flatMap(({ nodes }) => nodes),
        long: events.filter(({ kind }) => kind === 'long').map(({ value }) => Math.round(value)),
        refused: sent.filter(({ status }) => status >= 400).map(({ status, url }) => `${status} ${new URL(url).pathname}`),
        sent
      };
    },
    /** Adds this to every request. The live connection is not slowed: the debugger cannot do that. */
    delay: (ms) => page.cdp('Network.emulateNetworkConditions', { offline: false, latency: ms, downloadThroughput: -1, uploadThroughput: -1 }),
    offline: (offline) => page.cdp('Network.emulateNetworkConditions', { offline, latency: 0, downloadThroughput: -1, uploadThroughput: -1 })
  };
}

/** The pages in the navigation that a player uses most. */
export const PAGES = ['/overview', '/buildings', '/research', '/shipyard', '/defences', '/fleet', '/galaxy', '/moons', '/missiles', '/reports', '/messages', '/notifications', '/chat', '/leaderboard', '/marketplace', '/achievements', '/alliance', '/shop', '/account/settings'];
export const PUBLIC = ['/', '/login', '/register'];

/** Presses the link to a page, wherever it is in the navigation. */
export const press = async (page, path) => {
  await page.js(`(document.querySelectorAll('.rail details').forEach(n=>{n.open=true}),1)`);
  await page.click(`.rail a[href="${path}"]`);
};

/** Presses a language, in a menu that may have to be opened first. */
export const pressLanguage = async (page, tag) => {
  if (await page.js("document.querySelector('.languages details')?.open===false")) await page.click('.languages summary');
  await page.click(`.languages button[value="${tag}"]`);
};

export const percentile =(values, part) => {
  const sorted = values.filter((value) => value !== null).sort((a, b) => a - b);
  return sorted.length ? sorted[Math.min(sorted.length - 1, Math.ceil(sorted.length * part) - 1)] : null;
};
