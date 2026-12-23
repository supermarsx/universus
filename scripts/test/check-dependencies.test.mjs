// node --test scripts/test/check-dependencies.test.mjs
import assert from 'node:assert/strict';
import test from 'node:test';

import { judge, readExceptions, unpinned } from '../check-dependencies.mjs';

const text = `
    # old 1.0.0 | review 2027-01-31 | Only in the tests of one crate.
    "RUSTSEC-2026-0001",
    "RUSTSEC-2026-0002",
`;
const found = (id, version = '1.0.0') => ({ kind: 'unsound', id, name: 'old', version, title: 'T' });

test('an explained advisory passes until its date', () => {
  const [known] = readExceptions(text);
  assert.deepEqual(judge([found('RUSTSEC-2026-0001')], [known], '2027-01-31'), []);
  assert.match(judge([found('RUSTSEC-2026-0001')], [known], '2027-02-01')[0], /looked at again/);
});

test('new, moved and outdated entries fail', () => {
  const [known, bare] = readExceptions(text);
  assert.match(judge([found('RUSTSEC-2026-0009')], [], '2026-12-22')[0], /RUSTSEC-2026-0009/);
  // The same advisory in another version is not what was explained.
  assert.equal(judge([found('RUSTSEC-2026-0001', '2.0.0')], [known], '2026-12-22').length, 2);
  assert.match(judge([], [known], '2026-12-22')[0], /fits nothing/);
  assert.match(judge([found('RUSTSEC-2026-0002')], [bare], '2026-12-22').join(), /has no line/);
});

test('images and actions must be pinned', () => {
  const digest = `@sha256:${'a'.repeat(64)}`;
  const dockerfile = `FROM rust:1${digest} AS base\nFROM base AS builder\nFROM debian:12\n`;
  assert.deepEqual(unpinned('x/Dockerfile.y', dockerfile), ['x/Dockerfile.y:3: debian:12 has no digest']);
  const compose = `  image: redis:7\n  image: own:local\n  image: redis:7${digest}\n`;
  assert.deepEqual(unpinned('c.yml', compose), ['c.yml:1: redis:7 has no digest']);
  const workflow = `- uses: a/b@v1\n- uses: a/b@${'c'.repeat(40)} # v1\n- uses: ./own\n`;
  assert.deepEqual(unpinned('w.yml', workflow), ['w.yml:1: a/b@v1 is not pinned to a commit']);
});
