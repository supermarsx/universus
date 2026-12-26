import { test } from 'node:test';
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';

const read = file => readFileSync(new URL('../../src/client/' + file + '.js', import.meta.url), 'utf8');
const planet = offsetSeconds => ({ day: { lengthSeconds: 86400, offsetSeconds } });
function page(mode, start = null) {
  const timers = new Map();
  const document = Object.assign(new EventTarget(), { documentElement: { dataset: {} }, visibilityState: 'visible', cookie: '' });
  const window = Object.assign(new EventTarget(), {
    setTimeout(run, wait) { timers.set(run, wait); return run; },
    clearTimeout(id) { timers.delete(id); }
  });
  const state = { hour: 7, server: 21600000, mode };
  class LocalTime extends Date { constructor() { super(2026, 5, 1, state.hour, 0, 24, 321); } }
  const colony = { current: start };
  const globals = { document, window, Date: LocalTime, colony, serverNow: () => state.server, numeric: Number,
    ofLook: key => { assert.equal(key, '--theme-mode'); return state.mode; } };
  const daytime = new Function(...Object.keys(globals), read('daytime') + '\n' + read('theme_clock') + '\nreturn daytime;')(...Object.values(globals));
  const emit = name => document.dispatchEvent(new Event(name));
  return { state, daytime, colony, timers, emit, light: () => document.documentElement.dataset.themeClock };
}

test('device mode follows local time at 07 and 19 and resumes correctly after sleep', () => {
  const { state, timers, emit, light } = page('local');
  assert.equal(light(), 'light');
  assert.deepEqual([...timers.values()], [35679]);
  state.hour = 19;
  [...timers.keys()][0]();
  assert.equal(light(), 'dark');
  state.hour = 18;
  emit('visibilitychange');
  assert.equal(light(), 'light');
  state.hour = 6;
  emit('visibilitychange');
  assert.equal(light(), 'dark');
  state.mode = 'auto';
  emit('lookchange');
  assert.equal(light(), undefined, 'OS media query owns the palette');
  assert.equal(timers.size, 0);
});

test('planet mode binds to the current world and actual sunrise independently of image preferences', () => {
  const { state, daytime, emit, colony, timers, light } = page('planet', planet(0));
  assert.equal(light(), 'light');
  daytime.choose('night');
  assert.equal(light(), 'light');
  colony.current = planet(43200);
  emit('universus:colony');
  assert.equal(light(), 'dark');
  state.server += 43200000;
  emit('universus:clock');
  assert.equal(light(), 'light');
  state.mode = 'dark';
  emit('lookchange');
  assert.equal(timers.size, 0);
  assert.equal(light(), undefined);
  state.mode = 'planet';
  colony.current = null;
  emit('lookchange');
  assert.equal(light(), undefined);
  colony.current = planet(0);
  emit('universus:colony');
  assert.equal(light(), 'dark');
});
