import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { test } from 'node:test';
import { browser } from '../admin-configuration/driver.mjs';

const read = file => readFileSync(new URL('../../crates/app-web-frontend/' + file, import.meta.url), 'utf8');
const texts = JSON.parse(read('locales/en-US/prizes.json'));
const choice = read('src/client/social/shared.js').match(/  function choiceHtml\([\s\S]*?\n  \}/)[0];

test('season prizes show the exact destination and never submit a cancelled transfer', async t => {
  const chrome = await browser();
  t.after(() => chrome.close());
  const tab = await chrome.tab();
  await tab.js(`(() => {
    document.body.innerHTML = '<div data-season-transfer></div>';
    const $ = (s, root = document) => root.querySelector(s);
    const meta = () => '', escapeHtml = text => String(text).replaceAll('<', '&lt;');
    const words = ${JSON.stringify(texts)};
    const t = (key, vars = {}) => (words[key] || key).replace(/\\{(\\w+)\\}/g, (_, name) => vars[name]);
    const send = async (path, body) => { calls.push([path, body]); return {}; };
    const withButtonLock = (_, run) => run(), withIdentity = run => run(), shell = { refresh: () => {} };
    const finish = () => {}, loading = () => {}, failure = (_, error) => { throw error; };
    const darkMatterText = n => n + ' DM', cosmeticName = item => item.code;
    const api = async () => ({ enabled: true, destination: window.destination, prizes: window.prizes });
    const confirmAction = async question => { window.promptText = question.text; return window.agreed; };
    ${choice}
    ${read('src/client/social/prizes.js')}
    window.calls = [];
    window.prizes = [];
    window.openPanel = () => { showPrizeTransfer(document.body); $('summary').click(); };
    openPanel();
  })()`);
  assert.ok(await tab.until('!!document.querySelector("#prize-winner")', 2000));
  await tab.js('document.querySelector("#prize-winner").value = "Winner"');
  await tab.js('document.querySelector("button").click()');
  assert.deepEqual(await tab.js('calls'), [['/api/achievements/prizes/prepare', { winnerName: 'Winner' }]]);
  await tab.js('destination = { id: 8, name: "Pilot", universe: "Orion" }');
  await tab.js('prizes = [{seasonId: 7, season: "Final", darkMatter: 50, cosmetic: "veteran-avatar"}]');
  await tab.js('openPanel()');
  assert.ok(await tab.until('!!document.querySelector("#season-prize")', 2000));
  await tab.js('document.querySelector("button").click()');
  const prompt = await tab.js('promptText');
  for (const word of ['Pilot', 'Orion', '50 DM', 'veteran-avatar']) assert.ok(prompt.includes(word));
  assert.equal(await tab.js('calls.length'), 1);
  await tab.js('agreed = true');
  await tab.js('document.querySelector("button").click()');
  assert.deepEqual(await tab.js('calls[1]'), ['/api/achievements/prizes/transfer', { seasonId: 7, destinationId: 8 }]);
  assert.ok(await tab.until('!document.querySelector("form")', 2000));
});

test('season signup uses the current login, keeps prizes local and confirms character entry', async t => {
  const chrome = await browser();
  t.after(() => chrome.close());
  const tab = await chrome.tab();
  await tab.size(320,760,true);
  await tab.js(`(async () => {
    document.head.innerHTML='<meta name="viewport" content="width=device-width, initial-scale=1">';
    document.head.appendChild(document.createElement('style')).textContent = ${JSON.stringify(['tokens','base','components','gameplay','social'].map(file=>read('src/styles/'+file+'.css')).join('\n').replace(/@font-face\s*\{[^}]*\}/g,''))};
    document.body.innerHTML='<div data-season-worlds></div><div data-season-transfer></div>';
    const $ = (s, root=document) => root.querySelector(s), meta=()=>'', finish=()=>{}, feedback=()=>{};
    const escapeHtml = text => String(text).replaceAll('<','&lt;'), formatNumber=String, formatDateTime=String, statusChip=String;
    const words = ${JSON.stringify(texts)};
    const t = (key, vars={}) => (words[key] || key).replace(/\\{(\\w+)\\}/g, (_,name)=>vars[name]);
    const withButtonLock=(_,fn)=>fn(), withIdentity=fn=>fn(), failure=(_,e)=>{throw e};
    const leaveSession=path=>window.destination=path, confirmAction=async()=>window.agreed;
    window.calls=[];
    const world={universeId:2,name:'Night',season:{id:5,name:'Run',price:3000,description:'<img src=x>',startsAtUnix:1,endsAtUnix:2},canJoin:true,invitationOnly:true,speed:5};
    window.info={eligible:true,terms:{version:'v2',minimumAge:18},worlds:[world],transfersEnabled:false};
    const api=async()=>info;
    const send=async(path,body)=>{
      calls.push([path,body]);
      Object.assign(world,{canJoin:false,joined:true,canEnter:true,username:body.username});
      return {};
    };
    ${read('src/client/social/season_worlds.js')}
    ${read('src/client/social/prizes.js')}
    window.draw=()=>showSeasonWorlds(document.body);
    await draw();
  })()`);
  assert.equal(await tab.js("document.querySelector('[data-season-transfer]').childElementCount"),0);
  assert.equal(await tab.js('document.images.length'),0);
  assert.match(await tab.js('document.body.innerText'), /Season prizes stay/);
  assert.match(await tab.js('document.body.innerText'), /3000 Dark Matter/);
  await tab.click('summary');
  await tab.js(`(() => {
    const f=document.querySelector('form');
    f.elements.username.value='NightShift';
    f.elements.invitation.value='KEY';
    f.requestSubmit();
  })()`);
  assert.equal(await tab.js('calls.length'),0);
  await tab.js(`(() => {
    const f=document.querySelector('form');
    f.elements.accept.checked=f.elements.age.checked=true;
    f.requestSubmit();
  })()`);
  assert.ok(await tab.until('!!document.querySelector("[data-play]")',2000));
  assert.deepEqual(await tab.js('calls[0]'),['/api/achievements/worlds/join',{universeId:2,seasonId:5,username:'NightShift',invitationToken:'KEY',
    terms:{acceptTerms:true,confirmAge:true,termsVersion:'v2',minimumAge:18}}]);
  await tab.click('[data-play]');
  assert.equal(await tab.js('calls.length'),1);
  await tab.js('window.agreed=true');
  await tab.click('[data-play]');
  assert.deepEqual(await tab.js('calls[1]'),['/api/achievements/worlds/enter',{universeId:2}]);
  assert.equal(await tab.js('window.destination'),'/overview');
  await tab.js('info.transfersEnabled=true,draw()');
  assert.equal(await tab.js("document.querySelector('[data-season-transfer] summary').innerText"), texts['prizes.optional']);
  assert.deepEqual(tab.errors, []);
});
