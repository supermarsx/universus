import { test } from 'node:test';
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';

const read = file => readFileSync(new URL('../../src/client/account/' + file + '.js', import.meta.url), 'utf8');
const source = read('device') + read('sign_in');

function tab(storage, { id = 4, mark = 'ab', staff = false } = {}) {
  const events = {};
  const time = { now: 10000, due: 0 };
  const handlers = new Set();
  const app = {
    hidden: false, body: {}, signouts: 0, warnings: 0, cookie: mark, events, time,
    addEventListener(name, fn) { events[name] = fn; },
    removeEventListener(name) { delete events[name]; },
    setTimeout(task, delay) { app.timer = task; time.due = time.now + delay; return 1; },
    clearTimeout() { app.timer = null; },
    localStorage: { getItem: key => storage.get(key), setItem: (key, value) => storage.set(key, value) }
  };
  const shared = {
    document: app, window: app, Date: { now: () => time.now },
    signedOutHandlers: handlers, signedOut: false, registerView() {}, meta: name => name === 'staff-view' && staff,
    pageMark: mark, cookieMark: () => app.cookie, logOut() { app.signouts++; },
    notify() { app.warnings++; return () => { app.warnings--; }; },
    serverNow: () => time.now, t: String, formatDateTime: String, escapeHtml: text => text.replaceAll('<', '&lt;'),
    dataTable: ({ columns, rows }) => columns[1].html(rows[0])
  };
  const { security, sessionsHtml } = new Function(...Object.keys(shared),
    source + '\nreturn {security:deviceSecurity,sessionsHtml}')(...Object.values(shared));
  security.start({ id, universeId: 1 });
  app.stop = () => handlers.forEach(handle => handle());
  app.save = (minutes, warn = true, mask = false) => security.save({ minutes, warn, mask });
  app.address = () => sessionsHtml([{ address: '<device>', expiresAtUnix: 500 }]);
  return app;
}

test('device controls are opt-in per account and cannot affect staff views or new sessions', () => {
  const storage = new Map();
  const player = tab(storage);
  assert.equal(player.timer, null);
  assert.equal(player.save(4), false);
  assert.equal(player.save(5, false, true), true);
  assert.match(player.address(), /<details>.*&lt;device>/);
  const viewer = tab(storage, { staff: true });
  assert.equal(viewer.save(15), false);
  assert.equal(viewer.timer, undefined);
  const other = tab(storage, { id: 8, mark: 'cd' });
  assert.equal(other.timer, null);
  assert.equal(other.address(), '&lt;device>');
  player.cookie = 'cd';
  player.time.now += 400000;
  player.timer();
  assert.equal(player.signouts, 0);
  player.stop();
  assert.equal(player.timer, null);
  assert.deepEqual(player.events, {});
});

test('one-minute notice, cross-tab activity and expiry after suspension', () => {
  const storage = new Map();
  const first = tab(storage);
  const second = tab(storage);
  first.save(5);
  second.events.storage({ key: 'universus.device-security' });
  assert.equal(second.time.due, 250000);
  second.time.now = second.time.due;
  second.timer();
  assert.equal(second.warnings, 1);
  first.time.now = second.time.now = 251000;
  first.events.keydown({ isTrusted: true });
  second.events.storage({ key: 'universus.last-input' });
  assert.equal(second.warnings, 0);
  assert.equal(second.time.due, 491000);
  second.time.now = 320000;
  second.events.click({ isTrusted: false });
  second.events.keydown({ isTrusted: true, repeat: true });
  second.hidden = true;
  second.events.pointerdown({ isTrusted: true });
  second.time.now = 551001;
  second.hidden = false;
  second.events.pageshow();
  assert.equal(second.signouts, 1);
  assert.equal(second.body.hidden, true);
  second.events.visibilitychange();
  assert.equal(second.signouts, 1);
});

test('deadline is checked before late input and a disabled timer cannot fire', () => {
  const player = tab(new Map());
  player.save(5, false);
  assert.equal(player.time.due, 310000);
  player.save(0);
  assert.equal(player.timer, null);
  player.save(5, false);
  player.time.now = 330000;
  let blocked = false;
  player.events.click({ isTrusted: true, preventDefault() { blocked = true; }, stopImmediatePropagation() {} });
  assert.equal(blocked, true);
  assert.equal(player.signouts, 1);
  const unavailable = tab(new Map());
  unavailable.localStorage.setItem = () => { throw Error('blocked'); };
  assert.equal(unavailable.save(30), false);
});
