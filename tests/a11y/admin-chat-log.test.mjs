import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { test } from 'node:test';
import { browser } from '../admin-configuration/driver.mjs';

const read = file => readFileSync(new URL('../../crates/app-admin-web/' + file, import.meta.url), 'utf8');
const common = read('src/client/people/common.js');
const player = read('src/client/people/player.js');
const session = read('src/client/session.js');
const css = ['tokens', 'base', 'components'].map(name => read('../app-web-frontend/src/styles/' + name + '.css')).join('\n') + read('src/styles/admin.css');

test('staff search, context and confirmed moderation stay on the selected shard', async t => {
  const b = await browser();
  t.after(() => b.close());
  const page = await b.tab();
  await page.size(320, 740);
  await page.js(`(async () => {
    document.head.appendChild(document.createElement('style')).textContent = ${JSON.stringify(css)};
    document.body.className = 'admin';
    document.body.innerHTML = '<main data-view="chat-log" class="sheet-of-parts"></main>';
    const $ = (s,r=document) => r.querySelector(s), $$ = (s,r=document) => [...r.querySelectorAll(s)];
    const texts = ${read('locales/en-US/people.json')};
    const t = (k, vars = {}) => (texts[k] || k).replace(/\\{(\\w+)\\}/g, (_, key) => vars[key]);
    const escapeHtml = s => String(s).replaceAll('&', '&amp;').replaceAll('<', '&lt;').replaceAll('>', '&gt;');
    const apiPrefix = '/staff', views = {}, registerView = (k,fn) => views[k] = fn;
    const can = name => window.all || name === 'content:moderate', whatWaits = async () => ({userId:1});
    const validateForm = form => form.checkValidity(), submitForm = (_,label,fn) => fn();
    const formatDateTime = String, formatDuration = String, statusChip = escapeHtml, emptyState = escapeHtml;
    const withButtonLock = (_,fn) => fn(), shardOf = ({shardId}) => ({'X-Universus-Shard':shardId});
    const notify = e => window.notice = e, missingShards = () => '', jsonBody = JSON.stringify;
    const reasonField = () => '<input name="reason" required><p id="act-reason-hint"></p>';
    const openDialog = dialog => dialog.showModal();
    const loading = () => {}, finish = () => {}, failure = (_,error) => { throw error; };
    history.replaceState = (a,b,path) => window.address = path;
    Object.defineProperty(navigator,'clipboard',{value:{writeText: async text => window.copied = text}});
    Object.defineProperty(crypto,'randomUUID',{value:() => 'confirmed'});
    window.all = true; window.calls = [];
    const line = {id:25, authorId:9, author:'Cal<img>', channel:'help', channelId:23, replyToId:18, sentAt:1234, editHistory:[{from:1234,text:'Prior <img>'}], text:'<img> ' + 'x'.repeat(250)};
    const staffApi = async (path,options) => {
      if (path === '/api/admin/places') return {universes:[{id:1,name:'First',shardId:'a'},{id:2,name:'Second',shardId:'b'}]};
      calls.push({path, ...options});
      if (options.method) return {};
      if (path.includes('beforeId')) return {lines:[{...line,id:18,text:'Earlier words'}]};
      return {lines:[line,{...line,id:19,authorId:1,deleted:true}]};
    };
    ${session.slice(session.indexOf('  function shardPages('),session.indexOf('  async function serverNames'))}
    ${read('src/client/routes.js')}
    ${common.slice(common.indexOf('  const DAY'))}
    const BAN_CHOICES = [DAY], MUTE_CHOICES = [3600];
    ${player.slice(player.indexOf('  const caseField'),player.indexOf('  const recallFleet'))}
    ${read('src/client/people/reports.js')}
    await views['chat-log']($('main'));
    window.run = action => $('[data-line="25"] [data-act="' + action + '"]').click();
    window.searchLog = () => {
      const form = $('main form');
      form.elements.universe.value = '2'; form.elements.text.value = 'private phrase'; form.requestSubmit();
    };
  })()`);
  assert.equal(await page.js('calls.length'), 0);
  await page.js('searchLog()');
  assert.equal(await page.js('calls[0].headers["X-Universus-Universe"]'), '2');
  assert.match(await page.js('calls[0].path'), /text=private\+phrase/);
  assert.doesNotMatch(await page.js('address'), /phrase/);
  assert.equal(await page.js('document.querySelector(".log-meta a").getAttribute("href")'), '/staff/players?id=9&shard=b');
  assert.equal(await page.js('document.querySelector("main img, .is-deleted details:not(.line-edits)")'), null);
  assert(await page.js('document.documentElement.scrollWidth <= document.documentElement.clientWidth'));
  await page.js('run("copy")');
  assert.match(await page.js('document.querySelector(".line-edits").textContent'), /Prior <img>/);
  assert.match(await page.js('copied'), /^<img>/);
  await page.js('run("context")');
  assert.match(await page.js('calls.at(-1).path'), /universeId=2&channel=help&beforeId=25&limit=8/);
  assert.match(await page.js('document.querySelector("[data-context]").textContent'), /Earlier words/);
  await page.click('.log-actions summary');
  assert(await page.js('document.documentElement.scrollWidth <= document.documentElement.clientWidth'));
  for (const [action, path] of [['warn','users/9/warn'],['mute-room','users/9/mute'],['mute','users/9/mute'],['ban','users/9/block'],['delete-line','chat/lines/25/delete']]) {
    const n = await page.js('calls.length');
    await page.js(`run("${action}")`);
    assert.equal(await page.js('document.querySelector("dialog form").checkValidity()'), false);
    assert.equal(await page.js('calls.length'), n);
    await page.js(`(() => {const f = document.querySelector('dialog form'); f.elements.reason.value='Review of line 25';
      if (f.elements.lasts) f.elements.lasts.selectedIndex=1; f.requestSubmit();})()`);
    assert(await page.until('!document.querySelector("dialog")', 1500));
    const request = await page.js('calls.at(-1)');
    assert.equal(request.path, '/api/admin/' + path);
    assert.equal(request.headers['X-Universus-Shard'], 'b');
    assert.equal(JSON.parse(request.body).reason, 'Review of line 25');
    assert.equal(JSON.parse(request.body).channelId, action === 'mute-room' ? 23 : undefined);
  }
  assert.equal(await page.js('document.querySelectorAll(".public-log > .is-deleted").length'), 2);
  await page.js('all = false, run("by-author")');
  assert.match(await page.js('calls.at(-1).path'), /universeId=2&authorId=9&limit=/);
  assert.equal(await page.js('document.querySelector(".log-meta a, [data-act=warn], [data-act=ban], [data-act=mute]")'), null);
});
