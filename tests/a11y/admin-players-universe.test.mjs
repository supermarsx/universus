import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { test } from 'node:test';
import { browser } from '../admin-configuration/driver.mjs';

const read = file => readFileSync(new URL('../../crates/app-admin-web/' + file, import.meta.url), 'utf8');
const common = read('src/client/people/common.js');
const css = ['tokens', 'base', 'components'].map(name => read('../app-web-frontend/src/styles/' + name + '.css')).join('\n')
  + read('src/styles/admin.css') + read('src/styles/players.css');

test('universe narrows search, counts and subsequent pages, preserving staff targets', async t => {
  const b = await browser();
  t.after(() => b.close());
  const page = await b.tab();
  await page.size(390, 740);
  await page.js(`(async () => {
    document.head.appendChild(document.createElement('style')).textContent = ${JSON.stringify(css)};
    document.body.className = 'admin';
    document.body.innerHTML = '<main data-view="players" class="sheet-of-parts"></main>';
    const $ = (s,r=document) => r.querySelector(s), $$ = (s,r=document) => [...r.querySelectorAll(s)];
    const texts = ${read('locales/en-US/people.json')};
    const t = (k, vars = {}) => (texts[k] || k).replace(/\\{(\\w+)\\}/g, (_, key) => vars[key]);
    const escapeHtml = s => String(s).replaceAll('&', '&amp;').replaceAll('<', '&lt;').replaceAll('>', '&gt;');
    const apiPrefix = '/staff', views = {}, registerView = (k,fn) => views[k] = fn;
    const can = name => ['user:read','user:ban'].includes(name);
    const formatDateTime = String, formatNumber = String, numeric = Number, statusChip = escapeHtml;
    const shardOf = ({shardId}) => shardId ? {'X-Universus-Shard':shardId} : {};
    const listed = (data,key) => ({ rows: data[key], missing: data.unavailableShards });
    const missingShards = shards => shards.join(','), tipText = () => '';
    const loading = () => {}, finish = () => {}, failure = (_,error) => { throw error; };
    window.calls = [];
    const staffApi = async (path,options) => {
      if (path === '/api/admin/places') return {universes:[{id:1,name:'First',shardId:'a'},{id:2,name:'Second <img>',shardId:'b'}]};
      const q = Object.fromEntries(new URL(path, 'https://test.invalid').searchParams);
      calls.push({q,...options.headers});
      if (q.search === 'slow') await new Promise(resolve => { window.completeSlow = resolve; });
      if (q.search === 'absent') return {players:[],total:0,unavailableShards:[]};
      const limit = q.afterId ? 2 : 51;
      const players = Array.from({length:limit}, (_,i) => {
        const id = i + Number(q.afterId || 0) + 1;
        return {id,username:'Pilot' + id,universeId:Number(q.universeId || 1),sortKey:String(id),registeredAtUnix:500};
      });
      return {players,total:q.count ? 52 : undefined, unavailableShards: window.partial ? ['east'] : []};
    };
    ${read('src/client/routes.js')}
    ${common.slice(common.indexOf('  const DAY'))}
    ${read('src/client/people/players.js')}
    window.draw = () => views.players($('main'));
    await draw();
    window.pick = value => {
      const field = $('select[name="universeId"]');
      $('input[name="search"]').value = 'Pilot';
      field.value = value;
      field.dispatchEvent(new Event('change'));
    };
  })()`);
  assert.equal(await page.js('calls[0].q.universeId'), undefined);
  await page.js('document.querySelector("[data-pick]").click()');
  await page.js('pick("2")');
  await page.until('document.querySelector("[data-range]").textContent.includes("/ 52")');
  assert.equal(await page.js('document.querySelector("[data-several]").hidden'), true);
  assert.equal(await page.js('document.querySelector("select[name=universeId] option:checked").textContent'), 'Second <img> (#2)');
  assert.equal(await page.js('document.querySelector("tbody a").getAttribute("href")'), '/staff/players?id=1&shard=b');
  assert.equal(await page.js('calls.at(-1).q.search'), 'Pilot');
  assert.equal(await page.js('calls.at(-1)["X-Universus-Shard"]'), 'b');
  await page.click('[data-next]');
  await page.until('document.querySelectorAll("tbody tr").length === 52');
  assert.equal(await page.js('calls.at(-1).q.afterId'), '50');
  assert.equal(await page.js('calls.at(-1).q.universeId'), '2');
  assert.equal(await page.js('calls.at(-1).q.count'), undefined);
  await page.js('document.querySelector("[data-sort=username]").click()');
  await page.js('draw()');
  assert.equal(await page.js('calls.at(-1).q.sort'), 'username');
  assert.equal(await page.js('calls.at(-1).q.universeId'), '2');
  assert.equal(await page.js('document.querySelector("tbody td:nth-child(3)").textContent'), 'Second <img> (#2)');
  assert.equal(await page.js('document.querySelector("tbody img")'), null);
  await page.js(`(() => {window.typeTerm = term => {
    const field = document.querySelector('[name=search]');
    field.focus();
    field.value = term;
    field.dispatchEvent(new Event('input'));
  }; window.startCount = calls.length; typeTerm('s'); typeTerm('sl'); typeTerm('slow');})()`);
  await page.until('!!window.completeSlow');
  assert.equal(await page.js('calls.length - startCount'), 1);
  assert.equal(await page.js('document.querySelector("[data-list]").inert'), true);
  await page.js("typeTerm('absent')");
  await page.until('document.querySelector("[data-load]").textContent.includes("No player matches")');
  await page.js('completeSlow()');
  assert.equal(await page.js('document.querySelectorAll("tbody tr").length'), 0);
  assert.equal(await page.js('document.activeElement.name'), 'search');
  assert.equal(await page.js('document.querySelector("[data-list]").inert'), false);
  await page.js(`(() => {const bot = document.querySelector('[name=bot]');bot.value = 'true';bot.dispatchEvent(new Event('change'));})()`);
  assert.equal(await page.js('calls.at(-1).q.bot'), 'true');
  assert.equal(await page.js('document.querySelector("[data-filter-count]").textContent.trim()'), '(1)');
  await page.click('[data-quick="human"]');
  await page.click('[data-quick="banned"]');
  await page.click('[data-quick="warnings"]');
  assert.deepEqual(await page.js('["bot","banned","sort","direction","universeId","search"].map(k=>calls.at(-1).q[k])'), ['false','true','warnings','desc','2','absent']);
  await page.click('[data-quick="banned"]');
  assert.equal(await page.js('calls.at(-1).q.banned'), undefined);
  await page.click('[data-clear-scope]');
  assert.equal(await page.js('calls.at(-1).q.bot'), undefined);
  assert.equal(await page.js('calls.at(-1).q.search'), undefined);
  assert.equal(await page.js('calls.at(-1).q.sort'), 'leaderboard');
  assert.equal(await page.js('calls.at(-1)["X-Universus-Shard"]'), 'b');
  assert.equal(await page.js('document.querySelectorAll(".player-quick [aria-pressed=true]").length'), 0);
  await page.js('window.partial = true');
  await page.click('[data-clear-search]');
  assert.equal(await page.js('calls.at(-1).q.universeId'), undefined);
  assert.equal(await page.js('calls.at(-1)["X-Universus-Shard"]'), undefined);
  assert.equal(await page.js('document.querySelector("[data-missing]").textContent'), 'east');
  assert.doesNotMatch(await page.js('document.querySelector("[data-range]").textContent'), /52/);
});

test('bot rows have no human presence indicator even with a session', () => {
  const src = read('src/client/people/players.js');
  const presence = Function('t', 'say', 'tipWord', 'tipCard', 'statusChip',
    src.slice(src.indexOf('function playerPresence'), src.indexOf('function playerColumns')) + 'return playerPresence;'
  )(String, String, String, String, String);
  for (const online of [true, false]) {
    assert.equal(presence({isBot:true, online}), '');
    assert.match(presence({isBot:false, online}), online ? /people.online/ : /people.offline/);
  }
});
