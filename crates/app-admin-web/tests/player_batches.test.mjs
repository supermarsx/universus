import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { test } from 'node:test';

const source = readFileSync(new URL('../src/client/people/players.js', import.meta.url), 'utf8');
const batches = new Function(source.slice(source.indexOf('const PLAYER_BATCH'), source.indexOf('function playerColumns')) + 'return playerBatches;')();

test('100,000 rows on two shards, repeated IDs and scores, forward and backward', async () => {
  const shards = ['alpha', 'beta'];
  function chunk(name, from = 50001) {
    return Array.from({ length: Math.min(51, from - 1) }, (_, index) => {
      const id = from - index - 1;
      return { id, shardId: name, sortKey: String(9007199254740993n + BigInt(Math.floor(id / 3))) };
    });
  }
  const read = batches({ sort: 'score', direction: 'desc' }, async (name, from) => ({
    rows: name ? chunk(name, from) : shards.flatMap(shard => chunk(shard))
  }));
  for (let i = 0; i < 2000; i++) {
    const { rows, more } = await read(i);
    assert.equal(rows.length, 50);
    assert.equal(more, i !== 1999);
    rows.forEach(({ id, shardId }, j) => {
      assert.equal(id, 50000 - i * 25 - Math.floor(j / 2));
      assert.equal(shardId, shards[j % 2]);
    });
  }
  assert.equal((await read(1)).rows[0].id, 49975);
});

test('a shard with no rows consumed retains its starting cursor', async () => {
  const read = batches({ sort: 'username', direction: 'asc' }, async (name, from) => {
    const first = Array.from({ length: 51 }, (_, i) => ({ shardId: 'west', id: i+1, sortKey: '61' }));
    const last = [{ shardId: 'east', id: 1, sortKey: '62' }];
    return { rows: !name ? [...last,...first] : name === 'east' ? last : first.slice(from) };
  });
  assert.equal((await read(0)).rows.at(-1).id, 50);
  assert.deepEqual((await read(1)).rows.map(row => row.shardId), ['west','east']);
});
