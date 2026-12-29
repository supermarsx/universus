// How src/client/pictures.js waits for pictures of planets. Run by
// tests/client.rs, or with `node --test tests/client/`.

import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { test } from 'node:test';

const source = readFileSync(new URL('../../src/client/pictures.js', import.meta.url), 'utf8');

function page() {
  const seen = { asked: [], waits: [], images: [], drawn: [], ok: true };
  let next = null;
  const helpers = {
    signedOut: false,
    $: () => seen.images.find((image) => image.dataset.waiting) || null,
    $$: () => seen.images.filter((image) => image.dataset.waiting),
    escapeHtml: String,
    safeAssetPath: (value) => (/^\/assets\/[A-Za-z0-9_./-]+$/.test(value || '') ? value : ''),
    captureApi: async (path) => { seen.asked.push(path); return seen.ok ? { ok: true, value: { drawn: seen.drawn } } : { ok: false }; },
    document: { visibilityState: 'visible', addEventListener() {} },
    window: { setTimeout: (run, wait) => { next = run; seen.waits.push(wait); return 1; }, clearTimeout() {} },
    Image: class { async decode() {} }
  };
  const pictures = new Function(...Object.keys(helpers), `${source}\nreturn pictures;`)(...Object.values(helpers));
  /** Puts the markup into the "page", with the picture that the browser chose. */
  const show = (html, chosen) => {
    const attributes = Object.fromEntries([...html.matchAll(/ ([\w-]+)="([^"]*)"/g)].map(([, name, value]) => [name, value]));
    const image = {
      attributes, currentSrc: chosen && `https://game.test${chosen}`, dataset: { waiting: attributes['data-waiting'] },
      classList: { remove() {} },
      hasAttribute: (name) => name in attributes,
      getAttribute: (name) => attributes[name],
      setAttribute: (name, value) => { attributes[name] = value; }
    };
    seen.images.push(image);
    return image;
  };
  return { seen, pictures, show, tick: async () => { const run = next; next = null; await run?.(); } };
}

const planet = { iconUrl: '/assets/planets/icon.webp', bannerUrl: '/assets/planets/b.webp', bannerLargeUrl: '/assets/planets/c.webp', picturesPending: ['iconUrl', 'bannerUrl', 'bannerLargeUrl'] };

test('a finished picture has its size and nobody asks for it', () => {
  const { seen, pictures } = page();
  const html = pictures.html({ ...planet, picturesPending: [] }, 'iconUrl', { alt: 'Planet Ada', width: 40, height: 40 });
  assert.match(html, /src="\/assets\/planets\/icon\.webp" alt="Planet Ada" width="40" height="40"/);
  assert.doesNotMatch(html, /data-waiting/);
  assert.deepEqual(seen.waits, []);
  assert.equal(pictures.html({ iconUrl: 'javascript:x' }, 'iconUrl', {}), '');
  assert.equal(pictures.html(null, 'iconUrl', {}), '');
});

test('the picture replaces the stand-in, and later drawings use it at once', async () => {
  const { seen, pictures, show, tick } = page();
  const icon = show(pictures.html(planet, 'iconUrl', { width: 40, height: 40 }), planet.iconUrl);
  const banner = show(pictures.html(planet, 'bannerUrl', { width: 1280, height: 480, wide: 'bannerLargeUrl' }), planet.bannerLargeUrl);
  show(pictures.html(planet, 'iconUrl', { width: 40, height: 40, lazy: true }), '');
  await tick();
  assert.deepEqual(seen.asked, ['/api/planet-images?names=icon.webp,c.webp'], 'only what is shown, in one request');
  assert.equal(icon.attributes.src, planet.iconUrl);
  seen.drawn = ['icon.webp', 'c.webp'];
  await tick();
  assert.equal(icon.attributes.src, '/assets/planets/icon.webp?drawn');
  assert.equal(icon.dataset.waiting, undefined);
  assert.equal(banner.attributes.srcset, '/assets/planets/b.webp 1280w, /assets/planets/c.webp?drawn 1920w');
  assert.equal(banner.attributes.src, '/assets/planets/b.webp');
  assert.match(pictures.html(planet, 'iconUrl', { width: 40, height: 40 }), /icon\.webp\?drawn"/);
});

test('an icon offers the small globe where there is one, and only that is waited for', async () => {
  const { seen, pictures, show, tick } = page();
  const own = { iconUrl: '/assets/planets/icon.webp', globe64Url: '/assets/planets/tiny.webp', picturesPending: ['globe64Url'] };
  const options = { width: 40, height: 40, small: 'globe64Url' };
  const html = pictures.html(own, 'iconUrl', options);
  assert.match(html, /src="\/assets\/planets\/icon\.webp" srcset="\/assets\/planets\/tiny\.webp 64w, \/assets\/planets\/icon\.webp 128w" sizes="40px"/);
  const icon = show(html, own.globe64Url);
  seen.drawn = ['tiny.webp'];
  await tick();
  assert.deepEqual(seen.asked, ['/api/planet-images?names=tiny.webp']);
  assert.equal(icon.attributes.srcset, '/assets/planets/tiny.webp?drawn 64w, /assets/planets/icon.webp 128w');
  assert.doesNotMatch(pictures.html({ iconUrl: own.iconUrl }, 'iconUrl', options), /srcset/);
});

test('it asks less and less often while nothing comes, also after an error', async () => {
  const { seen, pictures, show, tick } = page();
  show(pictures.html(planet, 'iconUrl', { width: 40, height: 40 }), planet.iconUrl);
  seen.ok = false;
  for (let round = 0; round < 12; round += 1) await tick();
  assert.deepEqual(seen.waits.slice(0, 3), [2000, 3000, 4500]);
  assert.equal(seen.waits.at(-1), 30000);
  seen.images.length = 0;
  await tick();
  const { length } = seen.asked;
  await tick();
  assert.equal(seen.asked.length, length, 'it stops when the pictures are gone');
});

const effects = readFileSync(new URL('../../src/client/image_effects.js', import.meta.url), 'utf8');
const settle = () => new Promise(resolve => setImmediate(resolve));

function effectFrame() {
  const events = {};
  const images = [];
  const frame = {
    dataset: {}, matches: () => false, isConnected: true, querySelectorAll: () => images, contains: image => images.includes(image)
  };
  const make = src => {
    const pending = Promise.withResolvers();
    const image = {
      currentSrc: src, complete: Boolean(src), naturalWidth: src ? 256 : 0, tagName: 'IMG',
      classList: { remove() {} }, closest: () => frame, calls: 0,
      decode() { this.calls += 1; return pending.promise; }
    };
    images.push(image);
    return { image, pending };
  };
  let observe;
  class Observer {
    constructor(run) { observe = run; }
    observe() {}
  }
  const start = () => new Function('document', 'window', 'MutationObserver', effects)({
    querySelectorAll: () => [frame], addEventListener: (key, run) => { events[key] = run; }
  }, { matchMedia: () => ({ addEventListener() {} }) }, Observer);
  return {
    make, start, ready: () => 'effectsReady' in frame.dataset,
    change: target => observe([{ type: 'attributes', target }]),
    fire: (type, target) => events[type]({ type, target })
  };
}

test('cached layers must all decode, and checks leave lazy layers alone until load', async () => {
  const page = effectFrame();
  const base = page.make('ship.webp');
  const idle = page.make('');
  page.start();
  assert.equal(idle.image.calls, 0);
  Object.assign(idle.image, { currentSrc: 'idle.webp', complete: true, naturalWidth: 512 });
  page.fire('load', idle.image);
  base.pending.resolve();
  await settle();
  assert.equal(page.ready(), false);
  idle.pending.resolve();
  await settle();
  assert.equal(page.ready(), true);
  page.fire('error', idle.image);
  assert.equal(page.ready(), false);
});

test('responsive source changes invalidate pending decodes, including failures and recovery', async () => {
  const page = effectFrame();
  const { image, pending } = page.make('day.webp');
  page.start();
  image.currentSrc = 'night.webp';
  const night = Promise.withResolvers();
  image.decode = () => night.promise;
  page.change(image);
  pending.resolve();
  await settle();
  assert.equal(page.ready(), false);
  night.reject(Error('corrupt'));
  await settle();
  assert.equal(page.ready(), false);
  image.decode = async () => {};
  page.fire('load', image);
  await settle();
  assert.equal(page.ready(), true);
  image.complete = false;
  page.change(image);
  assert.equal(page.ready(), false);
});
