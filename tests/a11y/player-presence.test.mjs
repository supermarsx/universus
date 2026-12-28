import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { test } from 'node:test';
import { browser } from '../admin-configuration/driver.mjs';

function part(file, start, end) {
  const source = readFileSync(new URL('../../crates/app-web-frontend/src/client/' + file + '.js', import.meta.url), 'utf8');
  return source.slice(source.indexOf(start), source.indexOf(end, source.indexOf(start)));
}

test('queue notifications and synthetic events never create presence, while real input is throttled', async t => {
  const b = await browser();
  t.after(() => b.close());
  const page = await b.tab();
  const watch = part('shell', 'function watchPlayerInput()', 'function start()');
  const rank = part('social/leaderboard', 'function rankChange(', 'function rankColumns(');
  await page.js(`(() => {
    const meta = () => '', signedOut = false, signedOutHandlers = new Set();
    const t = key => key, numeric = Number, escapeHtml = String;
    const ask = async path => window.calls.push(path);
    window.calls = [];
    ${watch}
    ${rank}
    watchPlayerInput();
    window.leave = () => signedOutHandlers.forEach(stop => stop());
    for (const previousRank of [3, 1, 2, null]) {
      document.body.insertAdjacentHTML('beforeend', rankChange({ previousRank, rank: 2 }));
    }
    document.dispatchEvent(new CustomEvent('queue.completed'));
    document.dispatchEvent(new Event('visibilitychange'));
    document.dispatchEvent(new MouseEvent('click'));
    document.dispatchEvent(new KeyboardEvent('keydown'));
  })()`);
  assert.deepEqual(await page.js('calls'), []);
  assert.deepEqual(await page.js(`Array.from(document.querySelectorAll('[aria-hidden]'), el => el.textContent)`), ['+1','-1','0','—']);
  const press = () => page.cdp('Input.dispatchKeyEvent', {type:'keyDown', key:'ArrowDown', code:'ArrowDown'});
  await press();
  await press();
  assert.deepEqual(await page.js('calls'), ['/api/users/me/interaction']);
  await page.js('leave()');
  await press();
  assert.equal(await page.js('calls.length'), 1);
});

test('neon trail follows flight time and leaves holds unchanged', async t => {
  const b = await browser();
  t.after(() => b.close());
  const page = await b.tab();
  const css = ['tokens', 'gameplay'].map(name => readFileSync(new URL('../../crates/app-web-frontend/src/styles/' + name + '.css', import.meta.url), 'utf8')).join('\n');
  const countdowns = part('components', 'function startCountdowns(', '  /**');
  assert.deepEqual(await page.js(`(() => {
    const style = document.createElement('style');
    style.textContent = ${JSON.stringify(css)};
    document.head.append(style);
    document.body.innerHTML = '<section class="movement" data-fleet="2"><div class="movement-route"><progress max="100" class="flight-progress"></progress><progress class="hold-progress"></progress></div><time data-total="100" data-ends="100000"></time></section>';
    const $ = (s,r) => r.querySelector(s), $$ = (s,r) => r.querySelectorAll(s);
    const numeric = Number, serverNow = () => 50000, signedOut = false, formatDuration = String;
    ${countdowns}
    startCountdowns(document.body);
    const [bar, hold] = document.querySelectorAll('progress');
    const wake = el => getComputedStyle(el).getPropertyValue('--wake').includes('linear-gradient');
    const before = wake(bar);
    document.documentElement.dataset.shipSkin = 'neon-fleet-trail';
    return [bar.value, before, wake(bar), wake(hold)];
  })()`), [50, false, true, false]);
});
