import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { test } from 'node:test';
import { browser } from '../admin-configuration/driver.mjs';

const source = readFileSync(new URL('../../crates/app-web-frontend/src/client/shell.js', import.meta.url), 'utf8');

test('resource ticks leave steady counters untouched and keep rate, capacity and energy transitions live', async context => {
  const chrome = await browser();
  context.after(() => chrome.close());
  const tab = await chrome.tab();
  await tab.js(`(() => {
    const $ = (s, r=document) => r.querySelector(s), bar = document.body;
    const STOCKS = ['metal','crystal','deuterium'];
    bar.innerHTML = [...STOCKS,'energy','darkMatter'].map(name =>
      '<div data-resource="' + name + '"><button class="resource-more"></button><strong data-amount>–</strong><small data-rate></small><progress max="100" value="0"></progress><span data-store></span></div>').join('');
    const numeric = x=>Number(x)||0, formatNumber = String, formatCompact = x=>String(Math.floor(x/1000))+'k';
    const percentText = x=>x+'%', icon = ()=>'<i></i>', tipLive = ()=>'', ENERGY_PAGE='/energy', escapeHtml = String;
    const t = (key,data)=>data?.rate || key, hardlyShort = ()=>false, shortageOf = p=>p.energy.short;
    const snapshot = {darkMatter:25, projection:{energy:{net:20,supply:25}, productionPerHour:{metal:2000}}};
    const stock = {amount:54501, percent:54, isFull:false, isNear:false, full:Infinity, empty:Infinity};
    const storageState = ()=>stock;
    ${source.slice(source.indexOf('    const stockNow'), source.indexOf('    /** Asks for the current state'))}
    drawResources(true);
    const full = $('.full-amount'), compact = $('.short-amount').firstChild;
    const observer = new MutationObserver(()=>{});
    observer.observe(bar,{childList:true,attributes:true,characterData:true,subtree:true});
    window.ticks = (count, changing) => {
      for (let i=0; i<count; i++) {
        if (changing) stock.amount++;
        drawResources();
      }
      return [observer.takeRecords().length, full.isConnected, compact.isConnected, $('.full-amount').textContent];
    };
    window.capacity = value => {
      Object.assign(stock, {isFull:value, percent:value?100:91, isNear:!value});
      drawResources();
      return [$('[data-rate]').textContent,$('progress').value,$('[data-resource]').className,$('[data-store]').textContent];
    };
    window.energy = short => {
      snapshot.projection.energy = {net:short?-50:40, supply:200, short:short?{percent:75}:null};
      snapshot.projection.productionPerHour.metal = 3000;
      snapshot.darkMatter = 31;
      drawResources(true);
      const cell = $('[data-resource="energy"]');
      return [$('[data-rate]').textContent, $('.resource-more',cell).hidden, !!$('.energy-way',cell),$('.full-amount',cell).textContent,$('[data-resource="darkMatter"] .full-amount').textContent];
    };
  })()`);
  assert.deepEqual(await tab.js('ticks(60,false)'), [0,true,true,'54501']);
  const changing = await tab.js('ticks(60,true)');
  assert.deepEqual(changing.slice(1),[true,true,'54561']);
  assert.equal(changing[0], 180); // one full amount per resource and tick
  assert.deepEqual(await tab.js('capacity(true)'), ['shell.resource.full',100,'is-full','forecast.full']);
  assert.deepEqual(await tab.js('capacity(false)'), ['+2k',91,'is-near','forecast.near91%']);
  assert.deepEqual(await tab.js('energy(true)'), ['+3k',true,true,'-50','31']);
  assert.deepEqual(await tab.js('energy(false)'), ['+3k',false,false,'40','31']);
});
