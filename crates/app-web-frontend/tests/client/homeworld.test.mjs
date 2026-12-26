// The living picture of a planet or moon: its hour (IMG-017), what stands in it
// (IMG-018, IMG-020) and which pictures it uses (IMG-021). Run by
// tests/client.rs, or with `node --test tests/client/`.

import assert from 'node:assert/strict';
import { readdirSync, readFileSync } from 'node:fs';
import { test } from 'node:test';

const read = (path) => readFileSync(new URL(`../../${path}`, import.meta.url), 'utf8');
const texts = Object.assign({}, ...['gameplay', 'shell'].map((area) => JSON.parse(read(`locales/en-US/${area}.json`))));

/** The scripts with a page around them. `now` is the clock of the server in ms. */
function page({ now = 0, kept = {} } = {}) {
  const clock = { now, timers: [] };
  const t = (key, values = {}) => {
    assert.ok(key in texts, key);
    const text = typeof texts[key] === 'string' ? texts[key] : texts[key].other;
    return text.replace(/\{(\w+)\}/g, (_, name) => String(values[name]));
  };
  const known = {
    document: { addEventListener: () => {}, visibilityState: 'visible',
      get cookie() { return kept.cookie || ''; }, set cookie(value) { kept.cookie = value; } },
    window: {
      location: { protocol: 'https:' },
      setTimeout: (run, wait) => { clock.timers.push({ run, wait }); return clock.timers.length; },
      clearTimeout: () => {}
    },
    registerTip() {}, navigator: {}, t, texts, language: 'en-US', meta: () => '', serverNow: () => clock.now,
    numeric: (value) => Number(value) || 0, escapeHtml: String, pretty: String, formatNumber: String,
    icon: (name) => `<i ${name}></i>`, resourceName: (name) => name
  };
  const files = ['src/client/gameplay/shared.js', 'src/client/gameplay/fleet.js', 'src/client/daytime.js', 'src/client/gameplay/homeworld.js'];
  const parts = new Function(...Object.keys(known), `${files.map(read).join('\n')}
    return { daytime, sunTimes, parentShadow, battleAftermath, SCENE_STEPS, stepOf, debrisPieces, unitsInPicture, fleetsInPicture, thingsInPicture, groupBox, clearOf, anchorage, freeSpot, livingPoints, SHIPS_BY_SIZE, FLYING };`)(...Object.values(known));
  return { ...parts, clock, kept };
}

const HOUR = 3600;
const world = { id: 7, name: 'Terra', galaxy: 1, system: 2, position: 3, day: { lengthSeconds: 4 * HOUR, offsetSeconds: 0 } };
const names = (things) => things.map(({ name }) => name);

test('the hour follows from the clock of the server, the same on every device', () => {
  const at = (hours) => page({ now: hours * HOUR * 1000 }).daytime.at(world);
  assert.equal(at(0.1).part, 'dawn');
  assert.equal(at(1).part, 'day');
  assert.equal(at(1).night, 0);
  assert.equal(at(2.1).part, 'dusk');
  assert.equal(at(3).part, 'night');
  assert.equal(at(3).night, 1);
  assert.deepEqual(at(3), at(3));
  assert.equal(at(5).part, 'day', 'the next day');
  assert.equal(at(1).changesAt, 2 * HOUR * 1000);
});

test('the two twilight windows follow the server offset even during manual previews', () => {
  const { daytime, clock } = page();
  const place = { day: { ...world.day, offsetSeconds: 100 } };
  const expected = {
    dawn: { begins: -100000, middle: 332000, ends: 764000 },
    dusk: { begins: 7100000, middle: 7532000, ends: 7964000 }
  };
  assert.equal(daytime.events({}), null);
  assert.deepEqual(daytime.events(place), expected);
  daytime.choose('night');
  assert.deepEqual(daytime.events(place), expected);
  clock.now = expected.dawn.ends;
  assert.equal(daytime.events(place).dawn.begins, 14300000);
  assert.deepEqual(daytime.events(place).dusk, expected.dusk);
});

test('the local phase badge and its UTC tooltip keep following the clock while previewing night', () => {
  const { daytime, clock, sunTimes } = page();
  const actual = { actual: true };
  daytime.choose('night');
  assert.equal(daytime.at(world, actual).part, 'dawn');
  assert.equal(sunTimes({}), null);
  assert.deepEqual(sunTimes(world), {
    icon: 'clock', title: 'Server time · UTC',
    rows: [
      ['Sunrise', '00:07:12'], ['Dawn', '00:00:00 – 00:14:24'],
      ['Sunset', '02:07:12'], ['Dusk', '02:00:00 – 02:14:24']
    ]
  });
  const seen = [];
  const stop = daytime.watch(world, ({ part }) => seen.push(part), actual);
  clock.now = daytime.events(world).dawn.ends + 1;
  clock.timers.at(-1).run();
  assert.deepEqual(seen, ['day']);
  assert.equal(daytime.look(world), 'night');
  assert.equal(sunTimes(world).rows[0][1], '04:07:12');
  clock.now = 23 * HOUR * 1000;
  assert.match(sunTimes(world).rows[0][1], /Jan 2 00:07:12/);
  stop();
});

test('pictures with two variants switch at sunrise and sunset inside twilight', () => {
  const { daytime, clock } = page();
  const seen = [];
  const stop = daytime.watch(world, ({ part }) => seen.push([part, daytime.look(world)]));
  const { dawn, dusk } = daytime.events(world);
  for (const boundary of [dawn.middle, dawn.ends, dusk.begins, dusk.middle, dusk.ends]) {
    while (clock.now + clock.timers.at(-1).wait < boundary) {
      clock.now += clock.timers.at(-1).wait;
      clock.timers.at(-1).run();
    }
    assert.ok(Math.abs(clock.now + clock.timers.at(-1).wait - boundary) < 50);
    clock.now = boundary + 1;
    clock.timers.at(-1).run();
  }
  assert.deepEqual(seen, [['dawn', 'day'], ['day', 'day'], ['dusk', 'day'], ['dusk', 'night'], ['night', 'night']]);
  stop();
});

test('dusk and dawn are soft: no step in the light of the whole day', () => {
  let last = page({ now: 0 }).daytime.at(world).night;
  assert.equal(last, 1);
  const { daytime, clock } = page();
  for (let second = 0; second <= 4 * HOUR; second += 10) {
    clock.now = second * 1000;
    const { night } = daytime.at(world);
    assert.ok(Math.abs(night - last) < 0.03, `${second}: ${last} to ${night}`);
    last = night;
  }
});

test('a choice by hand holds for all places and is told to those who watch', () => {
  const { daytime, kept, clock } = page({ now: HOUR * 1000 });
  const heard = [];
  const end = daytime.watch(world, (state) => heard.push(state.part));
  daytime.choose('night');
  assert.deepEqual(daytime.at(world), { part: 'night', night: 1, changesAt: null, byHand: true });
  assert.equal(daytime.look({}), 'night');
  assert.equal(page({ kept }).daytime.choice(), 'night', 'after a reload');
  daytime.choose('nonsense');
  assert.equal(daytime.choice(), 'night');
  daytime.choose('auto');
  assert.deepEqual(heard, ['night', 'day']);
  // The timer of the next change tells as well.
  clock.now = 3 * HOUR * 1000;
  clock.timers.at(-1).run();
  assert.deepEqual(heard, ['night', 'day', 'night']);
  end();
  daytime.choose('day');
  assert.equal(heard.length, 3);
});

test('a place without a day is in daylight', () => {
  const { daytime } = page();
  assert.equal(daytime.look(null), 'day');
  assert.equal(daytime.look({ day: { lengthSeconds: 0 } }), 'day');
});

const empty = { at: world, kind: 'planet', moon: null, fleets: [], attacks: [], builds: [], units: [] };

test('an empty planet has nothing in its picture', () => {
  const { thingsInPicture } = page();
  assert.deepEqual(thingsInPicture(empty, 0), []);
  const nothing = { ...world, ships: { cruiser: 0, solarSatellite: 0 }, defences: { rocketLauncher: 0 }, missiles: {}, debris: null };
  assert.deepEqual(thingsInPicture({ ...empty, at: nothing }, 0), []);
  assert.deepEqual(thingsInPicture({ ...empty, at: { ...world, debris: { metal: 0, crystal: 0, deuterium: 0 } } }, 0), []);
});

test('whatever is there in a noticeable amount is in the picture, and leads to its page', () => {
  const { thingsInPicture } = page();
  const full = {
    ...empty,
    at: { ...world, ships: { cruiser: 3, solarSatellite: 12 }, defences: { rocketLauncher: 20 }, missiles: { interplanetaryMissile: 2 }, debris: { metal: 9000, crystal: 4000, deuterium: 0 } },
    moon: { id: 9, name: 'Luna' },
    builds: [{ status: 'queued', buildingType: 'metal_mine', levelTarget: 4 }],
    units: [{ status: 'queued', shipType: 'cruiser', count: 5 }]
  };
  const things = thingsInPicture(full, 0);
  assert.deepEqual(names(things), ['moon', 'debris', 'satellites', 'ships', 'building', 'yard', 'defences', 'missiles']);
  const path = Object.fromEntries(things.map((thing) => [thing.name, thing.path]));
  assert.equal(path.moon, '/moons?moon=9');
  assert.equal(path.debris, '/fleet?mission=harvest&to=1:2:3&kind=debris');
  assert.equal(path.ships, '/fleet');
  const text = Object.fromEntries(things.map((thing) => [thing.name, thing.text]));
  assert.match(text.debris, /9000 metal and 4000 crystal/);
  assert.doesNotMatch(text.debris, /deuterium/);
  assert.match(text.building, /Metal mine to level 4/);
  assert.match(text.moon, /Luna/);
  // Work that only waits is not being done.
  const waiting = thingsInPicture({ ...empty, builds: [{ status: 'waiting', buildingType: 'metal_mine', levelTarget: 4 }] }, 0);
  assert.deepEqual(waiting, []);
});

test('a moon shows its planet and its own buildings, never those of others', () => {
  const { thingsInPicture } = page();
  const moon = { id: 9, name: 'Luna', galaxy: 1, system: 2, position: 3, buildings: { lunarBase: 2, jumpGate: 1, sensorPhalanx: 0 } };
  const things = thingsInPicture({ ...empty, at: moon, kind: 'moon', parent: world }, 0);
  assert.deepEqual(names(things), ['parent', 'buildings']);
  assert.deepEqual(things[1].sprites.map(({ key }) => key), ['lunar_base', 'jump_gate']);
  assert.deepEqual(names(thingsInPicture({ ...empty, at: { ...moon, buildings: {} }, kind: 'moon', parent: null }, 0)), []);
});

test('the steps are those of the specification', () => {
  const { SCENE_STEPS, stepOf } = page();
  const spec = readFileSync(new URL('../../../../specification/spec-features.md', import.meta.url), 'utf8');
  const written = Object.fromEntries([...spec.matchAll(/^\| `scene:(\w+)` \| ([^|]+) \|/gm)]
    .map(([, name, steps]) => [name, steps.split(';').map((step) => step.trim().split(' → ').map((part) => Number(part.replaceAll(',', ''))))]));
  assert.deepEqual(written, SCENE_STEPS);
  for (const [name, steps] of Object.entries(SCENE_STEPS)) {
    assert.equal(stepOf(name, steps[0][0] - 1), 0, `${name}: below the first step`);
    steps.forEach(([from, shown], index) => {
      assert.equal(stepOf(name, from), shown);
      if (index) assert.equal(stepOf(name, from - 1), steps[index - 1][1]);
      assert.ok(shown > (steps[index - 1]?.[1] ?? 0), `${name} grows`);
    });
  }
});

test('debris looks like what it is made of', () => {
  const { debrisPieces } = page();
  const count = (pieces, name) => pieces.filter((piece) => piece === name).length;
  assert.deepEqual(debrisPieces(null), []);
  assert.deepEqual(debrisPieces({ metal: 299, crystal: 0, deuterium: 0 }), []);
  assert.deepEqual(debrisPieces({ metal: 300, crystal: 0, deuterium: 0 }), ['metal', 'metal', 'metal']);
  const mixed = debrisPieces({ metal: 75000, crystal: 25000, deuterium: 0 });
  assert.equal(mixed.length, 16);
  assert.equal(count(mixed, 'metal'), 12);
  assert.equal(count(mixed, 'deuterium'), 0);
  const small = debrisPieces({ metal: 800, crystal: 100, deuterium: 100 });
  assert.deepEqual([small.length, count(small, 'crystal'), count(small, 'deuterium')], [3, 1, 1]);
});

test('of many kinds the largest are shown, and every ship that flies has a size', () => {
  const { unitsInPicture, SHIPS_BY_SIZE, FLYING } = page();
  assert.deepEqual([...SHIPS_BY_SIZE].sort(), [...FLYING].sort());
  const all = Object.fromEntries(FLYING.map((key) => [key, 1]));
  const shown = unitsInPicture(all, SHIPS_BY_SIZE);
  assert.equal(shown.length, 6);
  assert.equal(shown[0].key, 'deathstar');
});

test('fleets are in the picture only while they are near', () => {
  const { fleetsInPicture } = page();
  const fleet = { fleetId: 1, status: 'outbound', origin: '[1:1:1]', originKind: 'planet', destination: '[1:2:3]', targetKind: 'planet', departedAt: 0, phaseDueAt: 1000 };
  const ways = (list, now, kind = 'planet', attacks = []) => fleetsInPicture(world, kind, list, attacks, now).map(({ way }) => way);
  assert.deepEqual(ways([fleet], 600), []);
  assert.deepEqual(ways([fleet], 800), ['arriving']);
  assert.deepEqual(ways([fleet], 800, 'moon'), [], 'it flies to the planet, not to its moon');
  assert.deepEqual(ways([fleet], 1000), []);
  assert.deepEqual(ways([{ ...fleet, origin: '[1:2:3]', destination: '[1:9:9]' }], 100), ['leaving']);
  assert.deepEqual(ways([{ ...fleet, origin: '[1:2:3]', destination: '[1:9:9]' }], 400), []);
  assert.deepEqual(ways([{ ...fleet, status: 'returning', origin: '[1:2:3]', destination: '[1:9:9]' }], 900), ['arriving']);
  assert.deepEqual(ways([{ ...fleet, status: 'holding' }], 100), ['holding']);
  assert.deepEqual(ways([{ ...fleet, status: 'completed' }], 900), []);
  // An enemy only as the page already tells it.
  const attack = { at: 1000, ownTarget: true, target: { galaxy: 1, system: 2, position: 3, kind: 'planet' } };
  assert.deepEqual(ways([], 900, 'planet', [attack]), ['hostile']);
  assert.deepEqual(ways([], 100, 'planet', [attack]), []);
  assert.deepEqual(ways([], 900, 'planet', [{ ...attack, ownTarget: false }]), []);
  assert.deepEqual(ways([], 900, 'planet', [{ ...attack, missiles: true }]), []);
});

test('the link of a group is the box around its pieces, which stay where they are', () => {
  const { groupBox } = page();
  const spread = [{ x: 0.3, y: 0.4, size: 0.06 }, { x: 0.5, y: 0.2, size: 0.04 }, { x: 0.42, y: 0.7, size: 0.05 }];
  const alone = [{ x: 0.995, y: 0.02, size: 0.02 }];
  for (const [pieces, least] of [[spread, [0.01, 0.02]], [alone, [0.05, 0.12]]]) {
    const box = groupBox(pieces, least);
    assert.ok(box.left >= 0 && box.top >= 0 && box.left + box.width <= 1 + 1e-9 && box.top + box.height <= 1 + 1e-9);
    assert.ok(box.width >= least[0] && box.height >= least[1], 'large enough to be hit');
    box.pieces.forEach((piece, index) => {
      const { x, y, size } = pieces[index];
      assert.ok(Math.abs(box.left + piece.x * box.width - x) < 1e-9);
      assert.ok(Math.abs(box.top + piece.y * box.height - y) < 1e-9);
      assert.ok(Math.abs(piece.size * box.height - size) < 1e-9);
      if (pieces === spread) {
        assert.ok(x - size * 0.1875 >= box.left - 1e-9 && x + size * 0.1875 <= box.left + box.width + 1e-9);
        assert.ok(y - size / 2 >= box.top - 1e-9 && y + size / 2 <= box.top + box.height + 1e-9);
      }
    });
  }
});

test('ships do not lie over the moon or the planet in the sky, wherever it stands', () => {
  const { groupBox, clearOf } = page();
  const ships = [{ x: 0.24, y: 0.42, size: 0.06 }, { x: 0.31, y: 0.55, size: 0.06 }, { x: 0.27, y: 0.48, size: 0.05 }];
  for (let turn = 0; turn <= 40; turn += 1) {
    const body = { x: 0.08 + turn * 0.01, y: 0.2 + (turn % 9) * 0.04, size: 0.28 };
    const moved = clearOf(ships, body, 0.99);
    const box = groupBox(moved);
    const over = box.left < body.x + body.size * 0.1875 && box.left + box.width > body.x - body.size * 0.1875 && box.top < body.y + body.size / 2 && box.top + box.height > body.y - body.size / 2;
    assert.ok(!over, `the planet at ${body.x}, ${body.y} can be reached`);
    assert.ok(box.top + box.height <= 0.99 + 1e-9, 'within the part that is seen');
    const down = moved[0].y - ships[0].y;
    moved.forEach((ship, index) => assert.ok(Math.abs(ship.y - ships[index].y - down) < 1e-9 && ship.x === ships[index].x, 'the ships stay together'));
  }
  assert.deepEqual(clearOf(ships, { x: 0.8, y: 0.5, size: 0.28 }, 0.99), ships, 'nothing moves without a reason');
  assert.deepEqual(clearOf(ships, null, 0.99), ships);
  assert.ok(groupBox(clearOf(ships, { x: 0.27, y: 0.8, size: 0.4 }, 0.9)).top <= 0.9, 'too little room: as far as it goes');
});

test('ships at anchor stand loosely, none on another, even when there are as many as fit', () => {
  const { anchorage } = page();
  const ships = Array.from({ length: 24 }, (_, index) => anchorage(index, 0.02));
  const at = ({ degrees, away }) => [Math.cos(degrees * Math.PI / 180) * (1.12 + away) * 0.75, Math.sin(degrees * Math.PI / 180) * (1.12 + away) * 0.75];
  ships.forEach((ship, index) => ships.slice(0, index).forEach((other) => {
    const [[x, y], [u, v]] = [at(ship), at(other)];
    assert.ok(Math.hypot(x - u, y - v) >= 0.02, `ship ${index} has room`);
  }));
  assert.ok(ships.every(({ size }) => size < 0.05), 'small beside a planet');
  assert.equal(anchorage(3, 0.058).size, 0.058, 'on a small picture still to be seen');
});

test('fleets that left together stand side by side, within the part that is seen', () => {
  const { freeSpot } = page();
  const hold = (at) => ({ ...at, x: Math.min(0.8, Math.max(0.2, at.x)), y: Math.min(0.9, Math.max(0.1, at.y)) });
  for (const start of [{ x: 0.5, y: 0.5, size: 0.075 }, { x: 0.1, y: 0.95, size: 0.075 }]) {
    const taken = [];
    for (let fleet = 0; fleet < 12; fleet += 1) taken.push(freeSpot(start, taken, 0.135, hold));
    assert.deepEqual(taken[0], hold(start), 'the first one stays where it belongs');
    taken.forEach((at, index) => {
      assert.deepEqual(at, hold(at));
      for (const other of taken.slice(index + 1)) assert.ok(Math.max(Math.abs(at.x - other.x) * 8 / 3, Math.abs(at.y - other.y)) > 0.134, 'the boxes do not overlap');
    });
  }
});

test('departing fleets leave the ships link reachable at the cropped edge of a phone', () => {
  const { freeSpot, groupBox } = page();
  for (const width of [280, 350]) {
    const height = 208;
    const stage = height * 8 / 3;
    const room = 28 / height;
    const least = [28 / stage, room];
    const edge = (stage - width) / 2 / stage;
    const hold = (at) => ({ ...at, x: Math.max(edge + least[0] / 2, at.x), y: Math.min(1 - room / 2, Math.max(room / 2, at.y)) });
    const ships = groupBox([{ x: edge + 0.02, y: 0.4, size: 0.06 }, { x: edge + 0.08, y: 0.68, size: 0.06 }], least);
    for (const x of [0.1, edge + 0.04, edge + 0.1]) {
      const taken = [];
      for (let fleet = 0; fleet < 2; fleet += 1) {
        const at = freeSpot({ x, y: 0.62, size: 0.075 }, taken, room, hold, [ships]);
        const box = groupBox([at], least);
        assert.ok(box.left >= edge - 1e-9);
        assert.ok(box.left >= ships.left + ships.width || box.top >= ships.top + ships.height || box.top + box.height <= ships.top);
        assert.equal(at.size, 0.075, 'the symbol retains its size');
        taken.push(at);
      }
      assert.notDeepEqual(taken[0], taken[1]);
    }
  }
});

test('the pictures lie below what stands in front of them', () => {
  assert.match(read('src/styles/homeworld.css'), /\.scene-pictures \{ isolation: isolate; \}/);
});

test('stars and lights are found where they are, and their number is bounded', () => {
  const { livingPoints } = page();
  const [width, height] = [200, 80];
  const picture = (paint) => {
    const data = new Uint8ClampedArray(width * height * 4);
    for (let y = 0; y < height; y += 1) for (let x = 0; x < width; x += 1) data.set([...paint(x, y), 255], (y * width + x) * 4);
    return { data, width, height };
  };
  const dark = livingPoints(picture(() => [8, 8, 12]), { horizon: 0.5, orbit: true });
  assert.deepEqual([dark.lights.length, dark.glints.length, dark.embers.length], [0, 0, 0]);
  const one = livingPoints(picture((x, y) => (x === 40 && y === 20 ? [240, 240, 240] : [8, 8, 12])), { horizon: 0.5, orbit: true });
  assert.deepEqual(one.lights.map(({ x, y }) => [x, y]), [[0.2, 0.25]]);
  const many = livingPoints(picture((x, y) => (x % 10 === 0 && y % 10 === 0 ? [240, 240, 240] : [8, 8, 12])), { horizon: 0.5, orbit: true });
  assert.ok(many.lights.length > 60 && many.lights.length <= 90);
  const lava = livingPoints(picture(() => [240, 120, 30]), { horizon: 0.5, orbit: false });
  assert.equal(lava.embers.length, 26);
});

test('every picture the engine offers is used by a page', () => {
  const gateway = readFileSync(new URL('../../../app-api-gateway/src/routes/planet_images.rs', import.meta.url), 'utf8');
  const list = /\[&str; \d+\] = \[([^\]]*"globe1024Url"[^\]]*)\]/.exec(gateway);
  assert.ok(list, 'the list of all addresses');
  const offered = [...list[1].matchAll(/"(\w+Url)"/g)].map(([, name]) => name);
  assert.ok(offered.length >= 14);
  const folder = new URL('../../src/client/', import.meta.url);
  const scripts = readdirSync(folder, { recursive: true }).filter((name) => name.endsWith('.js')).map((name) => readFileSync(new URL(name.replaceAll('\\', '/'), folder), 'utf8')).join('\n');
  assert.deepEqual(offered.filter((name) => !new RegExp(`['"]${name}['"]`).test(scripts)), []);
});

test('tidal lock keeps the actual badge in twilight across previews, reloads and days', () => {
  const { daytime, clock, sunTimes } = page();
  const place = { day: { tidallyLocked: true, lengthSeconds: 1000, offsetSeconds: 98 } };
  const labels = [];
  const stop = daytime.watch(place, state => labels.push(state.part));
  assert.equal(daytime.events(place), null);
  assert.equal(daytime.at(place).changesAt, null);
  assert.equal(clock.timers.length, 0);
  assert.match(daytime.globeClock(place), /data-cycle="1000:98:1"/);
  clock.now += 123456789;
  for (const preview of ['night', 'day']) {
    daytime.choose(preview);
    assert.equal(daytime.look(place), preview);
    assert.equal(daytime.at(place, { actual: true }).part, 'twilight');
    assert.match(sunTimes(place).text, /horizon/);
  }
  daytime.choose('auto');
  assert.deepEqual(labels, ['night', 'day', 'twilight']);
  assert.equal(page({ now: clock.now }).daytime.at(place).part, 'twilight');
  stop();
});

test('the lunar sky phases the parent around local noon with opposite quarter discs', () => {
  const { daytime, clock, sunTimes, parentShadow } = page();
  const moon = { day: { moon: true, lengthSeconds: 100, offsetSeconds: 3 } };
  const phase = seconds => { clock.now = seconds * 1000; return daytime.parentPhase(moon); };
  const dawn = phase(0);
  assert.ok(Math.abs(dawn.lit - 0.5) < 1e-6);
  assert.match(parentShadow(dawn, false), /A0.000 /);
  assert.equal(phase(25).lit, 0);
  assert.match(parentShadow(phase(25), true), /A27.2 /);
  assert.match(sunTimes(moon).note, / 0%/);
  const dusk = phase(50);
  assert.notEqual(dawn.right, dusk.right);
  assert.ok(Math.abs(dusk.lit - 0.5) < 1e-6);
  assert.equal(parentShadow(phase(75), false), '');
  assert.equal(phase(175).lit, 1);
  daytime.choose('day');
  assert.equal(daytime.parentPhase(moon).lit, 0);
  assert.match(sunTimes(moon).note, / 100%/);
});

test('battle effects follow the newest visible report, shield inventory and exact deadlines', () => {
  const { battleAftermath } = page();
  const at = { latestBattleAt: 100, defences: { smallShieldDome: 1 } };
  assert.equal(battleAftermath(at, 99), null);
  assert.deepEqual(battleAftermath(at, 100), { smoke: true, shield: true, remaining: 10 });
  assert.equal(battleAftermath({ latestBattleAt: 100 }, 100).shield, false);
  assert.equal(battleAftermath({ ...at, defences: { large_shield_dome: 1 } }, 109).shield, true);
  assert.deepEqual(battleAftermath(at, 110), { smoke: true, shield: false, remaining: 1790 });
  assert.deepEqual(battleAftermath(at, 1900), { smoke: false, shield: false, remaining: 19800 });
  assert.equal(battleAftermath(at, 21700), null);
  delete at.latestBattleAt;
  assert.equal(battleAftermath(at, 101), null);
});
