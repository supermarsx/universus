import { test } from 'node:test';
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { withFonts } from '../browser-fonts.mjs';
import { browser } from '../admin-configuration/driver.mjs';

const read = file => readFileSync(new URL('../../crates/app-web-frontend/' + file, import.meta.url), 'utf8');
const css = withFonts(['tokens','base','components','shell','social'].map(style => read('src/styles/' + style + '.css')).join('\n'));
const components = read('src/client/components.js');
const tabs = components.slice(components.indexOf('  function wireTabs'), components.indexOf('  /** Opens a `<dialog>'));
const words = Object.assign({}, ...['social', 'gameplay'].map(file => JSON.parse(read('locales/en-US/' + file + '.json'))));

test('market offers align on desktop, reflow on mobile and retain trade and auction controls', async t => {
  const b = await browser();
  t.after(() => b.close());
  const p = await b.tab();
  await p.size(1280, 900);
  await p.js(`(async () => {
    document.head.appendChild(document.createElement('style')).textContent = ${JSON.stringify(css)};
    const texts = ${JSON.stringify(words)}, t=(k,vars={})=>Object.entries(vars).reduce((s,[key,v])=>s.replace('{'+key+'}',v),texts[k]?.other||texts[k]||k);
    const $=(q,r=document)=>r.querySelector(q), $$=(q,r=document)=>[...r.querySelectorAll(q)];
    const escapeHtml=v=>String(v).replaceAll('<','&lt;').replaceAll('"','&quot;'), playerName=escapeHtml,
      icon=()=>'<svg class="icon"></svg>', tipWord=String, tipText=()=>'', numeric=Number, formatNumber=n=>n.toLocaleString('en-US'),
      id=String, shortMoment=String, serverNow=Date.now, formatDuration=()=> '23:48:40', resourceName=String,
      place=()=> '[2:146:8]', galaxyLink=()=>'<a href="/galaxy">[2:146:8]</a>',
      RESOURCE_LABELS={metal:()=> 'Metal',crystal:()=> 'Crystal',deuterium:()=> 'Deuterium'};
    const noop=()=>{}, emptyState=String, page={}, pageHead={fill:noop}, shell={refresh:noop}, chosenPlanet=()=>({planet,planets:[planet]}),
      planet={id:9,name:'Talos'}, presentUnits=()=>[], unitName=String, loading=noop, finish=noop, startCountdowns=noop, soon=noop,
      reloadView=noop, query=()=>new URLSearchParams(), playerPaths={select:noop}, crossfade=fn=>fn(), jsonBody=JSON.stringify,
      failure=(_,e)=>{throw e}, confirmAction=()=>true, withButtonLock=(_,fn)=>fn();
    const listings=[1,2].map(n=>({id:n, seller:{userId:n,username:n===1?'Mira':'LongPlayerNameWithoutSpaces12345'},
      place:{galaxy:2,system:146,position:8},offered:{resource:'crystal',amount:1234567890},wanted:{resource:'metal',amount:23456},priceMilli:1020,expiresAt:2000000000}));
    window.auction={enabled:true,bid:100,close:2000000000};
    window.offerQueries=[];
    const api=async path=>path.endsWith('/me') ? {id:1}:path.includes('my-history') ? {transactions:[]}:path.includes('my-listings') ? {listings:[]}:(offerQueries.push(Object.fromEntries(new URL(path,'https://test.invalid').searchParams)), {listings,total:2});
    const captureApi=async path=>({ok:true,value:window.auction}),send=async (path,body)=>{window.sent={path,body};window.auction.leading=true};
    ${tabs}
    ${read('src/client/social/shared.js')}
    ${read('src/client/social/market.js')}
    const openDialog=dialog=>dialog.showModal();
    const flightPlanner=(root,origin,planets,trade)=>{
      window.plan=[origin.id,trade.place,trade.wanted,trade.ships];
      root.innerHTML='<button type="button" id="use-plan">Use</button>';
      $('#use-plan',root).onclick=()=>trade.use(origin,{large_cargo:4});
    };
    wireQuote=(form,target,order,ask)=>{window.quote=[ask,order()]};
    formDialog=opts=>{
      window.trade=opts.fields;
      const form=document.createElement('form');
      form.innerHTML=opts.fields;
      opts.opened(form);
    };
    document.body.innerHTML='<main></main>';
    window.redraw=()=>loadMarketplace($('main'));
    await window.redraw();
    await document.fonts.ready;
    return true;
  })()`);
  assert.equal(await p.js("document.querySelectorAll('.offer-table th[scope=col]').length"), 6);
  assert.equal(await p.js("document.querySelectorAll('.offer-table [data-accept]').length"), 1);
  assert.ok(await p.js(`[...document.querySelectorAll('.offer-table thead th')].every((head,i)=>
    [...document.querySelectorAll('.offer-table tbody tr')].every(row=>row.children[i].getBoundingClientRect().left===head.getBoundingClientRect().left))`));
  assert.ok(await p.js(`(() => {
    const plan = document.querySelector('.offer-table [data-trade-plan]');
    return plan.nextElementSibling.matches('[data-accept]') && !plan.textContent.trim()
      && plan.getAttribute('aria-label').includes('Simulator') && !!plan.querySelector('svg');
  })()`));
  assert.equal(await p.js("document.querySelectorAll('[data-market-sort]').length"), 6);
  for (const dir of ['asc', 'desc']) {
    await p.click('[data-market-sort="price"]');
    assert.equal(await p.js("offerQueries.at(-1).direction"),dir);
    assert.equal(await p.js("document.querySelector('th[aria-sort]').getAttribute('aria-sort')"),dir+'ending');
  }
  await p.click('#market-filter summary');
  await p.js(`(() => {
    const f=document.querySelector('#market-filter').elements;
    Object.entries({seller:'Mira & Co',galaxy:2,system:146,min:20,maxWanted:300,minPrice:98.5,expiresWithin:3})
      .forEach(([key,value])=>f[key].value=value);
    f.hideOwn.click();
  })()`);
  assert.deepEqual(await p.js("offerQueries.at(-1)"),{page:'1',pageSize:'20',seller:'Mira & Co',galaxy:'2',system:'146',min:'20',maxWanted:'300',minPrice:'985',expiresWithin:'3',hideOwn:'true',sort:'price',direction:'desc'});
  for (const width of [768, 390, 320]) {
    await p.size(width, 810);
    assert.ok(await p.js(`document.documentElement.scrollWidth <= innerWidth &&
      [...document.querySelectorAll('.offer-table td,.offer-table tbody th')].every(cell=>cell.scrollWidth<=cell.clientWidth+1)`), 'No overflow at '+width);
    assert.equal(await p.js(`getComputedStyle(document.querySelector('.offer-table td[data-label]'),'::before').content`),'"You get"');
  }
  const before = await p.js('offerQueries.length');
  await p.js("document.querySelector('#filter-max').value='10'");
  await p.click('#market-filter input[name=hideOwn]');
  assert.equal(await p.js("document.querySelector('#filter-max').validity.customError"),true);
  assert.equal(await p.js('offerQueries.length'),before);
  await p.click('[data-market-reset]');
  assert.deepEqual(await p.js('offerQueries.at(-1)'),{page:'1',pageSize:'20',sort:'created',direction:'desc'});
  await p.click('[data-trade-plan="2"]');
  assert.deepEqual(await p.js('window.plan'),[9,{galaxy:2,system:146,position:8},{resource:'metal',amount:23456},{}]);
  await p.click('#use-plan');
  assert.deepEqual(await p.js('window.quote'),['/api/marketplace/listings/2/quote',{planetId:9,ships:{small_cargo:0,large_cargo:4}}]);
  assert.equal(await p.js('!!window.sent'),false);
  await p.click('[data-accept="2"]');
  assert.match(await p.js('window.trade'), /accept-from/);
  await p.click('#tab-auction');
  await p.js("document.querySelector('#bid-metal').value='110'");
  await p.click('#auction-bid button[type=submit]');
  assert.deepEqual(await p.js('window.sent'), {path:'/api/marketplace/auction',body:{planetId:9,close:2000000000,bid:110}});
  assert.ok(await p.js("!document.querySelector('#panel-auction').hidden && document.querySelector('#auction-bid button[type=submit]').disabled"));
  await p.js('window.auction.enabled=false,window.redraw()');
  assert.ok(await p.js("!document.querySelector('#tab-auction') && !document.querySelector('#panel-offers').hidden"));
});
