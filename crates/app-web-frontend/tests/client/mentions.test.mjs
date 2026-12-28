import test from 'node:test';
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';

const source = readFileSync(new URL('../../src/client/social/mentions.js', import.meta.url), 'utf8');
const escapeHtml = text => String(text).replaceAll('&', '&amp;').replaceAll('<', '&lt;').replaceAll('"', '&quot;');
const { chatText, mentionToken, chatAuthor } = new Function('escapeHtml', 'playerName', 't',
  source + '\nreturn { chatText, mentionToken, chatAuthor };')(escapeHtml, escapeHtml, String);

test('global mention notices are localized and link to chat without revealing the sender', () => {
  const script = readFileSync(new URL('../../src/client/social/notifications.js', import.meta.url), 'utf8');
  for (const locale of ['en-US','de-DE','es-ES','pt-PT','it-IT','fr-FR']) {
    const texts = JSON.parse(readFileSync(new URL('../../locales/' + locale + '/social.json', import.meta.url)));
    const notice = { type: 'chat_mention', metadata: { event: 'chat_mention', fromUserId: 31, channelId: 3, lineId: 41 } };
    const fns = new Function('texts', 't', 'TRADE_GOODS', 'listFormat', script + '\nreturn { noticeText, noticeTitle, noticeAddress, noticeSymbol };')(texts, key => texts[key], [], { format: String });
    assert.equal(fns.noticeAddress(notice), '/chat');
    assert.equal(fns.noticeSymbol(notice.type), 'chat');
    assert.ok(fns.noticeTitle(notice));
    assert.ok(fns.noticeText(notice));
    assert.doesNotMatch(fns.noticeText(notice), /31|41|undefined/);
  }
});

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

test('mention cards and player boards show only server-approved localized roles', () => {
  const script = file => readFileSync(new URL('../../src/client/social/' + file + '.js', import.meta.url), 'utf8');
  const { mentionIdentity, rankColumns } = new Function('language', 'document', 'escapeHtml', 'playerName', 'playerLink', 't', 'formatNumber',
    source + '\n' + script('chat_actions') + '\n' + script('leaderboard') + '\nreturn { mentionIdentity, rankColumns };')(
    'en-US', { documentElement: { lang: 'en-US' } }, escapeHtml, escapeHtml, (_, text) => escapeHtml(text), String, String);
  for (const render of [player => mentionIdentity(player, true), rankColumns('players')[0].html, rankColumns('global')[1].html]) {
    const player = {name: 'Raven', id: 2, rank: 1};
    assert.doesNotMatch(render(player), /chat-role/);
    assert.doesNotMatch(render({...player, staffBadge:'<img>'}), /chat-role|<img>/);
    for (const role of ['superadmin', 'super_game_master', 'game_master', 'super_mod', 'mod', 'community_mod', 'support', 'admin', 'moderator', 'staff']) {
      const result = render({...player, staffBadge:role});
      assert.ok(result.includes('role-' + role));
      assert.ok(result.includes('social.chat.' + (role === 'support' ? 'role_support' : role)));
    }
  }
});

test('chat role codes have localized text in visible and continued messages, never arbitrary class names', () => {
  const script = readFileSync(new URL('../../src/client/social/chat_actions.js', import.meta.url), 'utf8');
  for (const locale of ['en-US','de-DE','es-ES','pt-PT','it-IT','fr-FR']) {
    const labels = JSON.parse(readFileSync(new URL('../../locales/' + locale + '/social.json', import.meta.url)));
    const args = {
      document: { documentElement: { lang: locale } }, t: key => labels[key], escapeHtml, tipText: () => '',
      serverNow: () => 1000000, unixOf: Number, icon: String, shortOf: String, chatAuthor: () => 'Raven', chatText: String
    };
    const { chatBadge, chatLine } = new Function(...Object.keys(args), script + '\nreturn { chatBadge, chatLine };')(...Object.values(args));
    const line = staffBadge => chatLine({ id: 2, author: 'Raven', authorId: 7, sentAt: 990, text: 'Ready', staffBadge }, {id: 4}, {kind: 'help'});
    assert.match(line(null), /<button [^>]*class="chat-initial"[^>]*data-chat-player="7"[^>]*>R<\/button>/);
    const deleted = chatLine({ id: 3, author: null, authorId: null, sentAt: 990, text: 'Ready' }, {id: 4}, {kind: 'help'});
    assert.match(deleted, /<span class="chat-initial" aria-hidden="true">/);
    assert.doesNotMatch(deleted, /data-chat-player/);
    for (const role of ['superadmin','super_game_master','game_master','super_mod','mod','community_mod','support','admin','moderator','staff']) {
      const expected = labels['social.chat.' + (role === 'support' ? 'role_support' : role)];
      assert.ok(expected, locale + ' ' + role);
      const html = line(role);
      assert.ok(html.includes(`data-role="${role}"`));
      assert.ok(html.includes(`class="chat-role role-${role}">${escapeHtml(expected)}</span>`));
      assert.ok(html.includes(`continued-author">Raven ${escapeHtml(expected)}</span>`));
    }
    for (const bogus of ['constructor','__proto__',['admin'],null,42,'unknown','mod" onclick="bad']) {
      assert.equal(chatBadge(bogus), '');
      assert.doesNotMatch(line(bogus), /chat-role|onclick=/);
    }
  }
});
