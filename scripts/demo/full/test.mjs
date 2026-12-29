import {test} from 'node:test';
import assert from 'node:assert/strict';
import {browser} from '../../../tests/admin-configuration/driver.mjs';
import {createServer} from 'node:http';
import {readFileSync, readdirSync, writeFileSync} from 'node:fs';
import {join,extname,resolve} from 'node:path';

const dir=resolve(process.env.DEMO_OUT||'dist/full');
const types={'.html':'text/html; charset=utf-8','.css':'text/css','.js':'text/javascript','.webp':'image/webp','.woff2':'font/woff2','.svg':'image/svg+xml','.png':'image/png'};
test('signed-in demo shells work under /universus/demo/ and return to documentation',async t=>{
  const files=new Map(readdirSync(dir,{recursive:true,withFileTypes:true}).filter(e=>e.isFile()).map(e=>{
    const file=join(e.parentPath,e.name);
    return ['/universus/demo/'+file.slice(dir.length+1).replaceAll('\\','/').replace(/index\.html$/,''),file];
  }));
  const server=createServer((req,res)=>{
    if(req.url==='/universus/')return res.writeHead(200,{'Content-Type':'text/html'}).end('<title>Documentation</title>');
    const f=files.get(req.url.split('?')[0]);
    if(!f)return res.writeHead(404).end();
    res.writeHead(200,{'Content-Type':types[extname(f)]}).end(readFileSync(f));
  });
  await new Promise(resolve=>server.listen(0,'127.0.0.1',resolve));
  t.after(()=>{server.closeAllConnections();server.close()});
  const base='http://127.0.0.1:'+server.address().port+'/universus/demo/';
  const b=await browser();
  t.after(()=>b.close());
  for(const role of ['player','admin']){
    const p=await b.tab();
    await p.size(1440,940);
    await p.go(base+(role==='admin'?'admin/':''));
    await new Promise(r=>setTimeout(r,450));
    assert.match(await p.js("document.querySelector('.practice-notice')?.innerText||''"),/limited functionality/);
    await p.click('.practice-notice button');
    assert.deepEqual(await p.js("[...document.querySelectorAll('#practice-bar a')].map(a=>a.pathname)"),
      [role==='admin'?'/universus/demo/':'/universus/demo/admin/','/universus/']);
    assert.equal(await p.js("!!document.querySelector('.practice-notice')"),false);
    const links=await p.js("[...new Set([...document.querySelectorAll('.rail a.nav-link')].map(a=>a.pathname))]");
    assert.ok(links.length>=(role==='player'?25:34), role+' navigation');
    console.log(role,links.length);
    if(process.env.DEMO_PROOF)writeFileSync(join(process.env.DEMO_PROOF,role+'.png'),Buffer.from((await p.cdp('Page.captureScreenshot')).data,'base64'));
    if(process.env.DEMO_SCREENSHOT&&role==='player'){
      const shot=await p.cdp('Page.captureScreenshot',{format:'webp',quality:92});
      writeFileSync('docs/images/gameplay.webp',Buffer.from(shot.data,'base64'));
    }
    if(role==='player'){
      assert.ok(await p.until("!!document.querySelector('#alerts-link[aria-expanded=false]')",3000));
      await p.click('#alerts-link');
      assert.ok(await p.until("document.querySelectorAll('.notice-preview li').length===5",2500));
      assert.equal(await p.js("!!document.querySelector('dialog:modal')"),false);
      await p.click('.notice-preview-links a');
      assert.ok(await p.until("!!document.querySelector('[data-notice-search]')",3000));
      await p.js(`(()=>{const q=document.querySelector('[data-notice-search]');q.value='Lyra';q.dispatchEvent(new Event('input',{bubbles:true}))})()`);
      assert.ok(await p.until("document.querySelector('#notification-list')?.innerText.includes('Lyra') && !document.querySelector('#notification-list').innerText.includes('Solar plant')",3000));
      await p.js("document.querySelector('[data-notice-search]').value='',document.querySelector('[data-notice-archive]').click()");
      assert.ok(await p.until("!!document.querySelector('[data-notice-action=restore]')",3000));
    }
    for(const to of links){
      await p.js(`[...document.querySelectorAll('.rail a.nav-link')].find(a=>a.pathname===${JSON.stringify(to)}).click()`);
      await p.until(`practiceLocation.pathname===${JSON.stringify(to)} && !document.querySelector('#content [aria-busy=true]')`,2500);
      await new Promise(r=>setTimeout(r,250));
      const seen=await p.js(`[practiceLocation.pathname,document.querySelector('#content [data-view]')?.dataset.view,document.querySelector('#content')?.innerText?.slice(0,51)]`);
      assert.equal(seen[0],to);
      assert.doesNotMatch(seen[2]||'',/This could not be loaded|Something went wrong/);
      console.log(to,seen[1],seen[2]?.split('\n')[0]);
      if(role==='player' && to==='/funding'){
        assert.ok(await p.until("!!document.querySelector('.funding-page')",3000));
        assert.equal(await p.js("!!document.querySelector('.funding-page :is(form,[data-portal],a[href^=https]),[data-funding-menu]:not([hidden])')"),false);
      }
      if(role==='player' && to==='/players'){
        assert.ok(await p.until("!!document.querySelector('.profile-views strong')",2500));
        for(const expected of ['public','private']){
          await p.js("document.querySelector('[data-visibility]').click()");
          assert.deepEqual(await p.js("[document.querySelector('#profile-views').value,document.querySelector('#profile-sharing').value]"),[expected,'private']);
          await p.js(`(()=>{const v=document.querySelector('#profile-views');v.value='${expected==='public'?'private':'public'}';v.form.requestSubmit()})()`);
          assert.ok(await p.until("!document.querySelector('#profile-views') && !!document.querySelector('[data-visibility]')",2500));
        }
      }
      if(p.errors.length>0)break;
    }
    if(role==='player'){
      const extra=await p.js('Object.keys(universusPages)');
      assert.ok(extra.length>=40);
      for(const to of extra.filter(path=>!links.includes(path))){
        await p.js(`(()=>{const a=document.createElement('a');a.href=${JSON.stringify(to)};document.body.append(a);a.click();a.remove()})()`);
        assert.ok(await p.until(`practiceLocation.pathname===${JSON.stringify(to)}`,3000),to);
        await new Promise(r=>setTimeout(r,270));
        assert.doesNotMatch(await p.js("document.querySelector('#content').innerText"),/This could not be loaded|Something went wrong/,to);
      }
    }
    await p.size(360,780);
    assert.ok(await p.js('document.documentElement.scrollWidth<=innerWidth'),role);
    console.log('missing',await p.js('[...practice.missing||[]]'),'errors',p.errors.slice(0,5),'http',p.statuses.filter(([status])=>status>=400).slice(0,10));
    assert.deepEqual(await p.js('[...practice.missing||[]]'),[]);
    assert.deepEqual(p.errors,[]);
    assert.deepEqual(p.statuses.filter(([status])=>status>=400),[]);
    assert.deepEqual(p.requests.filter(r=>r.method!=='GET'||!r.url.startsWith(base)&&!r.url.startsWith('data:image/')).map(r=>[r.method,r.url.slice(0,104)]).slice(0,8),[]);
    await p.click('#practice-bar a[href="/universus/"]');
    assert.ok(await p.until("location.pathname==='/universus/' && document.title==='Documentation'",3000),role);
  }
});
