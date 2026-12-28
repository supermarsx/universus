import assert from 'node:assert/strict';
import { spawnSync } from 'node:child_process';
import { readFileSync, writeFileSync } from 'node:fs';
import { createServer } from 'node:http';
import { test } from 'node:test';
import { browser } from '../admin-configuration/driver.mjs';

const deploy = readFileSync(new URL('../../crates/universus-cli/src/deploy.rs', import.meta.url), 'utf8');
const script = deploy.split('const CLOSED_PAGE: &str = r#"')[1].split('"#;')[0].replaceAll('\r\n', '\n');
const sh = process.platform === 'win32' ? 'C:/Program Files/Git/bin/bash.exe' : 'sh';

function render(language, method = 'GET') {
  const request = method + ' /fleet HTTP/1.1\r\nAccept-Language: en-US\r\nCookie: universus_lang=' + language + '\r\n\r\n';
  const reply = spawnSync(sh, ['-c', script], { input: request, encoding: 'utf8' });
  assert.equal(reply.status, 0, String(reply.error || reply.stderr));
  const [headers, html] = reply.stdout.split('\r\n\r\n');
  assert.match(headers, /503 Service Unavailable/);
  assert.match(headers, /X-Universus-Update: 1/);
  assert.ok(headers.includes('Content-Length: ' + Buffer.byteLength(html)));
  assert.ok(html.includes('<html lang="' + language.slice(0, 2) + '">'));
  return html;
}

test('standalone update page checks availability, retries and opens the game in the same tab', async t => {
  const pages = new Map(['en-US','de-DE','es-ES','fr-FR','it-IT','pt-PT'].map(lang => [lang, render(lang)]));
  const post = render('en-US', 'POST');
  assert.match(post, /location\.replace\(location\.origin\+location\.pathname/);
  assert.doesNotMatch(post, /location\.reload/);
  let ready = false, checks = 0, release;
  const server = createServer((request, response) => {
    response.setHeader('Cache-Control', 'no-store');
    if (request.url === '/ready') {
      checks++;
      if (ready) return response.end('{"status":"ok"}');
      release = () => response.end('{"status":"loading"}');
      return;
    }
    const lang = request.url.slice(1).split('?')[0];
    if (!pages.has(lang)) return response.writeHead(204).end();
    response.writeHead(ready ? 200 : 503, {'Content-Type':'text/html; charset=utf-8'});
    response.end(ready ? '<h1>Online</h1>' : pages.get(lang));
  });
  await new Promise(resolve => server.listen(0, '127.0.0.1', resolve));
  t.after(() => { server.closeAllConnections(); server.close(); });
  const url = 'http://127.0.0.1:' + server.address().port;
  const b = await browser();
  t.after(() => b.close());
  const page = await b.tab();
  await page.size(320, 640);
  for (const lang of pages.keys()) {
    await page.go(url + '/' + lang);
    assert(await page.js('document.documentElement.scrollWidth <= innerWidth && document.querySelector("#retry").getBoundingClientRect().bottom < innerHeight'), lang);
    assert.equal(await page.js('document.documentElement.lang'), lang.slice(0,2));
    assert.match(await page.js('document.querySelector("#seconds").textContent'), /^\d+ s$/);
    if (process.env.MAINTENANCE_SHOT && lang === 'fr-FR') writeFileSync(process.env.MAINTENANCE_SHOT + '-mobile.png', Buffer.from((await page.cdp('Page.captureScreenshot')).data, 'base64'));
  }
  await page.size(1200, 760);
  const target = url + '/en-US?next=1';
  await page.go(target);
  assert.match(await page.text(), /The game will open automatically/);
  if (process.env.MAINTENANCE_SHOT) writeFileSync(process.env.MAINTENANCE_SHOT + '.png', Buffer.from((await page.cdp('Page.captureScreenshot')).data, 'base64'));
  await page.cdp('Emulation.setEmulatedMedia',{features:[{name:'prefers-reduced-motion',value:'reduce'}]});
  await page.click('#retry');
  assert(await page.until("document.querySelector('#status').classList.contains('checking')"));
  assert.equal(await page.js('document.getAnimations().length'), 0);
  await page.js('document.querySelector("#retry").click()');
  assert.equal(checks, 1);
  release();
  assert(await page.until("document.getElementById('seconds').textContent==='10 s'"));
  ready = true;
  assert(await page.heading('Online'));
  assert.equal(await page.js('location.href'), target);
  assert.equal(checks, 2);
  assert.deepEqual(page.errors, []);
});
