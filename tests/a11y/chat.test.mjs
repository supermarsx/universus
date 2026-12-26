import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { test } from 'node:test';
import { browser } from '../admin-configuration/driver.mjs';

const read = file => readFileSync(new URL('../../crates/app-web-frontend/' + file, import.meta.url), 'utf8');
const css = ['tokens', 'base', 'components', 'shell', 'social'].map(name => read('src/styles/' + name + '.css')).join('\n');
const scripts = ['mentions', 'chat_actions', 'chat_history', 'chat_trade', 'chat']
  .map(name => read('src/client/social/' + name + '.js').split('  // One shell per document.')[0]).join('\n');
const words = Object.assign({}, ...['social', 'gameplay', 'shell', 'commerce'].map(area => JSON.parse(read('locales/en-US/' + area + '.json'))));

test('public replies, private replies, reports, staff labels, trade shortcuts and global reactions', async t => {
  const b = await browser();
  t.after(() => b.close());
  const page = await b.tab();
  await page.size(320, 720);
  await page.js(`(async () => {
    document.head.appendChild(document.createElement('style')).textContent = ${JSON.stringify(css)};
    document.body.innerHTML = '<div id="root"></div>';
    const texts = ${JSON.stringify(words)}, t = (k, v = {}) => (texts[k] || k).replace(/\\{(\\w+)\\}/g, (_, key) => v[key]);
    const $ = (s, r = document) => r.querySelector(s), $$ = (s, r = document) => Array.from(r.querySelectorAll(s));
    const escapeHtml = s => String(s).replaceAll('<', '&lt;'), icon = n => '<i></i>', tipText = () => '';
    const playerName = n => '<bdi>' + escapeHtml(n) + '</bdi>', named = t, id = String, shortOf = () => '12:00', numeric = Number;
    const formatNumber = String, query = () => new URLSearchParams(), serverNow = Date.now, unixOf = Number;
    const loading = () => {}, finish = () => {}, failure = (_, e) => { throw e; }, refuse = () => {}, feedback = () => {};
    const floatingChat = { ready() {}, follows: () => true }, wireTabs = (tabs, fn) => tabs.onclick = e => fn(e.target);
    const orderKeys = () => ({sign: a => a, done() {}}), realtime = { on: f => { window.pushLine = f; return () => {}; } };
    const TRADE_GOODS = ['metal','crystal','deuterium'], RESOURCE_LABELS = Object.fromEntries(TRADE_GOODS.map(k => [k, () => k]));
    const one = { id: 8, author: 'Mira', authorId: 7, text: '<img> Scout', staffBadge: 'moderator', sentAt: Date.now()/1000 };
    const channels = [{id:1,kind:'global'}, {id:2,kind:'trade'}];
    const api = async path => path.endsWith('channels') ? channels : path.endsWith('/me') ? {id: 42, username:'Joe'} : { lines:path.includes('/channels/2/') ? [one, {...one,id:11,text:'A'.repeat(650)}, {...one,id:12,replyToId:8,text:'test'}, {...one,id:13,staffBadge:'admin',author:'A'.repeat(32), text:'test'}] : [one], hasMore:false };
    const captureApi = async () => ({ok:false}), withButtonLock = (_, f) => f(), openReport = data => window.report = data.address;
    window.sent = [];
    const send = async (path, body) => {
      sent.push({path,body});
      if (path.endsWith('reactions')) return {lineId:8,reactions:{clap:1},myReactions:['clap']};
      return {line:{...one, id:9, author:'Joe', authorId:42, staffBadge:null, ...body}};
    };
    const fieldHtml = () => '', formDialog = ({task}) => task({subject:{value:'About chat'},body:{value:'Private answer'}});
    ${scripts}
    await loadChat($('#root'));
    window.hit = selector => $(selector).click();
  })()`);
  const hit = selector => page.js('hit(' + JSON.stringify(selector) + ')');
  assert.equal(await page.js('document.documentElement.scrollWidth'), 320);
  assert.equal(await page.js('document.querySelector(".chat-role").textContent'), 'Moderator');
  assert.equal(await page.js('document.querySelectorAll(".chat-log img").length'), 0);
  await hit('[data-reaction-picker]');
  await hit('[data-react="clap"]');
  assert.equal(await page.js(`document.querySelector('[data-react="clap"]').getAttribute('aria-pressed')`), 'true');
  await page.click('[data-chat-more]');
  assert.equal(await page.js('document.activeElement.hasAttribute("data-chat-private")'), true);
  await page.key('Escape');
  assert.equal(await page.js('document.activeElement.hasAttribute("data-chat-more") && document.querySelector(".chat-extra").hidden'), true);
  await page.click('[data-chat-more]');
  await page.click('[data-report-line]');
  assert.equal(await page.js('window.report'), '/api/chat/lines/8/report');
  await page.click('[data-chat-more]');
  await page.click('[data-chat-private]');
  await hit('[data-chat-reply]');
  await page.js('document.querySelector("#chat-text").value = "Public answer"');
  await hit('#chat-form [type="submit"]');
  assert.deepEqual(await page.js('window.sent'), [
    {path:'/api/chat/lines/8/reactions',body:{reaction:'clap',active:true}},
    {path:'/api/messages/send',body:{to:'Mira',toUserId:7,subject:'About chat',body:'Private answer'}},
    {path:'/api/chat/channels/1/lines',body:{text:'Public answer',replyToId:8}}
  ]);
  assert.match(await page.js('document.querySelector("[data-quote]").textContent'), /Mira/);
  await page.js('pushLine({data:{eventType:"chat.deleted",payload:{channelId:1,lineId:8}}})');
  assert.doesNotMatch(await page.js('document.querySelector(".chat-log").textContent'), /Scout/);
  await hit('[data-channel="2"]');
  await hit('[data-trade="crystal"]');
  assert.equal(await page.js('document.querySelector("#chat-text").value.trim()'), '[crystal]');
  assert.equal(await page.js('document.querySelectorAll("[data-reaction-picker]").length'), 0);
  assert.equal(await page.js('document.documentElement.scrollWidth'), 320);
  assert.equal(await page.js('document.querySelectorAll("[data-continued]").length'), 1);
  assert.equal(await page.js('document.querySelector("[data-continued]").dataset.line'), '11');
  const fits = () => page.js('Array.from(document.querySelectorAll(".chat-scroll, .chat-line")).every(n => n.scrollWidth <= n.clientWidth + 1)');
  assert.equal(await fits(), true);
  await page.js('document.querySelector("#root").classList.add("chat-compact")');
  assert.equal(await fits(), true);
  await page.size(1100, 800);
  await page.js('document.querySelector("#root").classList.remove("chat-compact")');
  assert.equal(await fits(), true);
  assert.equal(await page.js('getComputedStyle(document.querySelector("[data-continued] .chat-identity")).display'), 'none');
});
