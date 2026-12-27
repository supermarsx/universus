// Waiting times and storage on the pages (ECO-010 to ECO-012), against the real
// server: what a line promises comes true, reasons and shortcuts are right, and
// it fits every window. `run.mjs` tells how to start it. SHOTS names a
// directory for pictures.
import fs from 'node:fs';
import path from 'node:path';
import { browser, check, one, register, sleep, sql, GAME } from '../admin-configuration/driver.mjs';
import { SIZES, axe, layout, none } from './checks.mjs';
import { RUN, comeIn } from './world.mjs';

const { SHOTS } = process.env;

export async function forecast() {
  const name = `Wait${RUN}`;
  const player = await register(name);
  const planet = Number(await one(`SELECT MIN(id) FROM planets WHERE user_id = ${player}`));
  const set = (what) => sql(`UPDATE planets SET ${what}, last_resource_update = now() WHERE id = ${planet}`);
  const BASE = `metal = 1200, crystal = 700, deuterium = 300, metal_mine = 12, crystal_mine = 10, deuterium_synthesizer = 6, solar_plant = 16, fusion_reactor = 0,
    metal_storage = 1, crystal_storage = 1, deuterium_tank = 0, robotics_factory = 2, shipyard = 2, research_lab = 1`;
  await sql(`UPDATE users SET created_at = now() - interval '90 days' WHERE id = ${player}`);
  await sql(`INSERT INTO research (user_id) VALUES (${player}) ON CONFLICT DO NOTHING`);
  await sql(`UPDATE research SET combustion_drive = 6, impulse_drive = 3, energy_technology = 3 WHERE user_id = ${player}`);
  await set(BASE);

  const chrome = await browser();
  const page = await chrome.tab();
  const scene = async (what, run) => {
    let problem = '';
    page.errors.length = 0;
    try { await run(); } catch (error) { problem = error.stack; }
    check(`forecast: ${what}`, !problem && !page.errors.length, problem || page.errors);
  };
  const must = (what, holds, detail = '') => { if (!holds) throw Error(`${what} ${JSON.stringify(detail)}`); };
  const shot = async (title, full = false) => {
    if (!SHOTS) return;
    const { data } = await page.cdp('Page.captureScreenshot', { format: 'png', captureBeyondViewport: full });
    fs.writeFileSync(path.join(SHOTS, `forecast-${title}.png`), Buffer.from(data, 'base64'));
  };
  const line = (key) => `document.querySelector('[data-card="${key}"] .order-wait')`;
  const mark = (key) => `${line(key)}.querySelector('[data-mark]')`;
  /** What the mark is called, and what it shows. */
  const text = (key) => page.js(`(()=>{const n=${mark(key)};return n.hidden?'':n.getAttribute('aria-label')})()`);
  const bubble = "(document.querySelector('#tip')?.innerText??'').replace(/\\s+/g,' ')";
  /** What its tooltip says, opened and closed like by a key. */
  const more = async (key) => {
    // Out of sight, a tooltip closes.
    await page.js(`(${mark(key)}.scrollIntoView({block:'center'}),${mark(key)}.click(),1)`);
    const said = await page.js(bubble);
    await page.js(`(${mark(key)}.click(),1)`);
    must('the tooltip has closed', await page.js("!document.querySelector('#tip')"));
    return said;
  };
  const middle = (node) => page.js(`(()=>{const n=${node};n.scrollIntoView({block:'center'});const r=n.getBoundingClientRect();return [r.x+r.width/2,r.y+r.height/2]})()`);
  const tap = async ([x, y]) => {
    await page.cdp('Input.dispatchTouchEvent', { type: 'touchStart', touchPoints: [{ x, y }] });
    await page.cdp('Input.dispatchTouchEvent', { type: 'touchEnd', touchPoints: [] });
    await sleep(200);
  };
  const open = async (address) => { await page.go(GAME + address); await page.until("document.querySelector('[data-view]')?.dataset.loaded==='true'"); await sleep(300); };

  try {
    await comeIn(page, name);
    await page.size(...SIZES.desktop);

    await scene('a price that is short says when it can be paid, and the server keeps the promise', async () => {
      await open('/buildings');
      const said = await text('shipyard');
      must('the mark says when', /^Enough in \d+\w/.test(said), said);
      must('the shortage has visible text alongside the estimate', await page.js(`${line('shipyard')}.querySelector('[data-order-short]').innerText === 'Missing resources'`));
      const all = await more('shipyard');
      must('its tooltip says at what time', /Enough resources (today|tomorrow|\w{3}, ).+\d/.test(all), all);
      must('at which rate', all.includes('At the current rate.'), all);
      must('and what is missing', /(Metal|Crystal|Deuterium) [\d,]+ \([\d,]+ missing\)/.test(all), all);
      must('missing amounts reuse resource photos and price layout', await page.js(`${line('shipyard')}.querySelector('[data-deficit] .cost li .icon') !== null`));
      must('the figure itself has a sign as well', await page.js(`Boolean(${line('shipyard')}.closest('.order-pay').querySelector('.cost .is-short .icon + .sr-only ~ .icon'))`));
      const build = 'document.querySelector(\'[data-card="shipyard"] [data-build]\')';
      must('the exact shortfall is visible beside the button', await page.js(`(() => {
        const card = ${build}.closest('.order-card');
        const note = card.querySelector('[data-shortfall]');
        const missing = [...card.querySelectorAll('.cost .is-short:not(.energy-mark)')].map((item) => {
          const amount = item.querySelector('.sr-only:last-child').textContent.match(/[\\d,]+ missing/)[0].split(' ')[0];
          return amount + ' ' + item.className.match(/resource-(\\w+)/)[1];
        });
        return note.checkVisibility() && note.innerText.startsWith('Missing: ') && missing.length > 0 && missing.every((item) => note.innerText.includes(item));
      })()`));
      must('nothing where all is there', await text('metal_mine') === '' || /Enough/.test(await text('metal_mine')));
      must('keyboard users hear both the estimate and the missing amount', await page.js(`(() => {
        const b = ${build};
        const ids = b.getAttribute('aria-describedby').split(' ');
        return ids.includes(${mark('shipyard')}.id) && ids.includes(b.closest('.order-card').querySelector('[data-shortfall]').id);
      })()`));
      must('the button is grey, blocked and reachable', await page.js(`(() => {
        const b = ${build};
        b.focus();
        return document.activeElement === b && b.getAttribute('aria-disabled') === 'true' && getComputedStyle(b).filter.includes('grayscale');
      })()`));
      const clicks = page.requests.length;
      await page.key('Enter');
      await page.js(`(${build}.click(),1)`);
      await sleep(250);
      must('no build was sent', !page.requests.slice(clicks).some(({ url, method }) => method === 'POST' && url.endsWith('/build')));
      await page.key('Escape');
      await shot('buildings-desktop');
      // The time the page promises, without waiting for it.
      const seconds = await page.js(`(()=>{const parts=${line('shipyard')}.querySelector('[data-text]').textContent.split(' ');const of={d:86400,h:3600,m:60,s:1};return parts.reduce((sum,part)=>sum+parseInt(part)*of[part.at(-1)],0)})()`);
      await sql(`UPDATE planets SET last_resource_update = last_resource_update - interval '${seconds} seconds' WHERE id = ${planet}`);
      await open('/buildings');
      must('then it is there', await text('shipyard') === '', await text('shipyard'));
      must('the order can be placed', await page.js(`!${build}.matches('[aria-disabled="true"], [data-tip-refused]') && !${build}.closest('.order-card').querySelector('[data-shortfall]').textContent`));
      await sql(`UPDATE planets SET metal = 1200, crystal = 700, deuterium = 300, last_resource_update = now() + interval '1 second' WHERE id = ${planet}`);
    });

    await scene('it runs on by itself, asks nothing and is announced to nobody', async () => {
      await open('/buildings');
      // A planet that was just made has its picture drawn first, which the page asks for.
      // Of a picture with two sizes only the one that is shown is ever fetched, and
      // the mark of the other stays.
      const undrawn = "[...document.querySelectorAll('img[data-waiting]')].filter(i=>!i.currentSrc||i.dataset.waiting.split(' ').includes(i.currentSrc.split('?')[0].split('/').pop()))";
      must('the pictures are there', await page.until(`!${undrawn}.length`, 40000), await page.js(`${undrawn}.map(i=>[i.currentSrc,i.dataset.waiting])`));
      await sleep(500);
      const asked = page.requests.length;
      const before = await text('shipyard');
      await sleep(3200);
      must('the figures go on', await text('shipyard') !== before, before);
      must('nothing is asked', page.requests.slice(asked).every(({ url }) => !/\/(planets|shipyard|research)/.test(url)), page.requests.slice(asked).map(({ url }) => url));
      must('no live region', await page.js("![...document.querySelectorAll('.order-wait,.storage-line,.resource-store')].some(n=>n.closest('[aria-live],[role=status],[role=alert],output'))"));
    });

    await scene('a price above the storage: waiting does not help, and the way to the storage', async () => {
      await set(`${BASE.replace('metal_mine = 12', 'metal_mine = 20')}`);
      await open('/buildings');
      must('the storage limit is visible without a time', await text('metal_mine') === 'Storage too small' && await page.js(`${mark('metal_mine')}.innerText.trim()==='Storage too small'&&${mark('metal_mine')}.querySelector('.icon')!==null`), await text('metal_mine'));
      const said = await more('metal_mine');
      must('it says so, with what the storage holds and the level it needs', /^Storage too small Metal storage holds [\d,]+, level \d+ needed/.test(said), said);
      must('and what is missing', /Metal [\d,]+ \([\d,]+ missing\)/.test(said), said);
      await page.js(`(${mark('metal_mine')}.scrollIntoView({block:'center'}),${mark('metal_mine')}.click(),1)`);
      await sleep(200);
      await shot('too-small-desktop');
      await page.js(`(${mark('metal_mine')}.click(),1)`);
      must('the link has words', await page.js(`document.querySelector('[data-card="metal_mine"] .art [data-storage-way] a').getAttribute('aria-label')`) === 'To the building: Metal storage');
      await page.click('[data-card="metal_mine"] .art [data-storage-way] a');
      await page.until("document.querySelector('[data-view]')?.dataset.loaded==='true'&&location.search==='?for=metal_storage'");
      must('the card has the focus', await page.until("document.activeElement?.dataset.card==='metal_storage'"));
      await set(BASE);
    });

    await scene('two reasons at once: one mark, both in the tooltip', async () => {
      await set(BASE.replace('crystal_storage = 1, deuterium_tank = 0, robotics_factory = 2', 'crystal_storage = 5, deuterium_tank = 5, robotics_factory = 8').replace('deuterium_synthesizer = 6', 'deuterium_synthesizer = 0'));
      for (const size of ['desktop', 'phone']) {
        await page.size(...SIZES[size]);
        await open('/buildings');
        const label = await text('robotics_factory');
        must('both blockers are visible with storage first', /^Storage too small · Not enough deuterium$/i.test(label) && await page.js(`${mark('robotics_factory')}.innerText.trim()`) === label, label);
        const said = await more('robotics_factory');
        must('both are said', /Deuterium is not produced here, so waiting does not help\./.test(said) && /Metal storage holds [\d,]+, level \d+ needed/.test(said), said);
        await page.js(`(${mark('robotics_factory')}.click(),1)`);
        await sleep(200);
        await shot(`reasons-${size}`);
        await page.js(`(${mark('robotics_factory')}.click(),1)`);
      }
      await page.size(...SIZES.desktop);
      await set(BASE);
    });

    await scene('a mark opens by mouse, focus and tap, stays, and closes by Escape or a tap elsewhere', async () => {
      await open('/buildings');
      const [x, y] = await middle(mark('shipyard'));
      await page.cdp('Input.dispatchMouseEvent', { type: 'mouseMoved', x, y });
      must('the pointer opens it', await page.until("Boolean(document.querySelector('#tip'))", 2000));
      await shot('open-desktop');
      const at = await page.js("(()=>{const r=document.querySelector('#tip').getBoundingClientRect();return [r.x+r.width/2,r.y+10]})()");
      await page.cdp('Input.dispatchMouseEvent', { type: 'mouseMoved', x: at[0], y: at[1] });
      await sleep(900);
      must('it stays while one reads', await page.js("Boolean(document.querySelector('#tip'))"));
      await page.key('Escape');
      must('Escape closes it', await page.js("!document.querySelector('#tip')"));
      await page.js(`(document.querySelector('[data-card="shipyard"] .order-time button').focus(),1)`);
      await page.key('Tab');
      must('it is the next stop of the keyboard', await page.js(`document.activeElement===${mark('shipyard')}`));
      must('the focus opens it', /Enough resources/.test(await page.js(bubble)), await page.js(bubble));
      await page.key('Escape');
      await page.size(...SIZES.phone);
      await page.cdp('Emulation.setTouchEmulationEnabled', { enabled: true, maxTouchPoints: 1 });
      try {
        await open('/buildings');
        const size = await page.js(`(()=>{const r=${mark('shipyard')}.getBoundingClientRect();return [r.width,r.height]})()`);
        must('large enough for a finger', Math.min(...size) >= 44, size);
        await tap(await middle(mark('shipyard')));
        must('a tap opens it', /Enough resources/.test(await page.js(bubble)));
        await sleep(1500);
        must('it stays open', await page.js("Boolean(document.querySelector('#tip'))"));
        await shot('open-phone');
        // The margin of the page, where nothing else opens one.
        await tap([4, 400]);
        must('a tap elsewhere closes it', await page.js("!document.querySelector('#tip')"));
      } finally {
        await page.cdp('Emulation.setTouchEmulationEnabled', { enabled: false });
        await page.size(...SIZES.desktop);
      }
    });

    await scene('a card has the same height whether something is missing or not', async () => {
      const heights = () => page.js(`['shipyard','robotics_factory','metal_mine'].map(k=>{const c=document.querySelector('[data-card="'+k+'"]');return [c.querySelector('.order-line').getBoundingClientRect().height,c.querySelector('.order-pay').getBoundingClientRect().height]})`);
      for (const format of [SIZES.desktop, SIZES.narrow]) {
        await page.size(...format);
        await set(BASE.replace('metal = 1200, crystal = 700, deuterium = 300', 'metal = 0, crystal = 0, deuterium = 0'));
        await open('/buildings');
        must('something is missing', await text('shipyard') !== '');
        const short = await heights();
        await set(BASE.replace('metal = 1200, crystal = 700, deuterium = 300, metal_mine = 12', 'metal = 9000, crystal = 9000, deuterium = 9000, metal_mine = 12'));
        await open('/buildings');
        must('now it is there', await text('shipyard') === '', await text('shipyard'));
        must('nothing jumps', JSON.stringify(await heights()) === JSON.stringify(short), [short, await heights()]);
      }
      await page.size(...SIZES.desktop);
      await set(BASE);
    });

    await scene('the shipyard counts what is typed', async () => {
      await set(`${BASE.replace('metal = 1200, crystal = 700', 'metal = 9000, crystal = 9000')}`);
      await open('/shipyard');
      must('nothing is missing for one', await text('small_cargo') === '', await text('small_cargo'));
      const ready = await page.js(`document.querySelector('[data-card="small_cargo"] [data-most]').getAttribute('aria-label')`);
      must('how many now', /[1-9]/.test(ready), ready);
      await page.fill({ '[data-card="small_cargo"] input': '9' });
      const said = await text('small_cargo');
      must('and when for nine', /Enough in|Storage too small/.test(said), said);
      const order = 'document.querySelector(\'[data-card="small_cargo"] [type="submit"]\')';
      must('nine are blocked even though one fits', await page.js(`${order}.matches('[aria-disabled=true]') && ${order}.closest('.order-card').querySelector('[data-shortfall]').innerText.includes('metal')`));
      const start = page.requests.length;
      await page.js(`(${order}.form.requestSubmit(),1)`);
      await sleep(250);
      must('the form also refuses the order', !page.requests.slice(start).some(({ url }) => url.endsWith('/shipyard/build')));
      await shot('shipyard-desktop');
      await page.fill({ '[data-card="small_cargo"] input': '1' });
      must('one can be ordered immediately', await page.js(`!${order}.matches('[aria-disabled=true]') && !${order}.closest('.order-card').querySelector('[data-shortfall]').textContent`));
      await set(BASE);
    });

    await scene('storage in the bar and on the overview, with a sign from 90 % on', async () => {
      const limit = 5000 * Math.floor(2.5 * Math.exp(20 / 33));
      await set(`${BASE.replace('metal = 1200, crystal = 700', `metal = ${limit}, crystal = ${Math.floor(limit * 0.93)}`)}`);
      await open('/overview');
      const lines = await page.js("[...document.querySelectorAll('.storage-lines .storage-line')].map(n=>n.innerText.replace(/\\s+/g,' '))");
      must('full, with what is lost', /100% Full\. Lost per hour: [\d,]+/.test(lines[0]), lines);
      must('almost full, with the time', /93% Full in .+ \(/.test(lines[1]), lines);
      await set(BASE);
      await open('/overview');
      const calm = "document.querySelector('.storage-lines .resource-metal [data-mark]')";
      must('far from full it is a mark with the time', /^Metal: Full in \d/.test(await page.js(`${calm}.hidden?'':${calm}.getAttribute('aria-label')`)));
      await page.js(`(${calm}.scrollIntoView({block:'center'}),${calm}.click(),1)`);
      await sleep(200);
      await shot('storage-desktop');
      must('and the moment in its tooltip', /Storage full in .+ \(.+\).*Storage [\d,]+/.test(await page.js(bubble)), await page.js(bubble));
      await page.js(`(${calm}.click(),1)`);
      await set(`${BASE.replace('metal = 1200, crystal = 700', `metal = ${limit}, crystal = ${Math.floor(limit * 0.93)}`)}`);
      await open('/overview');
      must('signs, not colours alone', await page.js("document.querySelectorAll('.resource-store .icon').length===2&&document.querySelectorAll('.storage-lines strong .icon').length===2"));
      await shot('overview-desktop');
      none('forecast: axe on the overview', await axe(page, SIZES.desktop));
      // The reactor burns more than is made.
      await set(`${BASE.replace('deuterium_synthesizer = 6', 'deuterium_synthesizer = 0').replace('fusion_reactor = 0', 'fusion_reactor = 5')}`);
      await open('/overview');
      must('deuterium runs down', /Empty in /.test(await page.js("document.querySelector('.storage-lines .resource-deuterium').innerText")));
      await set(BASE);
    });

    await scene('a storage with a thousand times more than it holds stays in its box', async () => {
      await page.size(...SIZES.narrow);
      await set(BASE.replace('deuterium = 300', 'deuterium = 1099647000'));
      await open('/overview');
      for (const dir of ['ltr', 'rtl']) {
        await page.js(`(document.documentElement.dir='${dir}',1)`);
        const line = await page.js("document.querySelector('.storage-lines .resource-deuterium').innerText.replace(/\\s+/g,' ')");
        must('the share is large', /10,996,470%/.test(line), line);
        none(`forecast: a very full storage, ${dir}`, await layout(page));
      }
      await page.size(...SIZES.desktop);
      await set(BASE);
    });

    for (const [size, format] of Object.entries({ phone: SIZES.phone, narrow: SIZES.narrow, 'zoom-200': SIZES['zoom-200'], tablet: SIZES.tablet })) {
      await scene(`it fits, ${size}`, async () => {
        await page.size(...format);
        for (const address of ['/buildings', '/shipyard', '/research', '/overview']) {
          await open(address);
          none(`forecast: ${address} ${size}`, await layout(page));
          none(`forecast: axe ${address} ${size}`, await axe(page, format));
          if (SHOTS && size !== 'tablet') {
            await page.js("(document.querySelector('.order-wait:not([hidden]),.storage-lines')?.scrollIntoView({block:'center'}),1)");
            await shot(`${address.slice(1)}-${size}`);
          }
        }
      });
    }

    await scene('it fits in German on every page with marks', async () => {
      await page.cdp('Network.setCookie', { name: 'universus_lang', value: 'de-DE', url: GAME });
      // Otherwise the site goes back to the language of the account.
      await page.js("(sessionStorage.setItem('universus.language-synced','de-DE'),1)");
      for (const size of ['phone', 'desktop']) {
        await page.size(...SIZES[size]);
        for (const address of ['/buildings', '/research', '/shipyard', '/defences', '/missiles', '/moons', '/overview']) {
          await open(address);
          must('in German', await page.js("document.documentElement.lang") === 'de-DE');
          none(`forecast: ${address} ${size}, German`, await layout(page));
          none(`forecast: axe ${address} ${size}, German`, await axe(page, SIZES[size]));
          if (address === '/buildings') {
            must('the mark speaks German', /^Genug in \d/.test(await text('shipyard')), await text('shipyard'));
            await shot(`german-${size}`);
          }
        }
      }
    });
  } finally { await chrome.close(); }
}
