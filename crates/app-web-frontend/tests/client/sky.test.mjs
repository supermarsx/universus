// The moving sky behind the pages for signing in: when it moves, what is
// remembered, and when it rests.
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import test from 'node:test';

const read = (name) => readFileSync(new URL(`../../src/client/${name}`, import.meta.url), 'utf8');

/** The cookies of a browser, as `document.cookie` treats them. */
function cookies(kept = {}) {
  const written = [];
  return {
    written,
    get cookie() { return Object.entries(kept).map(([name, value]) => `${name}=${value}`).join('; '); },
    set cookie(line) {
      written.push(line);
      const [, name, value, age] = line.match(/^([^=]+)=([^;]*);.*Max-Age=(\d+)/);
      if (Number(age)) kept[name] = value; else delete kept[name];
    }
  };
}
function choiceOf(document, protocol = 'https:') {
  return new Function('window', 'document', `${read('motion_choice.js')}\nreturn motionChoice;`)({ location: { protocol } }, document);
}

test('the choice is kept for a year, and nothing else is believed', () => {
  const jar = cookies({ universus_lang: 'de-DE' });
  const choice = choiceOf(jar);
  assert.equal(choice.get(), '');
  assert.deepEqual(jar.written, [], 'asking sets nothing');
  choice.set('always');
  assert.deepEqual(jar.written, ['__Host-universus_motion=always; Path=/; SameSite=Lax; Max-Age=31536000; Secure']);
  assert.equal(choice.get(), 'always');
  choice.forget();
  assert.equal(choice.get(), '');
  assert.equal(choiceOf(cookies({ '__Host-universus_motion': '<b>' })).get(), '');
  const plain = cookies();
  choiceOf(plain, 'http:').set('still');
  assert.equal(plain.written[0], 'universus_motion=still; Path=/; SameSite=Lax; Max-Age=31536000');
});

/** A page for signing in. `wishes` are the media queries that match. */
async function signIn({ jar = cookies(), wishes = [], battery = null, saveData = false, opens = true } = {}) {
  const queries = {};
  const seen = { plays: 0, pauses: 0, opened: 0, asked: [] };
  const element = (tag) => {
    const node = { tag, dataset: {}, listeners: {}, classes: new Set(), removed: false, addEventListener: (name, act) => { node.listeners[name] = act; }, setAttribute() {}, remove() { node.removed = true; } };
    node.classList = { toggle: (name, on) => { if (on) node.classes.add(name); else node.classes.delete(name); }, remove: (name) => node.classes.delete(name) };
    return node;
  };
  const document = Object.assign(jar, {
    readyState: 'complete', visibilityState: 'visible', listeners: {},
    addEventListener(name, act) { this.listeners[name] = act; },
    createElement: element,
    head: { append(node) { seen.asked.push(node.src); node.listeners.load(); } },
    body: { prepend() {} }
  });
  const footer = { after(node) { seen.button = node; } };
  const window = {
    location: { protocol: 'https:' },
    setTimeout: (act) => act(),
    matchMedia: (query) => (queries[query] ??= { matches: wishes.includes(query), addEventListener(_, act) { this.changed = act; } }),
    universusSky: {
      open({ begin, place }) {
        seen.opened += 1;
        if (!opens) return null;
        const canvas = seen.canvas = element('canvas');
        place(canvas);
        window.setTimeout(() => queueMicrotask(() => begin(canvas)));
        return { play: () => { seen.plays += 1; seen.moves = true; }, pause: () => { seen.pauses += 1; seen.moves = false; } };
      }
    }
  };
  class Image { async decode() { seen.asked.push(this.src); } }
  const helpers = {
    window, document, Image, meta: () => '/sky.js', t: (key) => key,
    navigator: { connection: { saveData }, getBattery: battery ? async () => ({ addEventListener() {}, ...battery }) : undefined, hardwareConcurrency: 8 },
    $: (selector) => (selector === '.footer-links .languages' ? footer : { dataset: { surface: '/surface', band: '/band', moon: '/moon' } })
  };
  new Function(...Object.keys(helpers), `${read('motion_choice.js')}const lessMotion = window.matchMedia('(prefers-reduced-motion: reduce)'); const applyMotion = () => {}; ${read('sky_start.js')}\nstartSky();`)(...Object.values(helpers));
  const settle = () => new Promise((done) => setTimeout(done, 5));
  await settle();
  return { seen, queries, document, jar, settle, press: async () => { seen.button.listeners.click(); await settle(); } };
}

const LESS = '(prefers-reduced-motion: reduce)';

test('it moves once the page is there, and stops in a hidden tab', async () => {
  const { seen, document, jar } = await signIn();
  assert.ok(seen.moves && seen.canvas.classes.has('is-live'));
  assert.equal(seen.button.textContent, 'public.sky.pause');
  assert.deepEqual(jar.written, [], 'no cookie without a click');
  document.visibilityState = 'hidden';
  document.listeners.visibilitychange();
  assert.equal(seen.moves, false);
});

test('a device that asks for less motion gets the still picture and the offer', async () => {
  const { seen, jar, press } = await signIn({ wishes: [LESS] });
  assert.equal(seen.opened, 0);
  assert.deepEqual(seen.asked, [], 'and loads nothing for it');
  assert.equal(seen.button.textContent, 'public.sky.play');
  await press();
  assert.ok(seen.moves);
  assert.match(jar.written[0], /^__Host-universus_motion=always;/);
  const next = await signIn({ jar: cookies({ '__Host-universus_motion': 'always' }), wishes: [LESS] });
  assert.ok(next.seen.moves, 'the next visit knows the choice');
});

test('a pause is remembered too', async () => {
  const { seen, jar, press } = await signIn();
  await press();
  assert.equal(seen.moves, false);
  assert.match(jar.written[0], /=still;/);
  const next = await signIn({ jar: cookies({ '__Host-universus_motion': 'still' }) });
  assert.equal(next.seen.opened, 0);
  assert.equal(next.seen.button.textContent, 'public.sky.play');
});

test('nothing moves with a low battery, saved data or more contrast, whatever was chosen', async () => {
  const chosen = () => cookies({ '__Host-universus_motion': 'always' });
  for (const page of [{ battery: { charging: false, level: 0.1 } }, { saveData: true }, { wishes: ['(prefers-contrast: more)'] }, { wishes: ['(forced-colors: active)'] }]) {
    const { seen } = await signIn({ ...page, jar: chosen() });
    assert.equal(seen.opened, 0, JSON.stringify(page));
    assert.ok(seen.button.hidden, JSON.stringify(page));
  }
  const { seen } = await signIn({ battery: { charging: true, level: 0.1 } });
  assert.ok(seen.moves);
});

test('a browser that can draw nothing keeps the still picture, without a button', async () => {
  const { seen } = await signIn({ opens: false });
  assert.ok(seen.button.removed);
});

/** `sky.js` in a browser without a graphics card. Time passes with `pass`. */
function lightSky(density = 1) {
  let visible;
  let now = 0;
  const listeners = {};
  let waiting = [];
  let pictures = 0;
  const context = (canvas) => new Proxy({}, {
    get(kept, name) {
      if (name in kept) return kept[name];
      if (name === 'createImageData' || name === 'getImageData') return (...sizes) => { const [width, height] = sizes.slice(-2); return { data: new Uint8ClampedArray(width * height * 4) }; };
      if (name.startsWith('create')) return () => ({ addColorStop() {} });
      if (name === 'drawImage' && canvas.shown) return (...parts) => { if (parts.length === 9) pictures += 1; };
      return () => {};
    }
  });
  const canvas = () => { const node = { clientWidth: 300, clientHeight: 200, addEventListener() {}, remove() {} }; const own = context(node); node.getContext = (kind) => (kind === '2d' ? own : null); return node; };
  const window = {
    innerWidth: 300, innerHeight: 200, devicePixelRatio: density,
    addEventListener: (name, act) => { (listeners[name] ??= []).push(act); }, removeEventListener() {},
    setTimeout: (act, wait) => waiting.push([now + wait, act]), clearTimeout() { waiting = []; },
    requestAnimationFrame: (act) => waiting.push([now + 16, act]), cancelAnimationFrame() { waiting = []; }
  };
  const helpers = { window, document: { createElement: canvas }, performance: { now: () => now }, ResizeObserver: class { observe() {} unobserve() {} disconnect() {} } };
  new Function(...Object.keys(helpers), read('sky.js'))(...Object.values(helpers));
  const scene = window.universusSky.open({ pictures: {}, place: (node) => { visible = node; node.shown = true; } });
  return {
    pixels: () => [visible.width, visible.height],
    scene,
    input: (name) => listeners[name].forEach((act) => act({ pointerType: 'mouse', clientX: 1, clientY: 1 })),
    /** How many pictures were drawn in these seconds. */
    pass(seconds) {
      const before = pictures;
      const end = now + seconds * 1000;
      while (waiting.length && waiting[0][0] <= end) { const [at, act] = waiting.shift(); now = at; act(at); }
      now = end;
      return pictures - before;
    }
  };
}

test('without a graphics card it draws about eight times a second and rests after three minutes', () => {
  const { scene, pass, input } = lightSky();
  scene.play();
  pass(1);
  const drawn = pass(10);
  assert.ok(drawn >= 70 && drawn <= 100, `${drawn} pictures in ten seconds`);
  pass(100);
  input('keydown');
  assert.ok(pass(170) > 1000, 'three minutes count from the last input');
  pass(20);
  assert.equal(pass(60), 0, 'nobody is there');
  input('pointermove');
  assert.ok(pass(10) >= 70, 'and it goes on');
  scene.pause();
  input('pointermove');
  assert.equal(pass(10), 0, 'a pause by hand is not ended by a movement');
});

test('the software sky resolves high-density phones at twice the CSS size', () => {
  const { scene, pass, pixels } = lightSky(2);
  scene.play();
  assert.ok(pass(1) > 1);
  assert.deepEqual(pixels(), [600, 400]);
  scene.stop();
});
