import { withFonts } from '../browser-fonts.mjs';
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { test } from 'node:test';
import { browser } from '../admin-configuration/driver.mjs';

const read = file => readFileSync(new URL('../../crates/app-web-frontend/' + file, import.meta.url), 'utf8');
const css = withFonts(['tokens', 'base', 'shell', 'components', 'social'].map(name => read('src/styles/' + name + '.css')).join('\n'));
const client = name => read('src/client/' + name + '.js');
const part = (name, start, end) => client(name).split(start)[1].split(end)[0];
const source = client('social/announcements');

test('all languages include the menu and labels for published announcement kinds', () => {
  for (const language of ['en-US','de-DE','es-ES','it-IT','fr-FR','pt-PT']) {
    const texts = JSON.parse(read('locales/' + language + '/social.json'));
    for (const [, key] of source.matchAll(/t\('(social\.[a-z_\.]+|page\.announcements)'/g)) assert.ok(texts[key], language + key);
  }
});

test('feed updates both menus, keeps rules open and marks only IDs actually displayed', async t => {
  const b = await browser();
  t.after(() => b.close());
  const page = await b.tab();
  await page.size(320, 740);
  await page.js(`(async () => {
    document.head.appendChild(document.createElement('style')).textContent = ${JSON.stringify(css)};
    document.body.innerHTML = '<nav><a class="nav-link" href="/announcements">News</a></nav>'.repeat(2) + '<main></main>';
    const $ = (s,r=document) => r.querySelector(s), $$ = (s,r=document) => [...r.querySelectorAll(s)];
    const texts = { ...${read('locales/en-US/social.json')}, ...${read('locales/en-US/public.json')}, ...${read('locales/en-US/shell.json')} };
    const t = (k,v={}) => (texts[k]?.other || texts[k] || k).replace(/\\{(\\w+)\\}/g, (_, key) => v[key]);
    const escapeHtml = s => String(s).replaceAll('&', '&amp;').replaceAll('<','&lt;').replaceAll('>','&gt;').replaceAll('"','&quot;');
    const language='en-US', numeric=Number, formatNumber=String, moment=String, formatDateTime=String, meta=()=>window.staff;
    const signedOut=false, signedOutHandlers=new Set(), icon=()=>'', localText=obj=>obj?.['en-US'];
    const statusChip=escapeHtml, query=()=>new URLSearchParams(), crossfade=fn=>fn(), finish=()=>{};
    const realtime={on:fn=>{ window.push=fn; return ()=>window.push=null; }};
    const whenLeft=(root,cb)=>window.leave=cb, tellRefusal=e=>{throw e;}, failure=(node,e)=>{throw e;};
    const withButtonLock=(_,fn)=>fn();
    const universe={id:1,name:'Deep <img>',registrationOpen:true,playerCount:9,speed:5,rules:{'fleet.cargo_multiplier':7,'private':'SECRET'}};
    window.calls=[];
    window.rows=[{id:'a',kind:'announcement',message:{'en-US':'News <img>'},unread:true},
      {id:'b',kind:'event',title:'New <img>',message:'Test',unread:true,startsAt:1,endsAt:5}];
    const unread=()=>rows.filter(item=>item.unread).length;
    const api=async (path,options)=>{
      if(path!=='/api/universe-feed'||!options.fresh) throw Error(path);
      return {universe:structuredClone(universe),announcements:structuredClone(rows),unread:unread()};
    };
    const captureApi=async path=>{if(path!=='/api/universe-feed/unread')throw Error(path);return {ok:true,value:{unread:unread()}};};
    const send=async(path,{ids,dismiss})=>{
      if (dismiss) { window.pinDismiss = {path,ids}; return {unread:unread(),pins:[window.fixed]}; }
      calls.push({path,ids});
      if(ids.includes('b')) rows.unshift({id:'c',kind:'merge',message:'New arrival',unread:true});
      rows.forEach(row=>{if(ids.includes(row.id))row.unread=false;});
      return {unread:unread()};
    };
    const playerPathRules = ${read('src/client/player_paths.json')};
    ${client('player_paths')}
    window.history.replaceState=()=>{};
    function wireTabs${part('components','function wireTabs','/** Opens a')}
    const tabStrip${part('social/shared','const tabStrip','const panelHead')}
    function registrationRules${part('auth','function registrationRules','// Use only the same public projection')}
    function eventRequirement${part('gameplay/overview','function eventRequirement','function eventOverview')}
    ${source}
    window.conditional = announcementCard({
      kind:'upcoming', id:'preview', title:'Frontier', message:'Build together', startsAt:1900000000, endsAt:null,
      condition:{metric:'economy',min:100,max:900,players:12,latch:true}, conditionMet:false
    },true);
    rows[1].condition = { mode:'any', latch:true, conditions:[
      { metric:'population', min:30 }, { metric:'military', max:350, players:2 }
    ] };
    window.pinTest=announcementPins;
    window.launchSample=announcementCard({kind:'launch',id:'n',title:'Nova <img>',message:'Test <img>',endsAt:1900000000},true);
    watchAnnouncements();
    window.show=async()=>{ $('main').dataset.view='announcements'; await loadAnnouncements($('main')); };
  })()`);
  assert.match(await page.js('conditional'), /Economy points 100 – 900.*Players required ≥ 12.*Remains active once reached.*1900000000.*No end date/s);
  assert.match(await page.js('launchSample'), /Nova &lt;img&gt;.*Test &lt;img&gt;.*Launch 1900000000/s);
  const badge = 'Array.from(document.querySelectorAll(".nav-unread .sr-only"),b=>b.textContent.trim())';
  assert.deepEqual(await page.js(badge), ['2 unread','2 unread']);
  await page.js('show()');
  assert.equal(await page.js('document.querySelectorAll("img").length'), 0);
  assert.match(await page.js(`document.querySelector('[data-entry="b"]').textContent`), /At least one of these conditions must be met.*≥ 30.*Military points ≤ 350.*Players required ≥ 2.*Remains active once reached/s);
  assert.equal(await page.js(`document.querySelectorAll('[data-entry="b"] li').length`), 2);
  assert.ok(await page.js('document.documentElement.scrollWidth <= innerWidth'));
  assert.match(await page.js('document.querySelector(".feed-copy").textContent'), /News <img>/);
  await page.click('[data-tab=rules]');
  await page.click('.feed-rules details details summary');
  assert.match(await page.js('document.querySelector(".feed-rules").textContent'), /7×/);
  assert.doesNotMatch(await page.js('document.querySelector(".feed-rules").textContent'), /SECRET/);
  await page.js('rows[0].message="Updated"');
  await page.js('push({type:"resync"})');
  assert(await page.until('document.querySelector(".feed-copy").textContent==="Updated"'));
  assert(await page.js('document.querySelector(".feed-rules details details").open'));
  assert(await page.js('document.documentElement.scrollWidth <= innerWidth'));
  assert.equal(await page.js('calls.length'), 0);
  await page.click('[data-tab=feed]');
  await page.click('[data-feed-read="a"]');
  assert.deepEqual(await page.js('calls[0]'), {path:'/api/universe-feed/read',ids:['a']});
  await page.click('[data-feed-all]');
  assert.deepEqual(await page.js('calls[1].ids'), ['b']);
  assert.deepEqual(await page.js(badge), ['1 unread','1 unread']);
  await page.click('[data-feed-all]');
  assert.deepEqual(await page.js(badge), []);
  await page.js(`(() => {
    document.body.insertAdjacentHTML('afterbegin','<header class="deck"></header>');
    window.fixed={id:'locked',message:'Always <img>',dismissible:false};
    document.querySelector('main').removeAttribute('data-view');
    pinTest([fixed,{id:'close',message:'X'.repeat(500),dismissible:true}]);
  })()`);
  assert.equal(await page.js('document.querySelectorAll("#announcement-pins button").length'),1);
  assert.equal(await page.js('document.querySelectorAll("#announcement-pins img").length'),0);
  assert.equal(await page.js('document.querySelector("#announcement-pins").scrollWidth <= innerWidth'),true);
  await page.click('[data-dismiss-pin]');
  assert.deepEqual(await page.js('pinDismiss'), {path:'/api/universe-feed/read',ids:['close']});
  assert.equal(await page.js('document.querySelector("#announcement-pins").textContent.trim()'), 'Always <img>');
  await page.js('pinTest([])');
  assert.equal(await page.js('!!document.querySelector("#announcement-pins")'), false);
  await page.js('(leave(),window.staff=true,rows[0].unread=true,show())');
  assert.equal(await page.js('document.querySelectorAll("[data-feed-read],[data-feed-all]:not([hidden])").length'),0);
  assert.deepEqual(page.errors,[]);
});
