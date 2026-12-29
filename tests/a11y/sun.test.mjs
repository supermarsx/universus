import { withFonts } from '../browser-fonts.mjs';
import { test } from 'node:test';
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { browser } from '../admin-configuration/driver.mjs';

const read = file => readFileSync(new URL('../../crates/app-web-frontend/' + file, import.meta.url), 'utf8');
const css = withFonts(['tokens', 'base', 'components', 'gameplay', 'tooltip'].map(file => read('src/styles/' + file + '.css')).join('\n'));
const map = read('src/client/gameplay/galaxy.js');

test('system star follows the map on hover, keyboard focus and touch', async t => {
  const chrome = await browser();
  t.after(() => chrome.close());
  const page = await chrome.tab();
  await page.size(1024, 800);
  await page.js(`(() => {
    document.head.innerHTML = '<meta name="viewport" content="width=device-width, initial-scale=1">';
    document.head.appendChild(document.createElement('style')).textContent = ${JSON.stringify(css)};
    document.body.innerHTML = '<main><div class="map-frame">${map.match(/<canvas id="system-map".*?<\/button>/)[0]}</div></main>';
    const texts = ${read('locales/en-US/gameplay.json')};
    const language = 'en-US', signedOutHandlers = new Set(), numeric = n => Number(n) || 0;
    const escapeHtml = String, t = key => texts[key], icon = () => '', moves = () => false;
    ${read('src/client/tooltip.js')}
    ${map.slice(map.indexOf('  const colour ='), map.indexOf('  /** Numbers from 0 to 1'))}
    const system = systemCanvas(document.querySelector('canvas'), () => {});
    window.draw = letter => system.draw({ galaxy: 2, system: 14, positions: 3, slots: [],
      star: {letter, radius: 1.25, kelvin: 5900, orbits: [.1, 1, 4.8]} }, true);
    draw('G');
  })()`);
  const visible = 'document.querySelector(".system-sun")?.getAttribute("aria-describedby") === "tip"';
  await page.until('document.querySelector(".system-sun").clientHeight > 0');
  const point = await page.js('(() => {const r=document.querySelector("canvas").getBoundingClientRect();return {x:r.x+6,y:r.y+r.height/2}})()');
  await page.cdp('Input.dispatchMouseEvent', { type:'mouseMoved', ...point });
  assert(await page.until(visible));
  const content = await page.js('document.querySelector("#tip").innerText');
  for (const word of ['yellow star','1.25 R☉','0.1 – 4.8 AU','0 / 3']) assert.ok(content.includes(word), content);
  await page.key('Escape');
  await page.cdp('Input.dispatchMouseEvent', {type:'mouseMoved',x:600,y:600});
  await page.key('Tab');
  assert(await page.until(visible));
  await page.key('Escape');
  await page.size(360, 800, true);
  await page.cdp('Emulation.setTouchEmulationEnabled', {enabled:true});
  await page.js("draw('K')");
  await page.until('document.querySelector(".system-sun.is-tall") !== null');
  const touch = await page.js('(() => {const r=document.querySelector("canvas").getBoundingClientRect();return {x:r.x+r.width/2,y:r.y+6}})()');
  await page.cdp('Input.dispatchTouchEvent', {type:'touchStart',touchPoints:[touch]});
  await page.cdp('Input.dispatchTouchEvent', {type:'touchEnd',touchPoints:[]});
  assert(await page.until(visible));
  assert.match(await page.js('document.querySelector("#tip").innerText'), /orange star/);
  assert.deepEqual(page.errors, []);
});

test('visible orbit, actions and sun follow a colonization and departure in place', async t => {
  const chrome = await browser();
  t.after(() => chrome.close());
  const page = await chrome.tab();
  await page.size(1024, 800);
  await page.js(`(async () => {
    document.head.appendChild(document.createElement('style')).textContent = ${JSON.stringify(css)};
    document.body.innerHTML = '<form id="galaxy-controls"><input name="galaxy"><input name="system"></form>' +
      '<div class="map-frame">${map.match(/<canvas id="system-map".*?<\/button>/)[0]}</div>' +
      ['galaxy-prev','galaxy-next','galaxy-own','star-choice','panel-colonies','galaxy-status','system-list','slot-choice'].map(id => '<div id="'+id+'"></div>').join('');
    const texts = ${read('locales/en-US/gameplay.json')};
    const language='en-US', numeric=n=>Number(n)||0, t=(k,p)=>typeof texts[k]==='string'?texts[k]:texts[k]?.[p?.count===1?'one':'other']?.replace('{count}',p.count) || k;
    const escapeHtml=String, icon=()=>'', moves=()=>false, globe=()=>'', worldTip=()=>'', worldName=()=>'', BOT_MARK=' [BOT]';
    const $=(key,root=document)=>root.querySelector(key), $$=(key,root=document)=>[...root.querySelectorAll(key)];
    const wireTabs=()=>{}, playerName=String, daytime={ look:()=> 'day' }, safeAssetPath=()=>null;
    const tipText=()=>'';
    ${read('src/client/social/shared.js').match(/  function reportFlag[^]*?\n  }/)[0]}
    const dataTable=({rows,columns})=>rows.map(r=>columns.map(c=>c.html(r)).join('')).join('');
    const realtime={on(fn){window.news=fn; return ()=>{};}}, windowHistory={replaceState(){}};
    const galaxies=[{galaxy:1,systems:3,stars:'GGG'}];
    const openDialog = card => card.showModal(), finish = () => {}, formatNumber = String;
    const captureApi = async path => ({ok:path === '/api/users/42/profile',value:{username:'Tessa',scores:{total:145},ranks:{total:3}}});
    const mentionIdentity = player => player.name + ' #' + player.rank;
    window.slots=[];
    const api=async path=>path==='/api/galaxy'?galaxies:{galaxy:1,system:2,positions:3,slots:window.slots,
      star:{letter:'G',kelvin:5900,radius:1,orbits:[.1,1,2]}};
    ${read('src/client/gameplay/shared.js')}
    ${map.slice(0,map.indexOf('  /** Numbers from 0 to 1')).replace('window.history.replaceState','windowHistory.replaceState')}
    const starCanvas=()=>({draw(){},stop(){}});
    const system=galaxyPage(document.body,{planets:[],moons:[],galaxies,rules:{},here:{galaxy:1,system:2,position:1}});
    await system.open();
    system.watch();
    const field=$('[name=system]');
    field.focus();
    field.value='3';
    window.slots=[{position:1,planetName:'Haven',occupant:'Tessa',playerId:42}];
  })()`);
  const chosen = 'document.querySelector("#slot-choice")';
  const inhabited = 'JSON.parse(document.querySelector(".system-sun").dataset.tipCard).rows[2][1]';
  assert(await page.until(chosen + '.innerText.includes("Haven")', 8000));
  assert.equal(await page.js(inhabited), '1 / 3');
  assert.deepEqual(await page.js("Array.from(document.querySelectorAll('#galaxy-status bdi'), el=>el.textContent)"), ['1 planet','0 planets','0 players','5900 K']);
  assert.equal(await page.js("document.querySelectorAll('[data-orbit-player]').length"), 2);
  await page.click('#slot-choice [data-orbit-player]');
  assert.ok(await page.until("document.querySelector('dialog[open]')?.innerText.includes('Tessa #3')"));
  assert.equal(await page.js("document.querySelector('dialog a').getAttribute('href')"), '/players?id=42');
  assert.equal(await page.js("document.querySelector('dialog a:last-child').getAttribute('href')"), '/messages?to=Tessa');
  await page.key('Escape');
  await page.js("document.querySelector('[name=system]').focus()");
  assert.ok(await page.js(chosen + '.querySelector("a[href*=attack]") !== null'));
  assert.ok(await page.js("document.activeElement.value === '3'"));
  await page.js('(() => {window.slots=[];news({data:{eventType:"planet.moved"}})})()');
  assert(await page.until(chosen + '.querySelector("a[href*=colonize]") !== null', 2000));
  assert.equal(await page.js(inhabited), '0 / 3');
  assert.equal(await page.js("document.querySelector('#galaxy-status bdi').textContent"), '0 planets');
  assert.ok(await page.js("document.activeElement.value === '3'"));
  assert.deepEqual(page.errors, []);
});

test('all galaxy map shapes paint and open the same selected system', async t => {
  const chrome = await browser();
  t.after(() => chrome.close());
  const page = await chrome.tab();
  await page.size(1024, 800);
  const selected = await page.js(`(async () => {
    document.head.appendChild(document.createElement('style')).textContent = ${JSON.stringify(css)};
    document.body.innerHTML='<div class="map-frame"><canvas></canvas></div>';
    const language='en-US', numeric=Number, moves=()=>false;
    ${map.slice(map.indexOf('  const GALAXY_FORMS'), map.indexOf('  function galaxyPage'))}
    ${map.slice(map.indexOf('  const colour ='))}
    const canvas = document.querySelector('canvas'), picks = [];
    const view = starCanvas(canvas, [], n => picks.push(n));
    for (const shape of GALAXY_FORMS) {
      view.draw({galaxy:1,system:42,systems:499,shape,stars:'G'.repeat(499)});
      for (let i=0;i<2;i++) await new Promise(requestAnimationFrame);
      const {x,y} = galaxySystems(1,shape,499)[41], box = canvas.getBoundingClientRect();
      canvas.dispatchEvent(new MouseEvent('click', {
        clientX:box.left+box.width/2+x*(box.width/2-40),
        clientY:box.top+box.height/2+y*(box.height/2-24)
      }));
    }
    view.stop();
    return picks;
  })()`);
  assert.deepEqual(page.errors, []);
  assert.deepEqual(selected,Array(9).fill(42));
});
