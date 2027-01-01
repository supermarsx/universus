import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { test } from 'node:test';
import { browser } from '../admin-configuration/driver.mjs';

const read = file => readFileSync(new URL('../../crates/app-web-frontend/' + file, import.meta.url), 'utf8');
const css = ['tokens', 'base', 'components', 'gameplay', 'social'].map(name => read('src/styles/' + name + '.css')).join('\n');
const scripts = ['shared', 'community', 'relationships', 'players'].map(name => read('src/client/social/' + name + '.js')).join('\n');
const words = JSON.parse(read('locales/en-US/social.json'));

test('public bios preserve artwork, preview internal references on demand and save only on the owner profile', async t => {
  const b = await browser();
  t.after(() => b.close());
  const page = await b.tab();
  await page.size(320, 720);
  const original = '\n  ' + '*'.repeat(100) + '\n  </textarea><img> 42';
  await page.js(`(async () => {
    document.head.appendChild(document.createElement('style')).textContent = ${JSON.stringify(css)};
    document.body.innerHTML = '<div id="root"></div>';
    const $ = (s, r = document) => r.querySelector(s), $$ = (s, r = document) => Array.from(r.querySelectorAll(s));
    const language = 'en-US', texts = ${JSON.stringify(words)}, t = key => texts[key] || key, formatNumber = String, id = String;
    const escapeHtml = s => String(s).replaceAll('&', '&amp;').replaceAll('<', '&lt;').replaceAll('>', '&gt;');
    const tipText = () => '', icon = () => '', playerName = escapeHtml, emptyState = String, dataTable = () => '', SCORE_KINDS = [], scoreName = String;
    const loading = () => {}, finish = () => {}, failure = (_, e) => { throw e; }, feedback = (form, message) => { form.querySelector('.form-feedback').textContent = message; }, notify = () => {};
    const numeric = Number, validateForm = form => form.checkValidity(), withButtonLock = (_, f) => f(), openDialog = d => d.showModal();
    const jsonBody = JSON.stringify, query = () => new URLSearchParams(window.search || '');
    const meta = () => '', confirmAction = async () => true;
    window.lookups = []; window.orders = [];
    const captureApi = async path => {
      if (path === '/api/users/8/relationships') return {ok:true, value:{canContact:true,entries:[]}};
      if (path === '/api/users/42/profile') {
        lookups.push(path);
        return {ok:true, value:{id:42,username:'Mira'}};
      }
      return {ok:true,value:[]};
    };
    const galaxyLink = r => '<a href="/galaxy?at='+r.galaxy+':'+r.system+':'+r.position+'">Map</a>';
    const placeKind = String, shortMoment = String, moment = String;
    const goalPicture = () => '<span class="goal-picture"></span>', named = (_, fallback) => fallback;
    const ask = async path => {
      if (path !== '/api/users/8/profile-view') throw Error(path);
      window.counted = path;
    };
    const api = async (path, opts) => {
      if (path === '/api/users/8/profile?intel=true' && opts?.cache === 'no-store') return {
        id:8, username:'Lyra', badges:[], ranks:{total:62},
        recentAchievements:Array.from({length:175}, (_, i) => ({code:'new',name:'Default name',names:{'en-US':i ? 'Goal <img> '+i : 'Explorer <img>'},points:10,unlockedAt:12})),
        spyReports:[{id:73,createdAt:15,targetKind:'moon',galaxy:1,system:207,position:6}]
      };
      if (path === '/api/users/7/profile' && opts?.fresh) return {id:7,username:'Joe',badges:[],bio:${JSON.stringify(original)}};
      if (opts && window.refuse) throw new Error('Try again');
      if (opts) { orders.push({path, ...opts}); return JSON.parse(opts.body); }
      return {id:7,username:'Joe',badges:[],bio:${JSON.stringify(original)}};
    };
    ${scripts}
    window.load = () => loadPlayer($('#root'));
    await load();
  })()`);
  assert.equal(await page.js('document.querySelector("[data-bio]").textContent'), original);
  assert.ok(await page.js('document.documentElement.scrollWidth <= document.documentElement.clientWidth'));
  await page.js('document.querySelector("[data-edit-bio]").click()');
  assert.equal(await page.js('document.querySelector("textarea").value'), original);
  assert.equal(await page.js('document.querySelectorAll("[data-bio-tool]").length'), 12);
  await page.size(1280, 900);
  assert.ok(await page.js('document.querySelector("textarea").clientWidth >= document.querySelector("#profile-editor").clientWidth - 4'));
  await page.size(320, 720);
  assert.equal(await page.js('document.querySelector("#profile-editor").scrollWidth <= document.querySelector("#profile-editor").clientWidth'), true);
  await page.js(`window.area = document.querySelector('textarea'), area.setSelectionRange(area.value.length - 2, area.value.length),
    document.querySelector('[data-insert-ref="player"]').click()`);
  assert.equal(await page.js('area.value'), original);
  assert.ok(await page.until('document.querySelector("[data-ref-index]")?.textContent.includes("@Mira")'));
  assert.deepEqual(await page.js('lookups'), ['/api/users/42/profile']);
  await page.key('ArrowDown');
  await page.key('Enter');
  assert.equal(await page.js('document.activeElement === area'), true);
  assert.deepEqual(await page.js('orders'), []);
  await page.js('document.querySelector("[data-community-preview]").click()');
  assert.deepEqual(await page.js('lookups'), ['/api/users/42/profile', '/api/users/42/profile']);
  assert.equal(await page.js('document.querySelector("[data-community-output] a").getAttribute("href")'), '/players?id=42');
  const expected = original.slice(0, -2) + '[[player:42]]';
  assert.equal(await page.js('area.value'), expected);
  await page.js(`window.change = s => { area.value = s; area.dispatchEvent(new Event('input')); },
    change(String.fromCodePoint(128640).repeat(5000))`);
  assert.equal(await page.js('area.checkValidity() && document.querySelector("[data-community-output]").hidden'), true);
  await page.js('change(area.value + "x"), document.querySelector("#profile-editor").requestSubmit()');
  assert.deepEqual(await page.js('orders'), []);
  assert.equal(await page.js('document.querySelector("select[name=flag]").value'), '');
  await page.js('window.picker = document.querySelector("select[name=flag]"), picker.value = "PT", picker.dispatchEvent(new Event("change"))');
  assert.equal(await page.js('document.querySelector("[data-flag-preview] .profile-flag").title'), 'Portugal');
  await page.js(`window.refuse=true, change(${JSON.stringify(expected)}), document.querySelector('#profile-editor button[type=submit]').click()`);
  assert.equal(await page.js('document.querySelector("#profile-editor .form-feedback").textContent'), 'Try again');
  assert.equal(await page.js('!area.disabled && !picker.disabled && picker.value === "PT"'), true);
  assert.equal(await page.js('area.value'), expected);
  await page.js('window.refuse=false');
  await page.js(`window.format = key => document.querySelector('[data-bio-tool="' + key + '"]').click(),
    change("Pilot"), area.select(), format("b"), format("i")`);
  assert.equal(await page.js('area.value'), '[b][i]Pilot[/i][/b]');
  await page.js('document.querySelector("[data-community-preview]").click()');
  assert.equal(await page.js('document.querySelector("[data-community-output] strong em").textContent'), 'Pilot');
  await page.js('format("i"), area.dispatchEvent(new KeyboardEvent("keydown",{ctrlKey:true,key:"b"}))');
  assert.equal(await page.js('area.value'), 'Pilot');
  await page.js('change("A\\nB"), area.select(), format("ol"), document.querySelector("[data-community-preview]").click()');
  assert.deepEqual(await page.js('Array.from(document.querySelectorAll(".bio-ol .bio-li"), n => n.textContent)'), ['A','B']);
  await page.js('format("clear")');
  assert.equal(await page.js('area.value'), 'A\nB');
  await page.js(`change('[quote]<img src=x>[/quote][hr][i]unclosed'), document.querySelector('[data-community-preview]').click()`);
  assert.equal(await page.js('document.querySelector(".bio-quote").textContent'), '<img src=x>');
  assert.equal(await page.js('document.querySelectorAll("[data-community-output] img").length'), 0);
  assert.equal(await page.js('document.querySelector("[data-community-output]").textContent.endsWith("[i]unclosed")'), true);
  await page.js(`picker.value = "XP", picker.dispatchEvent(new Event('change'))`);
  assert.equal(await page.js('!!document.querySelector("[data-flag-preview] .pirate-flag svg")'), true);
  await page.js(`picker.value = "PT", picker.dispatchEvent(new Event('change'))`);
  await page.js(`change(${JSON.stringify(expected)}), document.querySelector('#profile-editor').requestSubmit()`);
  assert.deepEqual(await page.js('orders'), [{path:'/api/users/me/bio',method:'PUT',body:JSON.stringify({bio:expected,flag:'PT'})}]);
  assert.equal(await page.js('document.querySelector(".profile-flag").getAttribute("aria-label")'), 'Portugal');
  assert.equal(await page.js('document.querySelector("[data-bio] a").textContent'), '@Mira');
  assert.equal(await page.js('document.querySelectorAll(".profile-intel").length'), 0);
  await page.js('document.querySelector("[data-edit-bio]").click()');
  assert.equal(await page.js('document.querySelector("dialog")'), null);
  assert.equal(await page.js('document.querySelector("select[name=flag]").value'), 'PT');
  await page.js('document.querySelector("textarea").value="discard", document.querySelector("[data-cancel-bio]").click()');
  await page.js('document.querySelector("[data-edit-bio]").click()');
  assert.equal(await page.js('document.querySelector("textarea").value'), expected);
  await page.js('document.querySelector("select[name=flag]").value="", document.querySelector("#profile-editor").requestSubmit()');
  assert.equal(await page.js('orders.length'), 2);
  assert.equal(await page.js('document.querySelector(".profile-flag")'), null);
  await page.js('window.search = "id=8", load()');
  assert.equal(await page.js('document.querySelector(".profile-rank a").textContent'), '#62');
  assert.equal(await page.js('document.querySelector(".profile-rank a").getAttribute("href")'), '/leaderboard?category=total&page=2');
  assert.equal(await page.js('document.querySelector(".profile-milestones small")'), null);
  assert.equal(await page.js('document.querySelector(".profile-milestones strong").textContent'), 'Explorer <img>');
  assert.deepEqual(await page.js('Array.from(document.querySelectorAll(".profile-intel li a"),a=>a.getAttribute("href"))'), ['/galaxy?at=1:207:6','/reports?spy=73','/simulator?spy=73']);
  assert.ok(await page.js('document.documentElement.scrollWidth <= document.documentElement.clientWidth'));
  assert.equal(await page.js('document.querySelectorAll("[data-edit-bio], img").length'), 0);
  assert.equal(await page.js('document.querySelectorAll(".profile-milestones li").length'), 5);
  await page.js('document.querySelector(".profile-history summary").click()');
  assert.ok(await page.until('document.querySelectorAll(".profile-milestones li").length === 175'));
  assert.equal(await page.js('document.querySelector(".profile-history li:last-child strong").textContent'), 'Goal <img> 174');
  assert.equal(await page.js('document.querySelector(".profile-history img")'), null);
  await page.js('document.querySelector(".profile-history").open = false');
  await page.js('document.querySelector(".profile-history").open = true');
  assert.equal(await page.js('document.querySelectorAll(".profile-milestones li").length'), 175);
  await page.js('document.querySelector(".profile-history").open = false');
  await page.click('[data-relationship="request"]');
  assert.deepEqual(await page.js('orders.at(-1)'), {path:'/api/users/8/relationships',method:'PUT',body:JSON.stringify({action:'request'})});
});

test('achievement rates, public visibility and manual selections', async t => {
  const b = await browser();
  t.after(() => b.close());
  const page = await b.tab();
  await page.size(320, 720);
  await page.js(`(async () => {
    document.body.innerHTML = '<div id="root"></div>';
    const $ = (s, r = document) => r.querySelector(s), $$ = (s, r = document) => Array.from(r.querySelectorAll(s));
    const texts = ${JSON.stringify(words)}, t = (key, values = {}) => (texts[key] || key).replaceAll('{percent}', values.percent);
    const formatNumber = String, escapeHtml = String, numeric = Number, named = (_, fallback) => fallback;
    const validateForm = form => form.checkValidity(), withButtonLock = (_, f) => f(), feedback = () => {};
    const jsonBody = JSON.stringify, api = async (path, opts) => window.orders.push({path, ...opts});
    window.orders = [];
    ${scripts}
    const language = 'en-US', rarityChip = String, badgePicture = () => '', refuse = (el,msg) => el.disabled = !!msg;
    const badges = [1,2,3,4,5].map(id => ({ id,public:id!==5,code:'badge'+id,name:'Gold',description:'Shiny' }));
    $('#root').innerHTML = badgeSettings(undefined, badges) + completionRate({code:'first',rarity:'rare',completedPlayers:1,eligiblePlayers:10});
    wireBadgeSettings($('#badge-form'));
  })()`);
  assert.equal(await page.js('document.querySelector(".achievement-rate").textContent.trim()'), 'rare 10% of players');
  assert.equal(await page.js('document.querySelector("select").value'), 'auto');
  assert.equal(await page.js('document.querySelector("[data-selection]").hidden'), true);
  await page.js(`window.switchMode = mode => {const pick = document.querySelector("select"); pick.value = mode; pick.dispatchEvent(new Event('change',{bubbles:true}));},switchMode("selected")`);
  assert.equal(await page.js('document.querySelector("button[type=submit]").disabled'), true);
  assert.equal(await page.js('document.querySelectorAll("input").length'), 4);
  await page.js('document.querySelectorAll("input").forEach(input=>input.click()),document.querySelector("form").requestSubmit()');
  for (const mode of ['none','auto']) await page.js(`switchMode("${mode}"),document.querySelector("form").requestSubmit()`);
  assert.deepEqual(await page.js('orders.map(o=> JSON.parse(o.body))'), [
    {visibility:'selected',badgeIds:[1,2,3]}, {visibility:'none',badgeIds:[]}, {visibility:'auto',badgeIds:[]}
  ]);
  assert.deepEqual(page.errors, []);
});

test('alliance descriptions insert only selected search results and ignore stale or mismatched answers', async t => {
  const b = await browser();
  t.after(() => b.close());
  const page = await b.tab();
  await page.size(320, 720);
  await page.js(`(() => {
    document.head.appendChild(document.createElement('style')).textContent = ${JSON.stringify(css)};
    const $ = (s, r = document) => r.querySelector(s), $$ = (s, r = document) => Array.from(r.querySelectorAll(s));
    const language = 'en-US', texts = ${JSON.stringify(words)}, t = key => texts[key] || key, formatNumber = String;
    const escapeHtml = s => String(s).replaceAll('&', '&amp;').replaceAll('<', '&lt;').replaceAll('>', '&gt;');
    window.paths = [];
    const captureApi = async path => {
      paths.push(path);
      if (path === '/api/chat/mentions?prefix=ol') return new Promise(resolve => {
        window.delayed = () => resolve({ok:true,value:[{id:7,username:'Old'}]});
      });
      if (path === '/api/chat/mentions?prefix=mi') return {ok:true,value:[{id:42,username:'Mira'}, {id:53,username:'Milo'}]};
      if (path === '/api/users/10/profile') return {ok:true,value:{id:99,username:'Wrong'}};
      if (path === '/api/alliances?search=st&page=1') return {ok:true,value:{alliances:[{id:62,tag:'ST',name:'Stars <img>'}]}};
      if (path === '/api/alliances/62') return {ok:true,value:{id:62,tag:'ST'}};
      throw new Error(path);
    };
    ${['shared','community'].map(name => read('src/client/social/' + name + '.js')).join('\n')}
    document.body.innerHTML = '<form>' + communityEditor('description','description','Profile','  Secret note  ') + '</form>';
    window.submitted = false;
    $('form').onsubmit = e => { e.preventDefault(); window.submitted = true; };
    wireCommunityEditors(document.body);
    window.area = $('textarea');
    window.search = text => {
      const input = $('[data-ref-picker] input');
      input.value = text;
      input.dispatchEvent(new Event('input'));
    };
    area.setSelectionRange(2, 13);
    $('[data-insert-ref="player"]').click();
  })()`);
  assert.equal(await page.js('document.activeElement.value'), '');
  await page.js('search("ol")');
  assert.ok(await page.until('typeof delayed === "function"'));
  await page.js('search("mi")');
  assert.ok(await page.until('document.querySelectorAll("[data-ref-index]").length === 2'));
  await page.js('delayed()');
  assert.equal(await page.js('document.querySelector("[data-ref-index]").textContent'), '@Mira#42');
  await page.key('ArrowUp');
  assert.equal(await page.js('document.querySelector("[aria-selected=true]").textContent'), '@Milo#53');
  await page.key('Escape');
  assert.ok(await page.js('document.activeElement === area && area.value === "  Secret note  "'));
  await page.js('document.querySelector(\'[data-insert-ref="player"]\').click(), search("#10")');
  assert.ok(await page.until('document.querySelector("[data-ref-picker] [role=status]").textContent.includes("No matches")'));
  await page.key('Enter');
  assert.equal(await page.js('area.value'), '  Secret note  ');
  await page.click('[data-insert-ref="alliance"]');
  await page.type('st');
  assert.ok(await page.until('document.querySelector("[data-ref-index]")?.textContent.includes("Stars <img>")'));
  assert.ok(await page.js('!document.querySelector("img") && document.documentElement.scrollWidth <= innerWidth'));
  await page.click('[data-ref-index="0"] bdi');
  assert.ok(await page.js('area.value === "  [[alliance:62]]  " && document.activeElement === area && !submitted'));
  await page.click('[data-community-preview]');
  assert.ok(await page.until('document.querySelector("[data-community-output] a")?.getAttribute("href") === "/alliance?id=62"'));
  assert.deepEqual(await page.js('paths'), ['/api/chat/mentions?prefix=ol', '/api/chat/mentions?prefix=mi',
    '/api/users/10/profile', '/api/alliances?search=st&page=1', '/api/alliances/62']);
});
