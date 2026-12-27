import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { test } from 'node:test';
import { browser } from '../admin-configuration/driver.mjs';

const read = file => readFileSync(new URL('../../crates/app-web-frontend/src/client/social/' + file + '.js', import.meta.url), 'utf8');
const shared = read('shared');
const messages = read('messages');
const between = (text, start, end) => text.slice(text.indexOf(start), text.indexOf(end, text.indexOf(start)));

test('private messages and per-player mutes can be changed independently', async t => {
  const chrome = await browser();
  t.after(() => chrome.close());
  const page = await chrome.tab();
  await page.size(375, 700);
  await page.js(`(async () => {
    const $ = (s, r = document) => r.querySelector(s), id = String, t = String, escapeHtml = String;
    const jsonBody = JSON.stringify, notify = () => {}, finish = () => {}, failure = (_, e) => { throw e; };
    const tellRefusal = () => { window.refused = true; };
    window.calls = [];
    const api = async (path, req) => {
      if (!req) return {dmPrivacy:'everyone'};
      calls.push([path, req.method, req.body && JSON.parse(req.body)]);
      if (window.reject) throw Error('offline');
      return req.body ? JSON.parse(req.body) : {};
    };
    const send = async (path, body) => { calls.push([path, 'POST', body]); return body; };
    const openDialog = dialog => dialog.showModal();
    const whenSent = (form, task) => form.onsubmit = e => { e.preventDefault(); task(form.elements); };
    ${between(shared, '  function choiceHtml', '  /** Hears of live')}
    ${between(shared, '  const BLOCK_SCOPES', '  /** Seconds since')}
    ${between(messages, '  async function messagePrivacy', '  async function loadMessages')}
    const panel = document.createElement('section');
    document.body.append(panel);
    await messagePrivacy(panel);
    window.edit = scope => openBlock('Ada', () => {}, { username:'Ada', blockedUserId:42, reason:'note', scope });
    window.choose = value => {
      const picker = $('#message-privacy');
      picker.value = value;
      picker.dispatchEvent(new Event('change'));
    };
  })()`);
  await page.js("choose('nobody')");
  assert.deepEqual(await page.js('calls[0]'), ['/api/themes/user/preferences', 'PUT', {dmPrivacy:'nobody'}]);
  await page.js("window.reject = true, choose('everyone')");
  assert.deepEqual(await page.js("[refused, document.querySelector('select').value]"), [true, 'nobody']);
  await page.js("window.reject = false, edit('chat')");
  assert.equal(await page.js("document.querySelector(':checked[type=radio]').value"), 'chat');
  await page.click('input[value=messages]');
  await page.click('button[type=submit]');
  assert.deepEqual(await page.js('calls.at(-1)'), ['/api/player-blocks', 'POST', {blockedUserId:42, scope:'messages', reason:'note'}]);
  await page.js("edit('messages')");
  await page.click('input[value=none]');
  await page.click('button[type=submit]');
  assert.equal(await page.js('calls.at(-1)[1]'), 'DELETE');
  assert.equal(await page.js("document.querySelector('select').value"), 'nobody');
});
