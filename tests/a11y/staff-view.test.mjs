import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { createServer } from 'node:http';
import { test } from 'node:test';
import { setTimeout as sleep } from 'node:timers/promises';
import { browser } from '../admin-configuration/driver.mjs';

const script = readFileSync(new URL('../../crates/app-web-frontend/src/client/staff_view.js', import.meta.url), 'utf8');

async function site(t, route) {
  const server = createServer((request, response) => {
    response.setHeader('Cross-Origin-Opener-Policy', 'same-origin');
    response.setHeader('Content-Type', 'text/html');
    route(request, response);
  });
  await new Promise(resolve => server.listen(0, '127.0.0.1', resolve));
  t.after(() => server.close());
  return 'http://127.0.0.1:' + server.address().port;
}

test('only the tab that exchanged a staff link closes after the end message', async t => {
  const game = await site(t, ({ url }, res) => {
    const boot = `<script>
      const $$ = selector => [...document.querySelectorAll(selector)], AUTH_FORMS = {};
      const feedback = () => {}, t = String, jsonBody = JSON.stringify;
      ${script}
    </script>`;
    if (url === '/staff-view/open') { res.writeHead(204); return res.end(); }
    if (url === '/staff-view') return res.end(boot + '<script>openStaffView({})</script>');
    if (url === '/overview') return res.end('<script>location.assign("/shipyard")</script>');
    if (url === '/shipyard') return res.end('<script>location.assign("/staff-view?ended=1")</script>');
    if (url === '/staff-view?ended=1') return res.end('<p data-view-ended>Manual close</p>' + boot);
    res.end();
  });
  const dashboard = await site(t, (_, res) => res.end(`<a target="_blank" rel="noopener noreferrer" href="${game}/staff-view#code=example&universe=3">Open</a>`));
  const chrome = await browser();
  t.after(() => chrome.close());
  const page = await chrome.tab();
  await page.go(dashboard + '/players?search=test');
  const open = async () => (await page.cdp('Target.getTargets')).targetInfos.some(info => info.url === game + '/staff-view?ended=1');
  await page.click('a');
  for (let i = 0; i < 50 && !await open(); i++) await sleep(100);
  assert.ok(await open(), 'the end message appears');
  await sleep(1000);
  assert.ok(await open(), 'staff have time to read it');
  for (let i = 0; i < 50 && await open(); i++) await sleep(100);
  assert.ok(!await open(), 'the staff tab closes after the delay');
  assert.equal(await page.js('location.href'), dashboard + '/players?search=test');
  const unrelated = await chrome.tab();
  await unrelated.go(game + '/staff-view?ended=1');
  assert.equal(await unrelated.text(), 'Manual close');
});
