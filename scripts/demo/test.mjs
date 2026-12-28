import { test } from 'node:test';
import assert from 'node:assert/strict';
import { readFileSync, readdirSync, mkdirSync, writeFileSync } from 'node:fs';
import { createServer } from 'node:http';
import { fileURLToPath } from 'node:url';
import { join, extname } from 'node:path';
import { browser } from '../../tests/admin-configuration/driver.mjs';

const root = fileURLToPath(new URL('../..',import.meta.url));
const dir = join(root,'dist/demo');
const types = {'.html':'text/html; charset=utf-8','.css':'text/css','.js':'text/javascript','.webp':'image/webp','.woff2':'font/woff2','.svg':'image/svg+xml','.txt':'text/plain'};

test('the Pages artifact uses only relative URLs, with no production entry point', () => {
  for (const name of readdirSync(dir,{recursive:true,withFileTypes:true})) {
    if (name.isDirectory()) continue;
    assert.ok(types[extname(name.name)],name.name);
    if (!/\.(?:js|html|css)$/.test(name.name)) continue;
    const source = readFileSync(join(name.parentPath,name.name),'utf8');
    assert.doesNotMatch(source.replace(/^\s*\/\/.*$/gm,''),/\b(?:fetch|WebSocket|XMLHttpRequest|sendBeacon|localStorage|sessionStorage)\b|document\.cookie|\/api\/|(?:href|src)="(?:https?:|\/)|url\((?:https?:|\/)/);
    if (name.name.endsWith('.html')) assert.ok(source.includes("connect-src 'none'"));
  }
});

test('both demos work under a project subdirectory with no backend', async t => {
  const files = new Map(readdirSync(dir,{recursive:true,withFileTypes:true})
    .filter(entry=>entry.isFile()).map(entry=>{
      const path=join(entry.parentPath,entry.name);
      return ['/universus/'+path.slice(dir.length+1).replaceAll('\\','/').replace(/index\.html$/,''),path];
    }));
  const server = createServer((request,response) => {
    const file = files.get(request.url);
    if (!file) return response.writeHead(404).end();
    response.writeHead(200,{'Content-Type':types[extname(file)]}).end(readFileSync(file));
  });
  await new Promise(resolve=>server.listen(0,'127.0.0.1',resolve));
  t.after(()=>{server.closeAllConnections();server.close();});
  const base='http://127.0.0.1:'+server.address().port+'/universus/';
  const b=await browser();
  t.after(()=>b.close());
  const page=await b.tab();
  await page.size(1536,964);
  await page.go(base);
  assert.ok(await page.until('window.demoSpace?.current()==="Talos"'),JSON.stringify(page.errors));
  assert.equal(await page.js('document.querySelectorAll("[data-colony]").length'),8);
  await page.js('document.fonts.ready.then(()=>true)');
  if (process.env.DEMO_SCREENSHOT) {
    mkdirSync(join(root,'docs/images'),{recursive:true});
    const {data}=await page.cdp('Page.captureScreenshot',{format:'webp',quality:90});
    writeFileSync(join(root,'docs/images/gameplay.webp'),Buffer.from(data,'base64'));
  }
  await page.js('document.querySelectorAll("[data-colony]")[1].click()');
  assert.equal(await page.js('window.demoSpace.current()'),'Nysa');
  await page.js('document.querySelector("[data-colony]").click()');
  await page.click('.rail [data-page=buildings]');
  assert.ok(await page.until('document.querySelectorAll("[data-view=buildings] .art[data-effects-ready]").length>=4'));
  const before=await page.js('demoSpace.stocks()[0]');
  await page.click('[data-card=metal_mine] [data-action]');
  assert.ok(await page.js('demoSpace.stocks()[0] < '+before));
  assert.equal(await page.js('document.querySelector("[data-card=metal_mine]").dataset.level'),'28');
  await page.click('.rail [data-page=overview]');
  await page.click('[data-jobs] button');
  assert.ok(await page.js('demoSpace.stocks()[0] >= '+before));
  await page.click('.rail [data-page=shipyard]');
  assert.ok(await page.until('!document.querySelector("[data-view=shipyard]").hidden'));
  await page.js('document.querySelector("[data-card=cruiser]").scrollIntoView({block:"center"})');
  await page.click('[data-card=cruiser] [data-action]');
  assert.ok(await page.until('demoSpace.ships("Talos").cruiser===215',12000));
  await page.click('[data-reset]');
  assert.ok(await page.until('window.demoSpace?.ships("Talos").cruiser===214'));
  for (const view of ['overview','galaxy','fleet','achievements','buildings','research','defences','shipyard','leaderboard','admin/','admin/#players','admin/#universes','admin/#support','admin/#audit']) {
    await page.size(360,780);
    await page.go(base+(view.startsWith('admin/')?view:'#'+view));
    assert.ok(await page.js('document.documentElement.scrollWidth <= innerWidth'),view);
    if (view === 'admin/#players') {
      await page.click('[data-search]');
      await page.type('Vela');
      assert.equal(await page.js('document.querySelectorAll("[data-view=players] tbody tr:not([hidden])").length'),1);
      await page.js(`document.querySelector('[data-act=profile][data-id="3"]').click()`);
      assert.ok(await page.until('document.querySelector(".practice-editor[open]")?.textContent.includes("Talos")'));
    }
  }
  assert.deepEqual(page.errors,[]);
  assert.deepEqual(page.statuses.filter(([status])=>status>=400),[]);
  assert.ok(page.requests.every(req=>req.url.startsWith(base) && req.method==='GET'));
});
