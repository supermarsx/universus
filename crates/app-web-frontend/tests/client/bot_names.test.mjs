import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { test } from 'node:test';

const code = readFileSync(new URL('../../../app-admin-web/src/client/configuration/game.js', import.meta.url), 'utf8');
const suggestions = JSON.parse(readFileSync(new URL('../../../app-admin-web/src/client/configuration/bot_handles.json', import.meta.url), 'utf8'));
const helpers = code.slice(code.indexOf('const botNames ='), code.indexOf('function planBots('));
const { botNames, botNamesValid, completeBotNames } = new Function('botHandles', helpers + 'return { botNames, botNamesValid, completeBotNames };')(suggestions);

test('bot list keeps the order and rejects collisions, unsafe names and excess entries', () => {
  const handles = botNames('  NightFox,\n Sora_2 \n');
  assert.deepEqual(handles, ['NightFox', 'Sora_2']);
  assert.ok(botNamesValid(handles, 2));
  assert.ok(!botNamesValid(handles, 1));
  assert.ok(!botNamesValid(botNames('Kira, Kira'), 2));
  assert.ok(!botNamesValid(botNames('Kira, kIRA'), 2));
  for (const invalid of ['Admin', 'X [BOT]', '9fox', 'X', '<svg>', 'X'.repeat(17)]) {
    assert.ok(!botNamesValid([invalid], 1));
  }
});

test('autofill preserves user names and completes a full unique batch', () => {
  const names = completeBotNames(['rinfox', 'NightFox'], 50);
  assert.deepEqual(names.slice(0, 2), ['rinfox', 'NightFox']);
  assert.equal(names.length, 50);
  assert.ok(names.slice(2).every(name => suggestions.includes(name)));
  assert.ok(botNamesValid(names, 50));
  assert.deepEqual(completeBotNames(names, 50), names);
});

test('admin autofill and automatic registration draw from the same varied handles', () => {
  const backend = readFileSync(new URL('../../../platform-db/src/admin/bots.rs', import.meta.url), 'utf8');
  const handles = [...backend.match(/const NAMES:[\s\S]*?\];/)[0].matchAll(/"([^"]+)"/g)].map(hit => hit[1]);
  assert.deepEqual(suggestions, handles);
  assert.ok(handles.length > 100 && botNamesValid(handles, handles.length));
  assert.ok(handles.some(name => name.includes('_')) && handles.some(name => name === name.toLowerCase()));
});
