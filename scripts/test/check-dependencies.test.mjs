// node --test scripts/test/check-dependencies.test.mjs
import assert from 'node:assert/strict';
import test from 'node:test';

import { closedCrates, closedImages, imagesIn, isOpen, judge, readExceptions, unpinned } from '../check-dependencies.mjs';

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

test('a licence is open if every part of a choice is', () => {
  const approved = new Set(['MIT', 'Apache-2.0', 'ISC']);
  for (const good of ['MIT', 'MIT/Apache-2.0', 'SSPL-1.0 OR MIT', '(MIT OR X) AND ISC', 'Apache-2.0 WITH LLVM-exception OR X']) {
    assert.equal(isOpen(good, approved), true, good);
  }
  for (const bad of ['SSPL-1.0', 'MIT AND SSPL-1.0', '(X OR Y) AND MIT', 'MIT MIT', '', 'BUSL-1.1 OR (MIT AND X)']) {
    assert.equal(isOpen(bad, approved), false, bad);
  }
});

test('a crate or image that is not free fails, and so does an exception nobody needs', () => {
  const approved = ['MIT', 'BSD-3-Clause'];
  const reason = 'A reason of some length, so that it says something.';
  const crate = (name, license) => ({ name, version: '1.0.0', license });
  const list = { approved, crates: { data: { licence: 'CDLA-Permissive-2.0', reason } } };
  assert.deepEqual(closedCrates([crate('a', 'MIT'), crate('data', 'CDLA-Permissive-2.0')], list), []);
  assert.match(closedCrates([crate('b', 'SSPL-1.0'), crate('data', 'CDLA-Permissive-2.0')], list)[0], /crate b 1\.0\.0/);
  assert.match(closedCrates([crate('b', null), crate('data', 'CDLA-Permissive-2.0')], list)[0], /none given/);
  assert.match(closedCrates([crate('data', 'BUSL-1.1')], list)[0], /crate data/);
  assert.match(closedCrates([], list)[0], /needs no exception/);

  const digest = `@sha256:${'a'.repeat(64)}`;
  const text = `image: valkey/valkey:9${digest}\nFROM docker.io/library/redis:8-alpine${digest}\n  "redis:7-alpine"\nrun mongo:latest\n redis://redis:6379 ./redis:/data`;
  const found = imagesIn('x', text);
  assert.deepEqual(found.map((one) => [one.name, one.at]), [
    ['valkey/valkey', 'x:1'],
    ['redis', 'x:2'],
    ['redis', 'x:3'],
    ['mongo', 'x:4'],
  ]);
  const images = { 'valkey/valkey': { licence: 'BSD-3-Clause' } };
  assert.equal(closedImages(found, { approved, images }).length, 3);
  assert.deepEqual(closedImages(found.slice(0, 1), { approved, images }), []);
  const closed = { ...images, redis: { licence: 'SSPL-1.0' } };
  assert.match(closedImages(found.slice(0, 2), { approved, images: closed })[0], /not free software/);
  assert.match(closedImages(found.slice(0, 1), { approved, images: closed })[0], /nothing uses the image redis/);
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
