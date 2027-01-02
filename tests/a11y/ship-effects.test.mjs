import { withFonts } from '../browser-fonts.mjs';
import { test } from 'node:test';
import assert from 'node:assert/strict';
import { readFileSync, writeFileSync } from 'node:fs';
import { browser } from '../admin-configuration/driver.mjs';

const read = path => readFileSync(new URL('../../crates/app-web-frontend/' + path, import.meta.url));
const names = ['battlecruiser','battleship','destroyer','bomber','recycler'];

test('ship portraits keep weapons and salvage aligned to stationary hulls', async t => {
  const chrome = await browser();
  t.after(() => chrome.close());
  const page = await chrome.tab();
  await page.size(780,360);
  const css = ['tokens','base','components','gameplay','shell','portrait_light'].map(key => read('src/styles/'+key+'.css')).join('\n');
  const pictures = names.map(key => 'data:image/webp;base64,' + read('static/objects/'+key+'-256.webp').toString('base64'));
  await page.js(`(async () => {
    document.documentElement.dataset.motion = 'full';
    document.head.appendChild(document.createElement('style')).textContent = ${JSON.stringify(withFonts(css))};
    ${String(read('src/client/gameplay/art.js')).replace('@objects@','test|'+names.map(key=>key+':p').join(' '))}
    document.body.style.cssText = 'display:grid;grid-template-columns:repeat(3,256px);grid-template-rows:repeat(2,170px);margin:0;gap:3px';
    const pictures = ${JSON.stringify(pictures)};
    for (const [i,key] of ${JSON.stringify(names)}.entries()) {
      const holder = document.createElement('div');
      holder.className = 'thing-window';
      holder.style.width = '256px';
      holder.innerHTML = art.html(key,{size:256,lazy:false});
      const image = holder.querySelector('img');
      image.removeAttribute('srcset');
      image.src = pictures[i];
      document.body.append(holder);
      await image.decode();
    }
  })()`);
  assert.equal(await page.js('document.getAnimations().length'), 0);
  const result = await page.js(`(() => {
    const frames = [...document.querySelectorAll('.art')];
    for (const frame of frames) frame.dataset.effectsReady = '';
    for (const track of document.getAnimations()) {
      const {delay,duration} = track.effect.getTiming();
      track.pause();
      const peak = {'deck-salvo':.19,'destroyer-discharge':.34,'bomb-release':.25};
      track.currentTime = peak[track.animationName] ? delay + duration * (1 + peak[track.animationName]) :
        ['falling-charge','charge-ignition'].includes(track.animationName) ? 1600 : 1250;
    }
    return {
      guns: frames.slice(0,3).map(frame=>getComputedStyle(frame,'::after').backgroundImage),
      jets: [...frames[3].querySelectorAll('.charge-jet')].map(jet => Number(getComputedStyle(jet).opacity)),
      bombs: document.getAnimations().filter(a=>a.animationName==='falling-charge').length,
      scrap: document.getAnimations().filter(a=>a.animationName==='salvage-intake').length,
      hulls: frames.map(frame=>getComputedStyle(frame.querySelector('img')).transform)
    };
  })()`);
  assert.equal(result.guns[0].match(/linear-gradient/g)?.length, 2);
  assert.match(result.guns[1], /4\.6px/);
  assert.equal(result.guns[2].match(/radial-gradient/g)?.length, 6);
  assert.equal(result.bombs, 3);
  assert.ok(result.jets[0] > .7 && result.jets[1] > .5 && result.jets[2] === 0);
  if (process.env.BOMBER_SHOT) {
    const clip = await page.js("document.querySelector('[data-art=bomber]').getBoundingClientRect().toJSON()");
    writeFileSync(process.env.BOMBER_SHOT, Buffer.from((await page.cdp('Page.captureScreenshot', {clip:{...clip,scale:2}})).data, 'base64'));
  }
  assert.equal(result.scrap, 5);
  assert.deepEqual(result.hulls, Array(5).fill('none'));
  await page.js("document.documentElement.dataset.motion='reduced'");
  assert.equal(await page.js('document.getAnimations().length'), 0);
  assert.deepEqual(page.errors, []);
});
