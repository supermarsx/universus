// Measures every main page as a player meets it, with a release build:
//
//   cargo build --release --locked --bins
//   SCRIPT=speed/measure.mjs cargo run --release --locked -p app-admin-web --example admin-configuration
//
// DELAYS=0,50,150 (milliseconds added to every request), ROUNDS=3 (page changes
// to pages seen before), OUT=<file> for the numbers as JSON. Needs a quiet
// machine; budgets.mjs has the checks that do not.
import fs from 'node:fs';
import { GAME, browser, sleep, sql } from '../admin-configuration/driver.mjs';
import { RICH, comeIn, makeWorld, sameWorld } from '../a11y/world.mjs';
import { PAGES, PUBLIC, percentile, press, watch } from './watch.mjs';

const DELAYS = (process.env.DELAYS || '0,50,150').split(',').map(Number);
const ROUNDS = Number(process.env.ROUNDS || 3);

if (process.env.RUN) await sameWorld(); else await makeWorld();
// Three browsers of one player at the same time are more than one player may ask.
await sql(`UPDATE config_parameters SET current_value = '100000' WHERE parameter_key = 'limits.requests_per_minute'`);
await sleep(11000);
console.log(`RUN=${process.env.RUN || RICH.split('_').at(-1)}`);

async function measure(delay) {
  const chrome = await browser();
  const page = await chrome.tab();
  const spy = await watch(page);
  const result = { delay, first: [], repeat: [], fresh: [], seen: [] };
  await comeIn(page, RICH);
  // The first visit, with nothing kept, and the same again.
  for (const path of [...PUBLIC, ...PAGES]) {
    await spy.delay(delay);
    await page.cdp('Network.clearBrowserCache');
    const open = () => page.cdp('Page.navigate', { url: GAME + path });
    result.first.push(await spy.run(open, path));
    result.repeat.push(await spy.run(open, path));
  }
  // From the overview to a page that this document has not shown yet.
  for (const path of PAGES.slice(1)) {
    await page.go(`${GAME}/overview`);
    result.fresh.push(await spy.run(() => press(page, path), path));
  }
  // Round and round through all pages.
  await page.go(`${GAME}/overview`);
  for (let round = 0; round <= ROUNDS; round += 1) {
    for (const path of [...PAGES.slice(1), '/overview']) {
      const cost = await spy.run(() => press(page, path), path);
      if (round) result.seen.push(cost);
    }
  }
  await chrome.close();
  return result;
}

const results = await Promise.all(DELAYS.map(measure));
for (const { delay, ...parts } of results) {
  for (const [name, list] of Object.entries(parts)) {
    const times = list.map(({ time }) => time);
    console.log(`\n${name}, ${delay} ms added: median ${percentile(times, .5)} ms, p95 ${percentile(times, .95)} ms, ${times.filter((time) => time === null).length} never usable`);
    console.log('page | time | paint | documents | requests (api) | KiB | shift | long tasks | blocking');
    for (const path of new Set(list.map((cost) => cost.path))) {
      const mine = list.filter((cost) => cost.path === path);
      const middle = (key) => percentile(mine.map((cost) => cost[key]), .5);
      const [one] = mine;
      console.log(`${path} | ${middle('time')} | ${middle('paint') ?? '-'} | ${middle('documents')} | ${middle('requests')} (${middle('api')}) | ${(middle('bytes') / 1024).toFixed(1)} | ${Math.max(...mine.map(({ shift }) => shift)).toFixed(3)} | ${mine.flatMap(({ long }) => long).join(' ') || '-'} | ${one.blocking.length}${mine.some(({ refused }) => refused.length) ? ` | ${[...new Set(mine.flatMap(({ refused }) => refused))].join(', ')}` : ''}`);
    }
  }
}
if (process.env.OUT) fs.writeFileSync(process.env.OUT, JSON.stringify(results.map((result) => ({ ...result, ...Object.fromEntries(['first', 'repeat', 'fresh', 'seen'].map((name) => [name, result[name].map(({ sent, ...cost }) => ({ ...cost, sent: sent.map(({ url, bytes, isCached, status }) => ({ url: url.replace(GAME, ''), bytes, isCached, status })) }))])) }))));
process.exit(0);
