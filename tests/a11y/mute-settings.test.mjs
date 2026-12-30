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

test('sent mail can be corrected or retracted only within the original time windows', async t => {
  const chrome = await browser();
  t.after(() => chrome.close());
  const page = await chrome.tab();
  await page.size(390, 844);
  await page.js(`(async () => {
    const $ = (s, r = document) => r.querySelector(s), $$ = (s, r = document) => Array.from(r.querySelectorAll(s));
    const query = () => new URLSearchParams('tab=outbox'), id = String, t = (key, args) => key === 'social.messages.re' ? 'Re: ' + args.subject : key === 'social.messages.fwd' ? 'Fwd: ' + args.subject : key, icon = () => '';
    const escapeHtml = x => String(x).replaceAll('&', '&amp;').replaceAll('<', '&lt;').replaceAll('"','&quot;');
    const playerName = escapeHtml, moment = String, shortMoment = String, numeric = Number, formatNumber = String, emptyState = String;
    const wireTabs = () => {}, finish = () => {}, loading = () => {}, failure = (_, e) => { throw e; };
    const openDialog = dialog => dialog.showModal(), withButtonLock = (_, task) => task(), validateForm = () => true;
    const notify = () => {}, feedback = () => {}, shell = { refresh() {}, messageCounts: async () => ({ok:false}) }, texts = {};
    const captureApi = async () => ({ ok:false }), confirmAction = async () => window.confirmed;
    const realtime = { on(cb) { window.live = (eventType) => cb({data:{eventType,payload:{messageId:17}}}); } };
    window.calls = [];
    const tipText = text => ' data-tip="' + escapeHtml(text) + '"';
    window.age = 0;
    const sentAt = '2026-01-01T10:00:00Z', serverNow = () => Date.parse(sentAt) + age;
    const item = {id:17,subject:'First',body:'Original',kind:'player',sentAt,toUserId:2,to:'Ada'};
    const api = async path => path.includes('?') ? [item] : item;
    const send = async (path, body) => {
      calls.push({path,body});
      if (path.endsWith('/edit')) Object.assign(item,body,{editedAt:sentAt});
    };
    ${shared}
    ${messages}
    window.rights = overrides => messageDeadlines({...item,...overrides});
    window.item = item;
    await loadMessages(document.body);
  })()`);
  await page.click('[data-message]');
  assert(await page.js("!document.querySelector('[data-answer]')"));
  await page.click('[data-forward]');
  const fields = "['to','subject','body'].map(name => document.querySelector('#compose-'+name).value)";
  assert.deepEqual(await page.js(fields), ['', 'Fwd: First', 'Original']);
  assert.equal(await page.js('document.activeElement.id'), 'compose-to');
  await page.click('[data-discard]');
  await page.click('[data-mail-edit]');
  assert.equal(await page.js("document.querySelector('#amend-body').value"), 'Original');
  await page.js("document.querySelector('#amend-body').value = '<img src=x>'");
  await page.click('dialog button[type=submit]');
  assert.deepEqual(await page.js('calls[0]'), { path:'/api/messages/17/edit', body:{ subject:'First', body:'<img src=x>' } });
  assert.equal(await page.js("document.querySelector('.mail-body').textContent"), '<img src=x>');
  assert(await page.js("!document.querySelector('.mail img') && document.querySelector('.mail-head').textContent.includes('social.messages.edited')"));
  await page.click('[data-mail-retract]');
  assert.equal(await page.js('calls.length'), 1);
  await page.js('window.confirmed = true');
  await page.click('[data-mail-retract]');
  assert.equal(await page.js('calls[1].path'), '/api/messages/17/delete');
  await page.js('window.age = 300000');
  await page.click('[data-message]');
  assert(await page.js("!document.querySelector('[data-mail-retract]') && !!document.querySelector('[data-mail-edit]')"));
  await page.js("window.age = 1800000, live('message.edited')");
  assert(await page.js("!document.querySelector('[data-mail-edit]') && !!document.querySelector('[data-delete]')"));
  await page.js('window.age = 0');
  assert.deepEqual(await page.js("rights({kind:'system'})"), {});
  assert.deepEqual(await page.js("rights({fromUserId:2})"), {});
  await page.js("Object.assign(item, {toUserId:null,to:null,fromUserId:2,from:'Ada',subject:'Re: Test'}), live('message.edited')");
  assert.ok(await page.js('document.querySelector("[data-report]").dataset.tip'));
  await page.click('[data-answer]');
  assert.deepEqual(await page.js(fields), ['Ada', 'Re: Test', '']);
  assert.equal(await page.js('document.activeElement.id'), 'compose-body');
  await page.click('[data-discard]');
  await page.click('[data-forward]');
  assert.deepEqual(await page.js(fields), ['', 'Fwd: Re: Test', '<img src=x>']);
  assert.equal(await page.js("document.querySelector('#compose-form img')"), null);
  await page.click('[data-discard]');
  assert.equal(await page.js('calls.length'), 2);
  await page.js("item.kind='system',live('message.edited')");
  assert(await page.js("!document.querySelector('[data-forward],[data-answer]')"));
  await page.js("live('message.retracted')");
  assert.equal(await page.js("document.querySelector('.mail')"), null);
});
