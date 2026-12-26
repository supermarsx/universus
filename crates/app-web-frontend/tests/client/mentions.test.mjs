import test from 'node:test';
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';

const source = readFileSync(new URL('../../src/client/social/mentions.js', import.meta.url), 'utf8');
const escapeHtml = text => String(text).replaceAll('&', '&amp;').replaceAll('<', '&lt;').replaceAll('"', '&quot;');
const { chatText, mentionToken, chatAuthor } = new Function('escapeHtml', 'playerName', 't',
  source + '\nreturn { chatText, mentionToken, chatAuthor };')(escapeHtml, escapeHtml, String);

test('chat marks complete handles, preserves punctuation and escapes every other fragment', () => {
  const html = chatText('(@Alice-2), @bOb_2 <script> me@example.com @ab @@Bob @' + 'a'.repeat(33), 'Bob_2');
  assert.equal(html.match(/data-mention=/g).length, 2);
  assert.match(html, /data-mention="alice-2">@Alice-2<\/span>\),/);
  assert.match(html, /for-me" data-mention="bob_2">@bOb_2/);
  assert.doesNotMatch(html, /<script/);
  assert.match(html, /&lt;script> me@example.com/);
  assert.doesNotMatch(chatAuthor('"><img', '<img>'), /<img/);
  assert.equal(chatAuthor(null, null), 'social.deleted_player');
});

test('autocomplete works at a caret within a handle and ignores email addresses', () => {
  assert.deepEqual(mentionToken('ask @Alex now', 7), { start: 4, end: 9, prefix: 'al' });
  assert.deepEqual(mentionToken('@', 1), { start: 0, end: 1, prefix: '' });
  for (const value of ['me@example', 'abc@@a', 'text @ABC ', '@' + 'x'.repeat(33)]) {
    assert.equal(mentionToken(value, value.length), null);
  }
});
