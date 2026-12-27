import test from 'node:test';
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';

const read = path => readFileSync(new URL('../../' + path, import.meta.url), 'utf8');
const chat = read('src/client/social/chat.js');
const { question, reply } = new Function('escapeHtml', 't',
  chat.slice(chat.indexOf('  function helpBotQuestion'), chat.indexOf('  function wireHelpBot')) +
  'return {question:helpBotQuestion, reply:helpBotReply};'
)(s => String(s).replaceAll('<', '&lt;'), key => key);

test('HelpBot invocations stay private even if empty or embedded in a draft', () => {
  assert.equal(question('  @helpBOT: How do mines work? '), 'How do mines work?');
  assert.equal(question('/HelpBot   How?'), 'How?');
  assert.equal(question('@helpbot'), '');
  assert.equal(question('draft @helpbot How?'), '');
  assert.equal(question('hello @someone'), null);
});

test('HelpBot replies escape AI text and link only to guide chapters', () => {
  const message = {answer:'<img> text', chapter:'fleet-speed', title:'<script>'};
  assert.match(reply(message), /href="\/help\/fleet-speed"/);
  assert.doesNotMatch(reply(message), /<img|<script/);
  for (const chapter of ['../settings','//other','a?b','a#b','x" onclick="']) {
    assert.doesNotMatch(reply({...message, chapter}), /href/);
  }
  assert.match(reply({...message,answer:null}), /bot_unknown/);
  assert.doesNotMatch(reply({...message,answer:null}), /href/);
});

test('HelpBot privacy and draft notices exist in each player locale', () => {
  for (const locale of ['de-DE','en-US','es-ES','fr-FR','it-IT','pt-PT']) {
    const texts = JSON.parse(read('locales/' + locale + '/social.json'));
    for (const key of ['privacy','ask','private','unknown','disabled','length']) {
      assert(texts['social.chat.bot_' + key]?.trim(), locale + ' ' + key);
    }
    assert(texts['social.chat.bot_length'].includes('{count}'));
  }
});
