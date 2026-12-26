import test from 'node:test';
import assert from 'node:assert/strict';
import { returnWait } from './steps/operate.mjs';

const fleet = { returns_at: '2026-12-26T05:35:14Z' };
const journey = { returns_at: '2026-12-26T05:35:14+00:00', remaining: '349.125' };

test('long transport can still be in flight when the old four-minute timeout expires', () => {
  assert.equal(returnWait(fleet, journey), 349125);
  assert.equal(returnWait(fleet, { ...journey, remaining: '0.0009' }), 1);
  assert.equal(returnWait(fleet, { ...journey, remaining: '-5' }), 0);
});

test('missing or changed migration schedules fail before waiting', () => {
  for (const invalid of [undefined, {}, { ...journey, remaining: null },
    { ...journey, remaining: 'NaN' }, { ...journey, returns_at: '2026-12-26T05:35:15Z' }]) {
    assert.throws(() => returnWait(fleet, invalid), /schedule/);
  }
});
