// The header of a page: its picture and facts belong to one planet, and names
// stay text. Run by tests/client.rs, or with `node --test tests/client/`.

import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { test } from 'node:test';

const source = readFileSync(new URL('../../src/client/page_head.js', import.meta.url), 'utf8');
const HOSTILE = '"><img src=x onerror=alert(1)>';
const escapeHtml = (value) => String(value ?? '').replaceAll('&', '&amp;').replaceAll('<', '&lt;').replaceAll('>', '&gt;').replaceAll('"', '&quot;').replaceAll("'", '&#39;');
const planet = (id, more = {}) => ({ id, name: `Planet ${id}`, fieldsUsed: 4, fieldsMax: 163, temperatureMin: -20, temperatureMax: 20, surfaceUrl: `/ground-${id}`, bannerUrl: `/orbit-${id}`, ...more });

/** A header with its four parts, and the event of the shell. */
function page(head, current = null) {
  const parts = Object.fromEntries(['.page-picture', '.page-place', '.page-facts', '.page-action'].map((name) => [name, { innerHTML: '', replaceChildren() { this.innerHTML = ''; } }]));
  const node = { dataset: { head } };
  const listeners = {};
  const colony = { current };
  const look = { picture: ' block' };
  const known = {
    language: 'en-US',
    $: (selector, root) => (root ? parts[selector] : node), t: (key, values = {}) => [key, ...Object.values(values)].join(' '), escapeHtml, colony,
    daytime: { look: () => 'night', watch: () => () => {} },
    numeric: (value) => Number(value) || 0, icon: () => '', formatDuration: (seconds) => `${seconds}s`, serverNow: () => 0, startCountdowns() {},
    galaxyLink: (place) => `[${place.id}]`, pictures: { html: (place, field) => `<img src="${place[field]}">` },
    document: { addEventListener: (type, run) => { listeners[type] = run; }, createElement: () => ({ content: {}, dataset: {}, remove() {} }), body: { append() {} } },
    getComputedStyle: (probe) => ({ getPropertyValue: (name) => (name === '--scene' ? (probe.dataset.head === 'shipyard' ? ' url(/dock)' : '') : look.picture) })
  };
  const { pageHead } = new Function(...Object.keys(known), `${source}\nreturn { pageHead };`)(...Object.values(known));
  pageHead.start();
  const choose = (next) => { colony.current = next; listeners['universus:colony']({ detail: next }); };
  const setPicture = (picture) => { look.picture = picture; listeners.lookchange(); };
  return { pageHead, choose, setPicture, node, text: (name) => parts[name].innerHTML };
}

test('no picture is fetched where none is shown, and it comes with the choice (UIX-026)', () => {
  const { choose, pageHead, setPicture, text } = page('buildings');
  setPicture(' none');
  choose(planet(1));
  assert.equal(text('.page-picture'), '');
  assert.match(text('.page-facts'), /-20 20/);
  assert.equal(pageHead.picturesFor('fleet'), null);
  setPicture(' block');
  assert.match(text('.page-picture'), /ground-1/);
});

test('the planet appears as soon as it is known, from the ground or from orbit (UIX-025)', () => {
  const { choose, text } = page('buildings');
  assert.equal(text('.page-picture'), '');
  choose(planet(1));
  assert.match(text('.page-picture'), /ground-1/);
  const fleet = page('fleet', planet(2));
  assert.match(fleet.text('.page-picture'), /orbit-2/);
  assert.match(fleet.text('.page-facts'), /4 163/);
  assert.match(fleet.text('.page-facts'), /field-share">\(2\.5%\)/);
  assert.match(page('fleet', planet(1, { fieldsUsed: 45 })).text('.page-facts'), /\(27\.6%\)/);
  assert.doesNotMatch(page('fleet', planet(1, { fieldsMax: 0 })).text('.page-facts'), /field-share|NaN|Infinity/);
  // The page of the buildings has a card for its fields.
  assert.doesNotMatch(text('.page-facts'), /163/);
  assert.match(text('.page-facts'), /-20 20/);
});

test('a scene of a page stands in the place of the planet, whose name and figures stay (UIX-025)', () => {
  const { pageHead, text, node } = page('shipyard', planet(1));
  assert.equal(node.dataset.light, 'night');
  assert.equal(text('.page-picture'), '');
  assert.match(text('.page-facts'), /-20 20/);
  assert.match(text('.page-place'), /Planet 1/);
  assert.equal(pageHead.picturesFor('shipyard'), null);
  pageHead.show('fleet');
  assert.equal(node.dataset.light, 'night', 'planet headers keep the local light');
  assert.match(text('.page-picture'), /orbit-1/);
});

test('a quiet page stays without a picture', () => {
  const { choose, pageHead, text } = page('quiet');
  choose(planet(1));
  pageHead.fill({ place: planet(1), facts: [['fields', 'a', 'b']] });
  assert.equal(text('.page-picture') + text('.page-facts'), '');
  assert.equal(pageHead.picturesFor('quiet'), null);
});

test('figures never stand beside the name of another planet', () => {
  const { choose, pageHead, text } = page('moons');
  const moon = planet(5, { planetId: 2, name: 'Moon' });
  pageHead.fill({ place: moon, facts: [['fleet', 'ships', '77']] });
  // The list of planets arrives after the view: the moon stays.
  choose(planet(1));
  assert.match(text('.page-place'), /Moon/);
  assert.match(text('.page-facts'), /77/);
  // The player chooses another planet.
  choose(planet(3));
  assert.match(text('.page-place'), /Planet 3/);
  assert.doesNotMatch(text('.page-facts'), /77/);
  choose(planet(2));
  pageHead.fill({ place: moon, facts: [['fleet', 'ships', '77']] });
  pageHead.show('buildings');
  assert.doesNotMatch(text('.page-facts'), /77/, 'another page');
});

test('names of planets and orders stay text', () => {
  const { pageHead, text } = page('buildings');
  pageHead.fill({ place: planet(1, { name: HOSTILE }), running: { symbol: 'x', text: HOSTILE, endsIn: 9 }, facts: [['x', HOSTILE, HOSTILE]], action: { path: HOSTILE, label: HOSTILE } });
  for (const part of ['.page-place', '.page-facts', '.page-action']) {
    assert.ok(text(part).includes('&lt;img'), part);
    assert.ok(!text(part).includes('<img'), part);
  }
});

/** A new image starts a transfer. Decoding can finish after a replacement. */
function preloadHarness(limit = 2) {
  const transfers = [];
  const connection = { saveData: false };
  const view = { light: 'night', wide: true, picture: 'block' };
  const document = { body: { append() {} }, createElement: () => ({ dataset: {}, remove() {} }) };
  const known = {
    document, navigator: { connection }, meta: () => String(limit),
    window: { location: { origin: 'https://example.test' }, matchMedia: () => ({ matches: view.wide }) },
    colony: { current: planet(1) }, daytime: { look: () => view.light },
    getComputedStyle: (probe) => ({
      getPropertyValue(name) {
        if (name === '--head-picture') return view.picture;
        const { head, light } = probe.dataset;
        if (head === 'orbit') return '';
        if (head === 'other') return 'url(https://other.test/static/scene.0123456789abcdef.webp)';
        if (head === 'live') return 'url(/game-api/planets)';
        if (head === 'mutable') return 'url(/static/scene.webp)';
        return 'url("/static/' + head + '-' + light + '-' + (name === '--scene-large' ? 1920 : 960) + '.0123456789abcdef.webp")';
      }
    }),
    Image: class {
      constructor() { transfers.push(this); }
      removeAttribute(name) { assert.equal(name, 'src'); this.cancelled = true; }
      decode() { return new Promise((resolve, reject) => { this.fail = reject; }); }
    }
  };
  const { preload } = new Function(...Object.keys(known), source + '\nreturn pageHead;')(...Object.values(known));
  return { preload, transfers, view, document, connection };
}

test('scene intent retains only recent immutable files and ignores late decode errors', async () => {
  const { preload, transfers } = preloadHarness();
  ['research', 'shipyard', 'research', 'defences'].forEach(preload);
  assert.equal(transfers.length, 3);
  assert.equal(transfers[0].fetchPriority, 'low');
  assert.match(transfers[0].src, /research-night-1920/);
  assert.equal(transfers[1].cancelled, true);
  assert.equal(transfers[0].cancelled, undefined);
  preload('shipyard');
  transfers[1].fail();
  await Promise.resolve();
  preload('shipyard');
  assert.equal(transfers.length, 4, 'old failure cannot evict the new image');
  transfers[3].fail();
  await Promise.resolve();
  preload('shipyard');
  assert.equal(transfers.length, 5, 'a failed download can be retried');
});

test('scenes respect the device, lighting and opt-outs and never read live data', () => {
  const { preload, transfers, view, document, connection } = preloadHarness();
  ['quiet', 'orbit', 'other', 'live', 'mutable'].forEach(preload);
  connection.saveData = true;
  preload('research');
  connection.saveData = false;
  document.hidden = true;
  preload('research');
  document.hidden = false;
  view.picture = 'none';
  preload('research');
  assert.equal(transfers.length, 0);
  view.picture = 'block';
  view.wide = false;
  view.light = 'day';
  preload('research');
  assert.match(transfers[0].src, /research-day-960/);
  view.light = 'night';
  preload('research');
  assert.match(transfers[1].src, /research-night-960/);
  const off = preloadHarness(0);
  off.preload('research');
  assert.equal(off.transfers.length, 0);
});

test('ranking and notification headers never fall back to colony figures', () => {
  for (const name of ['lobby', 'leaderboard', 'notifications', 'support', 'announcements']) {
    const { pageHead, text, choose } = page(name, planet(1));
    assert.equal(text('.page-place') + text('.page-facts'), '');
    pageHead.fill({ facts: [['ranking', 'Place', '42']] });
    choose(planet(2));
    assert.equal(text('.page-place'), '');
    assert.match(text('.page-facts'), /42/);
    assert.doesNotMatch(text('.page-facts'), /163/);
  }
});
