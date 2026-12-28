import assert from 'node:assert/strict';
import { spawnSync } from 'node:child_process';
import { readFileSync, writeFileSync } from 'node:fs';
import { createServer } from 'node:http';
import { test } from 'node:test';
import { browser } from '../admin-configuration/driver.mjs';

const deploy = readFileSync(new URL('../../crates/universus-cli/src/deploy.rs', import.meta.url), 'utf8');
const script = deploy.split('const CLOSED_PAGE: &str = r#"')[1].split('"#;')[0].replaceAll('\r\n', '\n');
const sh = process.platform === 'win32' ? 'C:/Program Files/Git/bin/bash.exe' : 'sh';
const assets = new URL('../../crates/app-web-frontend/static/', import.meta.url);
const mounted = script.replace('assets=/universus-static', 'assets=.');
// Git Bash can truncate a long -c argument at 8192 bytes on Windows.
// The request remains on stdin, separate from the fixed shell program.
function serve(program, input, encoding) {
  const win = process.platform === 'win32';
  return spawnSync(sh, ['-c', win ? 'eval "$UPDATER_TEST_SCRIPT"' : program], {
    env: win ? { ...process.env, UPDATER_TEST_SCRIPT: program } : process.env,
    input, encoding, cwd: assets, maxBuffer: 8 * 1024 * 1024
  });
}
const files = new Map([
  ['first-light.webp','art/first-light.webp'], ['station.webp','objects/deathstar-256.webp'],
  ['grain.webp','art/button-grain.webp'], ['inter.woff2','fonts/inter.woff2'], ['archivo.woff2','fonts/archivo.woff2']
]);

function requestAsset(path, method = 'GET') {
  const result = serve(mounted, method + ' ' + path + ' HTTP/1.1\r\n\r\n');
  assert.equal(result.status, 0, String(result.error || result.stderr));
  const end = result.stdout.indexOf('\r\n\r\n');
  const headers = result.stdout.subarray(0, end).toString();
  const body = result.stdout.subarray(end + 4);
  assert.ok(headers.includes('Content-Length: ' + body.length));
  return { headers, body };
}

test('updater serves only the fixed local artwork and font routes', () => {
  for (const [file, source] of files) {
    const { headers, body } = requestAsset('/_update/' + file);
    assert.match(headers, /^HTTP\/1.1 200 OK/);
    assert.match(headers, /X-Content-Type-Options: nosniff/);
    assert.deepEqual(body, readFileSync(new URL(source, assets)));
  }
  for (const path of ['/_update/../fonts/inter.woff2', '/_update/inter.woff2?x', '/_update/%2e%2e/.env', '/_update/unknown']) {
    assert.match(requestAsset(path).headers, /^HTTP\/1.1 503/);
  }
  assert.match(requestAsset('/_update/station.webp', 'POST').headers, /^HTTP\/1.1 503/);
  assert.equal(requestAsset('/ready').body.length, 0);
});

function render(language, method = 'GET', withArt = true) {
  const request = method + ' /fleet HTTP/1.1\r\nAccept-Language: en-US\r\nCookie: universus_lang=' + language + '\r\n\r\n';
  const reply = serve(withArt ? mounted : script, request, 'utf8');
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
  const plain = render('en-US', 'GET', false);
  assert.doesNotMatch(plain, /url\(\/_update/);
  assert.match(plain, /fetch\('\/ready'/);
  assert.match(post, /location\.replace\(location\.origin\+location\.pathname/);
  assert.doesNotMatch(post, /location\.reload/);
  let ready = false, checks = 0, release;
  const content = new Map([...files.keys()].map(file => ['/_update/' + file, requestAsset('/_update/' + file).body]));
  const server = createServer((request, response) => {
    response.setHeader('Cache-Control', 'no-store');
    if (content.has(request.url)) {
      response.setHeader('Content-Type', request.url.endsWith('.woff2') ? 'font/woff2' : 'image/webp');
      return response.end(content.get(request.url));
    }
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
  assert.ok(await page.js(`document.fonts.ready.then(() => document.fonts.check('16px Inter') && document.fonts.check('16px Archivo'))`));
  assert.match(await page.js('getComputedStyle(document.body,"::before").backgroundImage'), /first-light\.webp/);
  assert.match(await page.js('getComputedStyle(document.querySelector(".station")).backgroundImage'), /station\.webp/);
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
