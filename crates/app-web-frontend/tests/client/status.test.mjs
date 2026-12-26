// The status page and the notice on the pages of the game (ACT-026): what staff
// wrote is text, and an API that does not answer changes nothing on a page. Run
// by tests/client.rs, or with `node --test tests/client/`.

import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { test } from 'node:test';

const read = (name) => readFileSync(new URL(`../../src/client/${name}`, import.meta.url), 'utf8');
const escapeHtml = new Function(`${read('core.js').match(/const escapeHtml = [\s\S]*?\}\)\[character\]\);/)[0]}\nreturn escapeHtml;`)();

const HOSTILE = '<img src=x onerror="document.title=\'owned\'">';
const incident = (state, title = 'Fleets are late') => ({ title, text: HOSTILE, state, startedAtUnix: 1_700_000_000, endedAtUnix: state === 'resolved' ? 1_700_003_600 : null });

/** The script with an API that gives `answer`, or fails. */
function script(answer) {
  const failed = Object.assign(new Error('away'), { status: 503 });
  const seen = { failure: null, beat: null };
  const place = { dataset: {}, hidden: true, innerHTML: '' };
  const node = () => ({
    dataset: {}, isConnected: true, innerHTML: '', setAttribute() {}, removeAttribute() {},
    addEventListener(name, fn) { this[name] = fn; }
  });
  const signal = node(), record = node(), button = node();
  const root = { closest: () => null };
  const helpers = {
    escapeHtml,
    formatNumber: String, icon: name => `<i class="${name}"></i>`, serverNow: () => 1_700_004_000_000,
    t: (key, values) => `${key}${values ? ` ${values.count}` : ''}`,
    statusChip: (text) => `<span>${text}</span>`,
    formatDateTime: String,
    loading: () => {},
    finish: () => {},
    failure: (_, error) => { seen.failure = error; },
    registerView: () => {},
    api: async (path, options) => {
      seen.calls = (seen.calls || 0) + 1;
      assert.equal(path, '/api/status');
      assert.equal(options.cache, 'no-store');
      if (!answer.now) throw failed;
      return answer.now;
    },
    captureApi: async () => (answer.now ? { ok: true, value: answer.now } : { ok: false, error: 'away' }),
    $: selector => ({ '.status-signal': signal, '.status-record': record, '[data-refresh-status]': button }[selector] || place),
    signedOutHandlers: new Set(),
    document: { visibilityState: 'visible' },
    window: { setInterval: (task) => { seen.beat = task; return 1; }, clearInterval: () => {} }
  };
  const { loadStatus, incidentNotice } = new Function(...Object.keys(helpers), `${read('status.js')}\nreturn { loadStatus, incidentNotice };`)(...Object.values(helpers));
  return { loadStatus, incidentNotice, seen, place, root, record, button, signal };
}
const settled = () => new Promise((resolve) => { setTimeout(resolve, 0); });

test('what staff wrote is text, marked as their own words, open ones apart from those that are over', async () => {
  const { loadStatus, root: page, record: root, signal } = script({ now: { incidents: [incident('investigating', HOSTILE), incident('resolved', 'Shop was away')] } });
  await loadStatus(page);
  assert.equal(signal.dataset.state, 'degraded');
  assert.ok(!root.innerHTML.includes('<img'), root.innerHTML);
  assert.equal(root.innerHTML.split(escapeHtml(HOSTILE)).length - 1, 3);
  assert.equal(root.innerHTML.split('public.status.own_words').length - 1, 2);
  const [now, over] = root.innerHTML.split('public.status.over');
  assert.ok(now.includes('public.status.state.investigating') && !now.includes('Shop was away'));
  assert.ok(over.includes('Shop was away') && over.includes('public.status.ended'));
});

test('a status that cannot be read is a failure, not a list without incidents', async () => {
  const { loadStatus, signal, root, record } = script({ now: null });
  await loadStatus(root);
  assert.equal(signal.dataset.state, 'unavailable');
  assert.match(signal.innerHTML, /public.status.unknown/);
  assert.equal(record.innerHTML, '');
});

test('refresh retains dated results on failure, ignores repeated presses and recovers', async () => {
  const answer = { now: { incidents: [incident('monitoring')] } };
  const { loadStatus, root, button, signal, record, seen } = script(answer);
  await loadStatus(root);
  const prior = record.innerHTML;
  answer.now = null;
  await button.click();
  assert.equal(signal.dataset.state, 'unavailable');
  assert.match(signal.innerHTML, /public.status.stale.*1700004000000/);
  assert.equal(record.innerHTML, prior);
  const pending = Promise.withResolvers();
  answer.now = pending.promise;
  const first = button.click();
  await button.click();
  assert.equal(signal.dataset.state, 'checking');
  assert.equal(seen.calls, 3);
  pending.resolve({ incidents: [] });
  await first;
  assert.equal(signal.dataset.state, 'up');
  assert.match(record.innerHTML, /public.status.none_open/);
  assert.doesNotMatch(record.innerHTML, /Fleets are late/);
  answer.now = { incidents: [{ state: 'unknown' }] };
  await button.click();
  assert.equal(signal.dataset.state, 'unavailable');
});

test('the notice is there while an incident is open, and holds no text of staff', async () => {
  const answer = { now: { incidents: [incident('resolved')] } };
  const { incidentNotice, place, seen } = script(answer);
  incidentNotice.start();
  await settled();
  assert.equal(place.hidden, true);
  answer.now = { incidents: [incident('detected', HOSTILE)] };
  seen.beat();
  await settled();
  assert.equal(place.hidden, false);
  assert.ok(place.innerHTML.includes('href="/status"') && !place.innerHTML.includes('onerror'), place.innerHTML);
  // Without an answer it stays as it was.
  answer.now = null;
  seen.beat();
  await settled();
  assert.equal(place.hidden, false);
  answer.now = { incidents: [] };
  seen.beat();
  await settled();
  assert.equal(place.hidden, true);
});

test('without an answer a page of the game is as it always is', async () => {
  const { incidentNotice, place } = script({ now: null });
  incidentNotice.start();
  await settled();
  assert.equal(place.hidden, true);
  assert.equal(place.innerHTML, '');
});
