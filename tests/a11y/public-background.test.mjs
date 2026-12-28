import { test } from 'node:test';
import { readFileSync } from 'node:fs';
import assert from 'node:assert/strict';
import { browser } from '../admin-configuration/driver.mjs';

const read = file => readFileSync(new URL('../../crates/app-web-frontend/' + file, import.meta.url));
const css = ['tokens', 'base', 'shell'].map(name => read('src/styles/' + name + '.css')).join('\n')
  .replace(/static:(first-light|sky-uhd)\.webp/g, (_, name) => 'data:image/webp;base64,' + read('static/art/' + name + '.webp').toString('base64'))
  .replace(/static:[\w.-]+/g, 'about:blank');

test('landing background and lights crop together and login uses the UHD frame', async t => {
  const b = await browser();
  t.after(() => b.close());
  const p = await b.tab();
  await p.size(3840, 2160);
  await p.js(`(() => {
    document.head.appendChild(document.createElement('style')).textContent = ${JSON.stringify(css)};
    document.body.className = 'landing-page';
    document.body.innerHTML = '<div class="footer-links"><div class="languages"></div></div>';
    const meta=()=>'', t=x=>x, $=s=>document.querySelector(s), lessMotion=window.matchMedia('(forced-colors: active)');
    let choice='always';
    const motionChoice={get:()=>choice,set:v=>choice=v};
    const applyMotion=()=>document.documentElement.dataset.motion=choice==='always'?'full':'reduced';
    applyMotion();
    ${read('src/client/sky_start.js')}
    startSky();
    window.photo = async () => {
      const style=getComputedStyle(document.body,'::before');
      const img = new Image();
      img.src = style.backgroundImage.split('"')[1];
      await img.decode();
      return [img.naturalWidth,img.naturalHeight,style.backgroundSize,style.position];
    };
  })()`);
  assert.ok(await p.until('!!document.querySelector(".landing-light")'));
  assert.deepEqual(await p.js('photo()'), [5568,3712,'cover','fixed']);
  for (const [width,height] of [[3840,2160],[390,844],[2560,1080]]) {
    await p.size(width,height);
    const size = Math.max(width * (width > 800 ? .84 : 1),height*1.5);
    assert.deepEqual(await p.js(`['::before','::after'].map(pseudo=>{
      const s=getComputedStyle(document.querySelector('.landing-light'),pseudo);
      return [Math.round(parseFloat(s.width)),Math.round(parseFloat(s.height)),s.animationName];
    })`), ['landing-reflection','landing-glint'].map(name => [Math.round(size),Math.round(size*2/3),name]));
  }
  await p.js('document.querySelector(".sky-pause").click()');
  assert.ok(await p.js('document.querySelector(".landing-light").hidden && !document.getAnimations().some(a=>a.animationName?.startsWith("landing-"))'));
  await p.size(3840,2160);
  await p.js('document.body.className="auth-page"');
  assert.deepEqual(await p.js('photo()'), [3840,2160,'cover','fixed']);
});
