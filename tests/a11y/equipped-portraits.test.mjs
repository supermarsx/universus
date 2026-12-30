import assert from 'node:assert/strict';
import { readFileSync, writeFileSync } from 'node:fs';
import { test } from 'node:test';
import { browser } from '../admin-configuration/driver.mjs';

const read = file => readFileSync(new URL('../../crates/app-web-frontend/' + file, import.meta.url));
const css = ['tokens', 'gameplay', 'portrait_light', 'livery'].map(name => read('src/styles/' + name + '.css')).join('\n')
  .replace(/static:(solar-foundry|solar-crystal|solar-deuterium)\.webp/g, (_, name) =>
    'data:image/webp;base64,' + read('static/art/' + name + '.webp').toString('base64'));
const picture = key => '<img alt="" src="data:image/webp;base64,' + read('static/objects/' + key + '-256.webp').toString('base64') + '">';
const art = key => '<span class="art" data-art="' + key + '">' + picture(key) + '</span>';

test('equipped portraits follow slot changes independently from previews, with a static reduced-motion look', async t => {
  const b = await browser();
  t.after(() => b.close());
  const page = await b.tab();
  await page.size(1024, 1250);
  const html = ['metal_mine', 'crystal_mine', 'deuterium_synthesizer', 'solar_plant', 'cruiser', 'battleship', 'rocket_launcher'].map(art).join('') +
    '<div data-view="overview" class="homeworld is-moving"><div class="scene-picture">' + picture('terraformer') + '</div></div>' +
    '<div class="skin-preview" data-decoration="signal-beacon">' + art('terraformer') + '</div>' +
    '<div class="skin-preview" data-ship-skin="matrix-battleship">' + art('battleship') + '</div>';
  await page.js(`(async () => {
    document.head.appendChild(document.createElement('style')).textContent = ${JSON.stringify(css)} +
      'body {display:grid; align-items:start; grid-template-columns:repeat(3,256px); background:black; gap:8px} .scene-picture {position:relative;}';
    document.body.innerHTML = ${JSON.stringify(html)};
    window.slots = document.documentElement.dataset;
    Object.assign(slots, {motion:'full', buildingSkin:'solar-foundry', shipSkin:'matrix-cruiser', decoration:'matrix-decoration'});
    ${read('src/client/image_effects.js')}
    await Promise.all([...document.images].map(x => x.decode()));
    window.applied = () => [...document.querySelectorAll('[data-livery]')].map(e => e.dataset.livery);
    window.effects = () => document.getAnimations().filter(a => a.animationName?.startsWith('livery-')).length;
  })()`);
  assert.ok(await page.until('applied().length===7', 4000));
  assert.deepEqual(await page.js('applied()'), ['solar-foundry','solar-foundry','solar-foundry','matrix-cruiser','matrix-decoration','signal-beacon','matrix-battleship']);
  assert.ok(await page.until('document.querySelectorAll("[data-livery=solar-foundry][data-lit]").length===3'));
  assert.equal(await page.js('new Set([...document.querySelectorAll("[data-lit]")].map(el=>getComputedStyle(el).backgroundImage)).size'),3);
  assert.equal(await page.js('document.querySelectorAll("[data-livery=solar-foundry] svg").length'),0);
  assert.ok(await page.js('effects()>0'));
  assert.ok(await page.js(`[...document.querySelectorAll('[data-livery]')].every(e =>
    e.ariaHidden==='true' && e.parentElement.hasAttribute('data-effects-ready') && getComputedStyle(e).pointerEvents==='none' && e.clientWidth>0)`));
  if (process.env.LIVERY_PROOF) writeFileSync(process.env.LIVERY_PROOF, Buffer.from((await page.cdp('Page.captureScreenshot')).data, 'base64'));
  await page.js('slots.motion="off"');
  assert.equal(await page.js('effects()'), 0);
  await page.js('slots.shipSkin="signal-hull",slots.buildingSkin="signal-facade",slots.decoration="signal-beacon"');
  assert.deepEqual(await page.js('applied()'), [...Array(4).fill('signal-facade'),'signal-hull','signal-hull','signal-beacon','signal-beacon','matrix-battleship']);
  await page.js(`slots.shipSkin='neon-fleet-trail',
    document.body.insertAdjacentHTML('beforeend', ${JSON.stringify(['bomber','solar_satellite','excavator','deathstar'].map(art).join(''))})`);
  assert.ok(await page.until('document.querySelectorAll("[data-effects-ready] [data-portrait=bomber] g").length===2', 4000));
  assert.deepEqual(await page.js(`[...document.querySelectorAll('[data-livery="neon-fleet-trail"]')].map(e =>
    [e.dataset.portrait, e.querySelectorAll('g').length])`), [['cruiser',1],['battleship',2],['bomber',2]]);
  assert.equal(await page.js('effects()'), 0);
  assert.ok(await page.js(`[...document.querySelectorAll('[data-livery="neon-fleet-trail"]')].every(e =>
    Math.abs(e.clientHeight - e.parentElement.querySelector('img').clientHeight) < 2)`));
  if (process.env.TRAIL_PROOF) writeFileSync(process.env.TRAIL_PROOF, Buffer.from((await page.cdp('Page.captureScreenshot')).data, 'base64'));
  await page.js('delete slots.shipSkin,delete slots.buildingSkin,delete slots.decoration');
  assert.deepEqual(await page.js('applied()'), ['signal-beacon','matrix-battleship']);
});
