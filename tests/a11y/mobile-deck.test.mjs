import { test } from 'node:test';
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { withFonts } from '../browser-fonts.mjs';
import { browser } from '../admin-configuration/driver.mjs';

const read = file => readFileSync(new URL('../../crates/app-web-frontend/' + file, import.meta.url), 'utf8');
const css = withFonts(['tokens','base','components','shell','space','tooltip','resource_pictures']
  .map(style => read('src/styles/' + style + '.css')).join('\n'))
  .replace(/static:(space-[\w-]+\.webp)/g, (_, name) => 'data:image/webp;base64,' +
    readFileSync(new URL('../../crates/app-web-frontend/static/space/' + name, import.meta.url)).toString('base64'));
const shell = read('src/client/shell.js');
const mobile = shell.slice(shell.indexOf('    function mobileDeck'), shell.indexOf('    function start()'));

test('phone resources collapse in place, footer moves once and returns on desktop', async t => {
  const b = await browser();
  t.after(() => b.close());
  const p = await b.tab();
  await p.size(390, 800);
  await p.device({ 'prefers-color-scheme': 'light' });
  await p.js(`(async () => {
    document.head.appendChild(document.createElement('style')).textContent = ${JSON.stringify(css)};
    document.body.className = 'app';
    const cells = ['99,999','5,781','85.5M','−1,254','1.25M'].map((value,i) =>
      '<li class="resource"><button class="tip-word resource-more"></button><span class="icon resource-picture"></span><strong>' +
      value + '</strong><small>' + (i===3 ? '<a href="#energy" class="energy-way">−25%</a>' : '+10/h') + '</small></li>').join('');
    document.body.innerHTML = '<header class="deck"><div class="deck-tools">Terra</div><ul class="resource-bar">' + cells +
      '</ul></header><main style="min-height:2000px"></main><div class="player-bottom"><footer class="site-footer"><nav class="footer-links"><div class="languages"><details><summary>English</summary><div class="language-list"><button>English</button></div></details></div></nav><p class="footer-copy">Universus</p></footer><nav class="tab-bar">Menu</nav></div><dialog class="sheet" id="menu-dialog"><div class="dialog-heading">Menu</div><nav>Pages</nav></dialog>';
    window.$ = (q, root=document) => root.querySelector(q);
    window.bar = $('.resource-bar');
    window.footer = $('.site-footer');
    ${mobile}
    mobileDeck();
    await document.fonts.ready;
  })()`);
  const height = await p.js('bar.offsetHeight');
  const top = await p.js("$('main').offsetTop");
  await p.js('scrollTo(0, 180)');
  assert.ok(await p.until("bar.classList.contains('is-compact')",1200));
  assert.equal(await p.js("$('main').offsetTop"), top);
  assert.ok(await p.js('bar.offsetHeight') < height);
  assert.equal(await p.js("getComputedStyle(document.body).backgroundColor"), 'rgb(11, 14, 28)');
  await p.js("$('main').className = 'guide'");
  assert.equal(await p.js("getComputedStyle(document.body).backgroundColor"), 'rgb(11, 14, 28)');
  for (const w of [390,320]) {
    await p.size(w,800);
    assert.ok(await p.js(`[...bar.children].every(c => c.scrollWidth <= c.clientWidth + 1 &&
      c.querySelector('strong').getBoundingClientRect().left >= c.querySelector('.icon').getBoundingClientRect().right)`));
    assert.equal(await p.js("$('.player-bottom').children.length"), 1);
    assert.ok(await p.js(`(() => {
      const cell = $('.energy-way').closest('.resource').getBoundingClientRect();
      return !!document.elementFromPoint(cell.x + cell.width/2, cell.y + cell.height/2).closest('.energy-way');
    })()`));
  }
  await p.js("$('#menu-dialog').showModal()");
  await p.click('.languages summary');
  assert.ok(await p.js("$('.language-list button').checkVisibility()"));
  await p.js("$('#menu-dialog').close()");
  await p.js('scrollTo(0,0)');
  assert.ok(await p.until('bar.offsetHeight > 40'));
  await p.size(1280,800);
  assert.ok(await p.until("$('.player-bottom > .site-footer') === footer"));
  assert.equal(await p.js("document.querySelectorAll('.site-footer').length"), 1);
});

test('phone sky stays dark when the compositor treats luminance masks as alpha', async t => {
  const b = await browser();
  t.after(() => b.close());
  const p = await b.tab();
  await p.device({ 'prefers-color-scheme': 'light' });
  await p.size(390, 844, true);
  await p.js(`(() => {
    document.head.innerHTML = '<meta name="viewport" content="width=device-width, initial-scale=1">';
    document.head.appendChild(document.createElement('style')).textContent = ${JSON.stringify(css)} +
      'html::before, body::before, body::after { mask-mode: alpha !important; }';
    document.documentElement.dataset.motion = 'full';
    document.body.className = 'app';
    document.body.style.minHeight = '2400px';
  })()`);
  for (const [width, height] of [[390,844],[844,390]]) {
    await p.size(width,height,true);
    await p.js('scrollTo(0,420)');
    await p.js('new Promise(done => requestAnimationFrame(() => requestAnimationFrame(() => done(true))))');
    const { data } = await p.cdp('Page.captureScreenshot', { format: 'png' });
    const [mean, spread] = await p.js(`(async () => {
      const image = await createImageBitmap(new Blob([Uint8Array.from(atob('${data}'), c=>c.charCodeAt(0))], {type:'image/png'}));
      const ctx = new OffscreenCanvas(image.width,image.height).getContext('2d');
      ctx.drawImage(image,0,0);
      const pixels = ctx.getImageData(0,0,image.width,image.height).data;
      let total = 0, min = 255, max = 0;
      for (let i=0; i<pixels.length; i+=4) {
        const y = (pixels[i]+pixels[i+1]+pixels[i+2])/3;
        total += y;
        min = Math.min(min,y);
        max = Math.max(max,y);
      }
      return [total*4/pixels.length,max-min];
    })()`);
    t.diagnostic(`Sky at ${width}px, average brightness ${mean.toFixed(1)}/255`);
    assert.ok(mean < 65, `sky at ${width}px has average brightness ${mean}/255`);
    assert.ok(spread > 40, `stars should still be visible at ${width}px`);
  }
});
