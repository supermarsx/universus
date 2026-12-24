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
  const text = (key) => page.js(`(()=>{const n=${line(key)};return !n||n.hidden?'':n.innerText})()`);
  const open = async (address) => { await page.go(GAME + address); await page.until("document.querySelector('[data-view]')?.dataset.loaded==='true'"); await sleep(300); };

  try {
    await comeIn(page, name);
    await page.size(...SIZES.desktop);

    await scene('a price that is short says when it can be paid, and the server keeps the promise', async () => {
      await open('/buildings');
      const said = await text('shipyard');
      must('the line is there', /^Enough in .+ \((today|tomorrow|\w{3}, ).+\) at the current rate/.test(said.trim()), said);
      must('with what is missing', /Missing: .*\d/.test(said), said);
      must('nothing where all is there', await text('metal_mine') === '' || /Enough|Missing/.test(await text('metal_mine')));
      await shot('buildings-desktop');
      // The time the page promises, without waiting for it.
      const seconds = await page.js(`(()=>{const parts=${line('shipyard')}.querySelector('[data-text]').textContent.match(/in (.*?) \\(/)[1].split(' ');const of={d:86400,h:3600,m:60,s:1};return parts.reduce((sum,part)=>sum+parseInt(part)*of[part.at(-1)],0)})()`);
      await sql(`UPDATE planets SET last_resource_update = last_resource_update - interval '${seconds} seconds' WHERE id = ${planet}`);
      await open('/buildings');
      must('then it is there', await text('shipyard') === '', await text('shipyard'));
      await sql(`UPDATE planets SET metal = 1200, crystal = 700, deuterium = 300, last_resource_update = now() + interval '1 second' WHERE id = ${planet}`);
    });

    await scene('it runs on by itself, asks nothing and is announced to nobody', async () => {
      await open('/buildings');
      // A planet that was just made has its picture drawn first, which the page asks for.
      must('the pictures are there', await page.until("!document.querySelector('img[data-waiting]')", 40000));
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
      const said = await text('metal_mine');
      must('it says so', /Storage too small\. Needed: Metal storage, level \d+\./.test(said), said);
      await shot('too-small-desktop');
      await page.click('[data-card="metal_mine"] .wait-ways a');
      await page.until("document.querySelector('[data-view]')?.dataset.loaded==='true'&&location.search==='?for=metal_storage'");
      must('the card has the focus', await page.until("document.activeElement?.dataset.card==='metal_storage'"));
      await set(BASE);
    });

    await scene('the shipyard counts what is typed', async () => {
      await set(`${BASE.replace('metal = 1200, crystal = 700', 'metal = 9000, crystal = 9000')}`);
      await open('/shipyard');
      const ready = await text('small_cargo');
      must('how many now', /You can build \d+ now/.test(ready), ready);
      await page.fill({ '[data-card="small_cargo"] input': '9' });
      const said = await text('small_cargo');
      must('and when for nine', /Enough in|Storage too small/.test(said), said);
      await shot('shipyard-desktop');
      await set(BASE);
    });

    await scene('storage in the bar and on the overview, with a sign from 90 % on', async () => {
      const limit = 5000 * Math.floor(2.5 * Math.exp(20 / 33));
      await set(`${BASE.replace('metal = 1200, crystal = 700', `metal = ${limit}, crystal = ${Math.floor(limit * 0.93)}`)}`);
      await open('/overview');
      const lines = await page.js("[...document.querySelectorAll('.storage-lines .storage-line')].map(n=>n.innerText.replace(/\\s+/g,' '))");
      must('full, with what is lost', /100% Full\. Lost per hour: [\d,]+/.test(lines[0]), lines);
      must('almost full, with the time', /93% Full in .+ \(/.test(lines[1]), lines);
      must('signs, not colours alone', await page.js("document.querySelectorAll('.resource-store .icon').length===2&&document.querySelectorAll('.storage-lines strong .icon').length===2"));
      await shot('overview-desktop');
      none('forecast: axe on the overview', await axe(page, SIZES.desktop));
      // The reactor burns more than is made.
      await set(`${BASE.replace('deuterium_synthesizer = 6', 'deuterium_synthesizer = 0').replace('fusion_reactor = 0', 'fusion_reactor = 5')}`);
      await open('/overview');
      must('deuterium runs down', /Empty in /.test(await page.js("document.querySelector('.storage-lines .resource-deuterium').innerText")));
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
  } finally { await chrome.close(); }
}
