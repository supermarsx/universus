import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { test } from 'node:test';

const code = readFileSync(new URL('../../../app-admin-web/src/client/configuration/game.js', import.meta.url), 'utf8');
const suggestions = JSON.parse(readFileSync(new URL('../../../platform-db/src/admin/bot_handles.json', import.meta.url), 'utf8'));
const helpers = code.slice(code.indexOf('const botNames ='), code.indexOf('function planBots('));
const make = new Function('botHandles', 'Math', helpers + 'return { botNames, botNamesValid, completeBotNames, generateBotNames };').bind(null, suggestions);
const { botNames, botNamesValid, completeBotNames } = make(Math);

test('bot list keeps the order and rejects collisions, unsafe names and excess entries', () => {
  const handles = botNames('  NightFox,\n Sora_2 \n');
  assert.deepEqual(handles, ['NightFox', 'Sora_2']);
  assert.ok(botNamesValid(handles, 2));
  assert.ok(!botNamesValid(handles, 1));
  assert.ok(!botNamesValid(botNames('Kira, Kira'), 2));
  assert.ok(!botNamesValid(botNames('Kira, kIRA'), 2));
  for (const invalid of ['Admin', 'superAdmln', 'R00t', 'S_t_a_f_f', '5upp0rt', 'gm_Pilot', 'M0d', 'aDm1N89', 'X [BOT]', '9fox', 'X', '<svg>', 'X'.repeat(17)]) {
    assert.ok(!botNamesValid([invalid], 1));
  }
});

test('autofill preserves user names and completes a full unique batch', () => {
  const names = completeBotNames(['rinfox', 'NightFox'], 50);
  assert.deepEqual(names.slice(0, 2), ['rinfox', 'NightFox']);
  assert.equal(names.length, 50);
  assert.ok(names.slice(2).every(name => !/\d/.test(name)), "the server appends the number");
  assert.ok(botNamesValid(names, 50));
  assert.deepEqual(completeBotNames(names, 50), names);
});

test('admin autofill and automatic registration draw from the same varied handles', () => {
  const backend = readFileSync(new URL('../../../platform-db/src/admin/bots.rs', import.meta.url), 'utf8');
  const admin = readFileSync(new URL('../../../app-admin-web/src/client/configuration/mod.rs', import.meta.url), 'utf8');
  assert.ok(backend.includes('include_str!("bot_handles.json")'));
  assert.ok(admin.includes('platform-db/src/admin/bot_handles.json'));
  const handles = [...suggestions.handles, ...suggestions.nicknames, ...suggestions.jokes];
  assert.ok(handles.length > 700 && botNamesValid(handles, handles.length));
  assert.ok(suggestions.handles.includes('wormhole') && suggestions.handles.includes('injector'));
  assert.ok(handles.some(name => name.includes('_')) && handles.some(name => name === name.toLowerCase()));
  assert.ok(suggestions.prefixes.length * suggestions.tails.length > 30000);
});

test('default suggestions favor lowercase handles and only occasionally use jokes', () => {
  let seed = 918;
  const { completeBotNames } = make({ floor: Math.floor, min: Math.min,
    random: () => (seed = seed * 16807 % 2147483647) / 2147483647 });
  const result = Array.from({length: 100}, () => completeBotNames([], 50)).flat();
  const jokes = result.filter(name => suggestions.jokes.includes(name));
  assert.ok(jokes.length > 300 && jokes.length < 700);
  assert.ok(result.filter(name => /^[a-z]+$/.test(name)).length > 3200);
  assert.ok(new Set(result.map(name => name.toLowerCase())).size > 2500);
});

test('reroll keeps typed and edited names and offers fresh, distinct suggestions', () => {
  let seed = 71;
  const { generateBotNames } = make({ ...Math, floor: Math.floor, min: Math.min,
    random: () => (seed = seed * 16807 % 2147483647) / 2147483647 });
  let batch = generateBotNames(['Kira'], 50, new Set());
  batch.result[4] = 'PilotOfMars';
  const unique = new Set();
  for (let i = 0; i < 100; ++i) {
    const previous = batch;
    batch = generateBotNames(previous.result, 50, previous.suggested);
    assert.equal(batch.result[0], 'Kira');
    assert.equal(batch.result[4], 'PilotOfMars');
    assert.equal(batch.suggested.size, 48);
    assert.ok(botNamesValid(batch.result, 50));
    for (const name of batch.suggested) {
      assert.ok(!previous.suggested.has(name));
      unique.add(name.toLowerCase());
    }
  }
  assert.ok(unique.size > 2000);
});

test('a repeated random draw cannot hang the generator or duplicate a handle', () => {
  const { generateBotNames } = make({ floor: Math.floor, min: Math.min, random: () => 0 });
  const { result } = generateBotNames([suggestions.handles[0]], 50, new Set());
  assert.equal(result.length, 50);
  assert.ok(botNamesValid(result, 50));
});
