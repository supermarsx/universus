import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { test } from 'node:test';

const source = readFileSync(new URL('../../src/client/gameplay/vacation.js', import.meta.url), 'utf8');
const now = Date.parse('2030-01-03T10:15:00Z') / 1000;
const minimum = 48 * 3600;
const field = () => ({ validity: {}, value: '', focus() { this.focused = true; }, dispatchEvent(event) { this.event = event.type; } });

async function open(state = {}, fleets = [], language = 'en-US') {
  const root = {};
  const calls = [];
  const elements = { startAt: field(), endAt: field() };
  const form = { elements, addEventListener(type, handler) { this[type] = handler; } };
  let pending;
  const scope = {
    language, meta: () => '', captureApi: async () => ({ ok: false }), $$: () => [], $: () => form, t: (key, values) => key + (values ? JSON.stringify(values) : ''), escapeHtml: String,
    loading() {}, finish() {}, failure: (_, error) => { throw error; },
    isFlying: () => true, numeric: Number, icon: String, moment: String, shortMoment: String,
    formatDateTime: String, formatDuration: String, refusal: () => ' aria-disabled="true"', serverNow: () => now * 1000,
    feedback: (_, text) => { root.error = text; }, notify(message) { root.notice = message; }, shell: { refresh() {} },
    confirmAction: async ({ text }) => { root.confirmation = text; return root.confirmed !== false; },
    submitForm: (_, progress, task) => { pending = task(); },
    api: async (path, options) => {
      if (options) { calls.push([path, options.method, options.body]); return root.response; }
      return path === '/api/fleet' ? fleets : state;
    },
    jsonBody: (body) => body, send: async (path, body) => { calls.push([path, 'POST', body]); return root.response; }
  };
  const { loadVacation, vacationLocal, vacationTime } = new Function(...Object.keys(scope),
    `${source}\nreturn { loadVacation, vacationLocal, vacationTime };`)(...Object.values(scope));
  await loadVacation(root);
  const submit = async (value) => {
    pending = null;
    form.submit({ submitter: { value }, preventDefault() {} });
    await pending;
  };
  const choose = index => form.click({ target: { closest: () => ({ dataset: { vacationLength: String(index) } }) } });
  const start = key => form.click({ target: { closest: () => ({ dataset: { vacationStart: key } }) } });
  const edit = field => form.input({ target: elements[field] });
  return { root, elements, calls, submit, choose, start, edit, local: vacationLocal, parse: vacationTime };
}

test('disabled vacation blocks new starts and preserves cancellation and return', async () => {
  const off = await open({ enabled: false });
  assert.match(off.root.innerHTML, /refusals.vacation_disabled/);
  assert.doesNotMatch(off.root.innerHTML, /vacation-switch|data-vacation-start|value="save"/);
  const planned = await open({ enabled: false, scheduledStartAt: now + 3600 });
  assert.match(planned.root.innerHTML, /value="clear"/);
  assert.doesNotMatch(planned.root.innerHTML, /vacation-switch|data-vacation-start|value="save"/);
  await planned.submit('manual');
  await planned.submit('save');
  await planned.submit('clear');
  assert.deepEqual(planned.calls, [['/api/account/vacation/schedule', 'PUT', { startAt: null, endAt: null }]]);
  const active = await open({ enabled: false, active: true, startedAt: now - minimum, earliestEndAt: now });
  assert.match(active.root.innerHTML, /gameplay.vacation.end_time/);
  await active.submit('manual');
  assert.deepEqual(active.calls, [['/api/account/vacation/end', 'POST', {}]]);
});

test('duration buttons fill only the local return field and wait for an explicit save', async () => {
  const { root, elements, calls, choose, submit, parse } = await open();
  for (const label of ['3 days', '1 week', '4 weeks', '2 months']) assert.ok(root.innerHTML.includes('>' + label + '</button>'));
  assert.equal((root.innerHTML.match(/type="button"[^>]+data-vacation-length/g) || []).length, 4);
  elements.startAt.value = '2031-12-31T17:21';
  for (const [index, end] of ['2032-01-03T17:21', '2032-01-07T17:21', '2032-01-28T17:21', '2032-02-29T17:21'].entries()) {
    choose(index);
    assert.equal(elements.startAt.value, '2031-12-31T17:21');
    assert.equal(elements.endAt.value, end);
    assert.equal(elements.endAt.event, 'input');
  }
  elements.startAt.value = '2030-12-31T09:10';
  choose(3);
  assert.equal(elements.endAt.value, '2031-02-28T09:10');
  assert.deepEqual(calls, []);
  elements.endAt.value = '2031-03-01T10:00';
  await submit('save');
  assert.deepEqual(calls, [['/api/account/vacation/schedule', 'PUT', { startAt: parse(elements.startAt), endAt: parse(elements.endAt) }]]);
});

test('shortcuts use now when active or blank and localize the durations', async () => {
  for (const active of [false, true]) {
    const { root, elements, calls, choose, local } = await open({ active, startedAt: now - minimum, earliestEndAt: now }, [], 'de-DE');
    assert.match(root.innerHTML, />3 Tage<\/button>/);
    assert.match(root.innerHTML, />2 Monate<\/button>/);
    choose(0);
    assert.equal(elements.startAt.value, '');
    assert.equal(elements.endAt.value, local(now + 3 * 86400));
    assert.deepEqual(calls, []);
  }
});

test('a future start is required, the return is optional and exactly 48 hours works', async () => {
  const { root, elements, calls, submit, local } = await open({}, [{}]);
  assert.match(root.innerHTML, /gameplay.vacation.fleets/);
  assert.match(root.innerHTML, /gameplay.vacation.plan_hint/);
  elements.startAt.value = local(now);
  await submit('save');
  assert(elements.startAt.focused);
  const startAt = now + 3600;
  elements.startAt.value = local(startAt);
  elements.endAt.value = local(startAt + minimum - 60);
  await submit('save');
  assert(elements.endAt.focused);
  assert.equal(root.error, 'refusals.invalid_vacation_schedule');
  assert.deepEqual(calls, []);
  elements.endAt.value = local(startAt + minimum);
  await submit('save');
  elements.endAt.value = '';
  await submit('save');
  assert.deepEqual(calls, [
    ['/api/account/vacation/schedule', 'PUT', { startAt, endAt: startAt + minimum }],
    ['/api/account/vacation/schedule', 'PUT', { startAt, endAt: null }]
  ]);
});

test('active vacation accepts only a return after the minimum, or an explicit clear', async () => {
  const earliest = now + 600;
  const { root, elements, calls, submit, local } = await open({ active: true, startedAt: now - minimum + 600, earliestEndAt: earliest, scheduledEndAt: earliest });
  assert.doesNotMatch(root.innerHTML, /name="startAt"/);
  await submit('manual');
  await submit('save');
  elements.endAt.value = local(earliest - 60);
  await submit('save');
  assert.deepEqual(calls, []);
  elements.endAt.value = local(earliest);
  await submit('save');
  await submit('clear');
  assert.deepEqual(calls, [
    ['/api/account/vacation/schedule', 'PUT', { startAt: null, endAt: earliest }],
    ['/api/account/vacation/schedule', 'PUT', { startAt: null, endAt: null }]
  ]);
});

test('manual start confirms, supports optional return and manual end still works', async () => {
  const { root, elements, calls, submit, local } = await open();
  root.confirmed = false;
  await submit('manual');
  assert.deepEqual(calls, []);
  root.confirmed = true;
  await submit('manual');
  elements.endAt.value = local(now + minimum);
  await submit('manual');
  assert.deepEqual(calls, [
    ['/api/account/vacation/start', 'POST', {}],
    ['/api/account/vacation/start', 'POST', { endAt: now + minimum }]
  ]);
  const active = await open({ active: true, earliestEndAt: now });
  await active.submit('manual');
  assert.deepEqual(active.calls, [['/api/account/vacation/end', 'POST', {}]]);
});

test('a blocked start is distinguished from a missed vacation', async () => {
  const waiting = await open({ scheduleBlocked: true, scheduledStartAt: now - 60 });
  const missed = await open({ scheduleBlocked: true });
  assert.match(waiting.root.innerHTML, /gameplay.vacation.waiting/);
  assert.match(missed.root.innerHTML, /gameplay.vacation.missed/);
  assert.match(missed.root.innerHTML, /value="clear"/);
});

test('configured attack warning appears before submission and deferral never announces protection', async () => {
  const rule = { incomingAttack: true, attackWindowMinutes: 45, maxPendingMinutes: 150 };
  const deadline = now + 150 * 60;
  for (const action of ['manual', 'save']) {
    const { root, elements, local, submit } = await open(rule);
    assert.match(root.innerHTML, /role="alert"/);
    assert.match(root.innerHTML, /attack_incoming.*attack_rule.*2700.*9000/);
    if (action === 'save') elements.startAt.value = local(now + 600);
    root.response = { pendingReason: 'incoming_attack', pendingUntil: deadline };
    await submit(action);
    if (action === 'manual') assert.match(root.confirmation, /attack_incoming.*attack_rule/);
    assert.equal(root.notice.tone, 'warn');
    assert.match(root.notice.text, /attack_pending/);
    assert.ok(root.notice.text.includes(String(deadline * 1000)));
  }
  const disabled = await open({ ...rule, attackWindowMinutes: 0 });
  assert.doesNotMatch(disabled.root.innerHTML, /vacation.attack_/);
});

test('a pending attack delay shows the deadline and can be cleared without restarting', async () => {
  const { root, calls, submit } = await open({
    scheduledStartAt: now - 60, scheduleBlocked: true, pendingReason: 'incoming_attack', pendingUntil: now + 600
  });
  assert.match(root.innerHTML, /vacation.attack_pending/);
  assert.ok(root.innerHTML.includes(String((now + 600) * 1000)));
  assert.doesNotMatch(root.innerHTML, /vacation.waiting|vacation.missed|value="manual"/);
  await submit('manual');
  await submit('clear');
  assert.deepEqual(calls, [['/api/account/vacation/schedule', 'PUT', { startAt: null, endAt: null }]]);
});

test('local dates use the offset at the event and reject missing hours', async () => {
  const previous = process.env.TZ;
  try {
    process.env.TZ = 'America/New_York';
    const { elements, local, parse, submit, calls, choose } = await open();
    const start = Date.parse('2030-03-09T12:00:00-05:00') / 1000;
    assert.equal(local(start), '2030-03-09T12:00');
    assert.equal(local(start + minimum), '2030-03-11T13:00');
    elements.startAt.value = '2030-03-10T02:30';
    assert(Number.isNaN(parse(elements.startAt)));
    choose(1);
    assert(elements.startAt.focused);
    assert.equal(elements.endAt.value, '');
    elements.startAt.value = local(start);
    choose(0);
    assert.equal(elements.endAt.value, '2030-03-12T12:00');
    elements.endAt.value = '2030-03-11T12:00';
    await submit('save');
    assert.deepEqual(calls, []);
    const repeated = Date.parse('2030-11-03T01:30:45-05:00') / 1000;
    elements.endAt.value = local(repeated);
    assert.equal(parse(elements.endAt, repeated), repeated);
  } finally {
    if (previous === undefined) delete process.env.TZ;
    else process.env.TZ = previous;
  }
});

test('start shortcuts use local days, move preset returns, and preserve hand-edited dates', async () => {
  const { root, elements, calls, start, choose, edit, submit, local } = await open();
  assert.equal((root.innerHTML.match(/data-vacation-start=/g) || []).length, 5);
  start('2');
  assert.equal(elements.startAt.value, local(now + 2 * 86400));
  choose(0);
  start('7');
  assert.equal(elements.endAt.value, local(now + 10 * 86400));
  elements.endAt.value = local(now + 16 * 86400);
  edit('endAt');
  start('random');
  assert.ok(Array.from({ length: 7 }, (_, i) => local(now + (i + 1) * 86400)).includes(elements.startAt.value));
  assert.equal(elements.endAt.value, local(now + 16 * 86400));
  assert.deepEqual(calls, []);
  start('1');
  await submit('save');
  assert.deepEqual(calls[0], ['/api/account/vacation/schedule', 'PUT', { startAt: now + 86400, endAt: now + 16 * 86400 }]);
});

test('Now waits for a confirmed start, editing the start restores ordinary scheduling', async () => {
  const { root, elements, calls, start, submit, edit, local } = await open();
  start('now');
  assert.deepEqual(calls, []);
  root.confirmed = false;
  await submit('save');
  assert.ok(root.confirmation);
  assert.deepEqual(calls, []);
  root.confirmed = true;
  elements.startAt.value = local(now + 3600);
  edit('startAt');
  await submit('save');
  assert.equal(calls[0][0], '/api/account/vacation/schedule');
  start('now');
  await submit('save');
  assert.deepEqual(calls[1], ['/api/account/vacation/start', 'POST', {}]);
  const active = await open({ active: true, earliestEndAt: now });
  assert.doesNotMatch(active.root.innerHTML, /data-vacation-start/);
  const pending = await open({ pendingReason: 'incoming_attack', pendingUntil: now + 600 });
  assert.doesNotMatch(pending.root.innerHTML, /data-vacation-start="now"/);
});
