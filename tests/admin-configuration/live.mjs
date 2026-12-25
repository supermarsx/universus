// Run with the admin-configuration example and SCRIPT pointing at this file.
import assert from 'node:assert/strict';
import { ADMIN, RUN, browser, codeIn, enter, one, register, sleep, slug, staffCommand } from './driver.mjs';

const chrome = await browser();
const key = 'resources.metal_multiplier';
const stored = () => one(`SELECT current_value FROM config_parameters WHERE parameter_key = '${key}'`);
const edit = `[role=tabpanel]:not([hidden]) [data-act=edit][data-id="${key}"]`;
const connected = 'document.documentElement.dataset.live === "connected"';
const sameShell = 'window.deck === document.querySelector(".deck") && !!window.deck';

// Count actual frames without saving any request bodies, credentials or URLs.
async function observe(page, base) {
  const path = JSON.stringify(new URL(base + '/live').pathname);
  await page.cdp('Page.addScriptToEvaluateOnNewDocument', { source: `
    window.framesSeen = { incoming: 0, dashboard: 0, settings: 0 };
    window.WebSocket = new Proxy(WebSocket, {
      construct(target, args) {
        const ws = new target(...args);
        if (new URL(ws.url).pathname === ${path}) {
          ws.addEventListener('message', () => framesSeen.incoming++);
          const send = ws.send;
          ws.send = function(data) {
            if (typeof data === 'string') {
              if (data.includes('/api/admin/dashboard')) framesSeen.dashboard++;
              if (data.includes('/api/admin/settings')) framesSeen.settings++;
            }
            return send.call(this, data);
          };
        }
        return ws;
      }
    });` });
}

async function timer(page, width, height) {
  await page.size(width, height, width < 500);
  const clock = 'document.querySelector(".admin-bottom [role=timer] [data-session-time]")';
  assert(await page.until(`(() => {
    const time = ${clock};
    if (!time || !/^\\d+:\\d{2}:\\d{2}$/.test(time.innerText)) return false;
    const r = time.getBoundingClientRect();
    return r.width > 0 && r.height > 0 && r.left >= 0 && r.right <= innerWidth &&
      r.top >= 0 && r.bottom <= innerHeight && document.documentElement.scrollWidth <= innerWidth;
  })()`), `timer visible at ${width}px`);
  const remaining = `Number(${clock}.dateTime.slice(2, -1))`;
  const start = await page.js(remaining);
  assert(start > 0 && await page.until(`${remaining} < ${start}`, 3500), 'timer counts down');
}

async function prepare(writer, value) {
  await writer.cdp('Page.bringToFront');
  assert(await writer.until(`!!document.querySelector('${edit}:not([aria-disabled=true])')`));
  await writer.click(edit);
  assert(await writer.until('!!document.querySelector("#edit-value")'));
  await writer.set('#edit-value', value);
  await writer.click('dialog [data-edit] button[type=submit]');
  assert(await writer.until('document.querySelector("dialog [data-review]")?.hidden === false'));
  await writer.set('#edit-reason', 'Verify live updates');
}

async function publish(writer, reader, value) {
  // Keep the receiver visible throughout the write, so focus alone cannot
  // account for a refresh. Chrome may defer closing the background dialog.
  await reader.cdp('Page.bringToFront');
  assert(await reader.until(`!document.hidden && ${connected}`));
  assert(await reader.ready());
  const before = await reader.js('framesSeen.incoming');
  await writer.js('document.querySelector("dialog [data-review] button[type=submit]").click()');
  assert(await reader.until(`framesSeen.incoming > ${before}`), 'the second tab receives a frame');
  assert.equal(Number(await stored()), Number(value));
  assert(await reader.js(sameShell));
}

try {
  const base = ADMIN + '/' + await slug();
  const boss = 'Live' + RUN;
  await register(boss);
  const reader = await chrome.tab();
  await observe(reader, base);
  await enter(reader, base, boss, codeIn(await staffCommand('superadmin', boss)));
  assert(await reader.until(connected));
  await reader.js('Boolean(window.deck = document.querySelector(".deck"))');
  await timer(reader, 1440, 900);
  await timer(reader, 390, 844);

  const writer = await chrome.tab();
  await observe(writer, base);
  await writer.go(base + '/settings?tab=resources');
  assert(await writer.until(connected));
  const initial = await stored();
  const changed = initial === '3' ? '4' : '3';
  await prepare(writer, changed);
  const reads = await reader.js('framesSeen.dashboard');
  const requests = reader.requests.length;
  await reader.js('Boolean(window.oldFigures = document.querySelector(".overview-figures"))');
  await publish(writer, reader, changed);
  assert(await reader.until(`framesSeen.dashboard > ${reads} && oldFigures && !oldFigures.isConnected &&
    !!document.querySelector(".overview-figures")`), 'the overview refetches and renders');
  assert(await reader.js(sameShell));
  assert(!reader.requests.slice(requests).some(r => r.method === 'GET' && r.url.includes('/api/admin/dashboard')));

  await writer.cdp('Page.bringToFront');
  assert(await writer.until('!document.querySelector("dialog.editor")'));
  assert(await writer.ready());
  await prepare(writer, initial);
  await reader.cdp('Page.bringToFront');
  await reader.click('#menu-button');
  await reader.click('#menu-dialog a[href$="/settings"]');
  assert(await reader.until('!!document.querySelector("#tab-resources")'));
  await reader.click('#tab-resources');
  assert(await reader.until(`framesSeen.settings > 0 && !!document.querySelector('${edit}')`));
  await reader.click(edit);
  assert(await reader.until('!!document.querySelector("#edit-value")'));
  await reader.set('#edit-value', '7');
  await reader.js('Boolean(window.draft = document.querySelector("#edit-value"))');
  await publish(writer, reader, initial);
  await sleep(1200); // Allow the same refresh debounce as the clean overview.
  assert(await reader.js('draft.isConnected && draft.value === "7" && !!draft.closest("dialog[open]")'));
  assert(await reader.js(sameShell));
  assert.deepEqual(reader.errors, []);
  assert.deepEqual(writer.errors, []);
  console.log('Live overview refreshed, mobile draft preserved, setting restored, both timers counted down.');
} finally {
  await chrome.close();
}
