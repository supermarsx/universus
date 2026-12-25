import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { test } from 'node:test';

const source = readFileSync(new URL('../../src/client/gameplay/vacation.js', import.meta.url), 'utf8');
const now = Date.parse('2030-01-03T10:15:00Z') / 1000;
const minimum = 48 * 3600;
const field = () => ({ validity: {}, value: '', focus() { this.focused = true; } });

async function open(state = {}, fleets = []) {
  const root = {};
  const calls = [];
  const elements = { startAt: field(), endAt: field() };
  const form = { elements, addEventListener(type, handler) { this[type] = handler; } };
  let pending;
  const scope = {
    $: () => form, t: (key, values) => key + (values?.zone ?? ''), escapeHtml: String,
    loading() {}, finish() {}, failure: (_, error) => { throw error; },
    isFlying: () => true, numeric: Number, icon: String, moment: String, shortMoment: String,
    formatDateTime: String, refusal: () => ' aria-disabled="true"', serverNow: () => now * 1000,
    feedback: (_, text) => { root.error = text; }, notify() {}, shell: { refresh() {} },
    confirmAction: async () => root.confirmed !== false,
    submitForm: (_, progress, task) => { pending = task(); },
    api: async (path, options) => {
      if (options) return calls.push([path, options.method, options.body]);
      return path === '/api/fleet' ? fleets : state;
    },
    jsonBody: (body) => body, send: async (path, body) => calls.push([path, 'POST', body])
  };
  const { loadVacation, vacationLocal, vacationTime } = new Function(...Object.keys(scope),
    `${source}\nreturn { loadVacation, vacationLocal, vacationTime };`)(...Object.values(scope));
  await loadVacation(root);
  const submit = async (value) => {
    pending = null;
    form.submit({ submitter: { value }, preventDefault() {} });
    await pending;
  };
  return { root, elements, calls, submit, local: vacationLocal, parse: vacationTime };
}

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

test('local dates use the offset at the event and reject missing hours', async () => {
  const previous = process.env.TZ;
  try {
    process.env.TZ = 'America/New_York';
    const { elements, local, parse, submit, calls } = await open();
    const start = Date.parse('2030-03-09T12:00:00-05:00') / 1000;
    assert.equal(local(start), '2030-03-09T12:00');
    assert.equal(local(start + minimum), '2030-03-11T13:00');
    elements.startAt.value = '2030-03-10T02:30';
    assert(Number.isNaN(parse(elements.startAt)));
    elements.startAt.value = local(start);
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
