import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { createServer } from 'node:http';
import { test } from 'node:test';
import { setTimeout as sleep } from 'node:timers/promises';
import { browser } from '../admin-configuration/driver.mjs';

const read = file => readFileSync(new URL('../../crates/app-web-frontend/src/client/' + file, import.meta.url), 'utf8');
const visits = read('visits.js');
const auth = read('auth.js');
const check = '/game-api/api/auth/staff-view';
const login = '/game-api/api/auth/login';
const script = `
  window.universusText = ${read('../../locales/en-US/public.json')};
  ${read('core.js')}
  ${read('answers.js')}
  const playerPathRules = ${read('player_paths.json')};
  ${read('player_paths.js')}
  const UNIVERSE_SHUT = {}, noop=()=>{}, sessionEnd=()=>0;
  window.universusPages = Object.fromEntries(['/overview','/galaxy','/players'].map(path =>
    [path,{nav:path,title:path,view:path.slice(1),help:'',body:path,needs:path==='/overview'?[]:['/api/planets']}]));
  const leavePage=noop, pageAds={noteFirst:noop,needsDocument:()=>false,show:noop};
  const looks={start:noop,has:()=>true,use:noop}, pageHead={show:noop,preload:()=>window.preloads++};
  const notices={drop:noop}, colony={}, shell={refresh:noop}, installed={drawBack:noop};
  const crossfade=fn=>fn(), startView=()=>window.draws++;
  ${visits.slice(visits.indexOf('  const visits ='),visits.indexOf('  function watchPlayer()'))}
  // The provider itself and local computation are outside this fixture.
  // Exercise the real consent button, API error handling and second request.
  const solveChallenge=()=>new Promise(()=>{});
  ${auth.slice(auth.indexOf('  const CAPTCHA_SCRIPT'),auth.indexOf('  /** Sends the browser to a provider.'))}
  window.draws=window.preloads=0;
  window.activeSession=sameSession;
  window.askPlanets=()=>api('/api/planets',{headers:{'X-Extra':'proof'}});
  window.beginLogin=()=>{postForm($('form'),'/api/auth/login',{username:'Fixture'}).then(()=>window.done=true)};
  window.turnstile={render:(node,options)=>{window.consent=options.action;options.callback('test-response')}};
  visits.start();
  })();`;

async function fixture(t) {
  const calls = [];
  const state = { active:true, calls };
  const server = createServer(async (req,res)=>{
    const url=req.url;
    if (url.startsWith('/game-api/')) {
      let body='';
      for await (const part of req) body+=part;
      calls.push({url,method:req.method,mark:req.headers['x-view-mark'],extra:req.headers['x-extra'],body:body && JSON.parse(body)});
      res.setHeader('content-type','application/json');
      res.setHeader('x-site-version','current');
      if (url===check && state.hold) await state.hold;
      if (url===check && state.mismatch) {
        res.statusCode=401;
        return res.end(JSON.stringify({success:false,error:'Ended'}));
      }
      if (url===login && !JSON.parse(body).challenge) {
        res.statusCode=403;
        return res.end(JSON.stringify({success:false,error:'Challenge',code:'challenge_required',challenge:{form:'login',captcha:{siteKey:'fixture'}}}));
      }
      return res.end(JSON.stringify({success:true,data:{active:state.active,readOnly:true}}));
    }
    res.setHeader('content-type','text/html');
    if (url==='/staff-view?ended=1') return res.end('<p id="end">Ended</p>');
    if (!['/overview','/login'].includes(url)) return res.end('<p id="outside">Outside</p>');
    const staff = url==='/overview';
    res.end(`<!doctype html><meta name="site-version" content="current">
      <meta name="server-time" content="${Date.now()}">
      <meta name="page-changes" content="on">
      ${staff?'<meta name="staff-view" content="'+(Math.floor(Date.now()/1000)+3600)+'"><meta name="view-mark" content="ab1234">':''}
      <body class="${staff?'app':''}"><div class="staff-view-banner">Read only</div>
      <a id="player" href="/players?id=14">Player</a><a id="system" href="/galaxy/2/72/8">System</a>
      <a id="admin" href="/panel/players/14">Admin</a>
      <h1>Overview</h1><div id="page-help"></div><main id="content">/overview</main>
      <form><p class="form-feedback"></p></form><script>${script}</script>`);
  });
  await new Promise(resolve=>server.listen(0,'127.0.0.1',resolve));
  t.after(()=>server.close());
  const chrome=await browser();
  t.after(()=>chrome.close());
  const page=await chrome.tab();
  const base='http://127.0.0.1:'+server.address().port;
  return {page,base,state};
}

test('staff visits verify on click and history, preserve view marks and never prefetch on intent',async t=>{
  const {page,base,state}=await fixture(t);
  await page.go(base+'/overview');
  assert.equal(await page.js('typeof activeSession'), 'function', String(page.errors));
  assert.equal(await page.js('activeSession()'),true);
  const started=await page.js('performance.timeOrigin');
  await page.js('document.querySelector("#player").focus()');
  await sleep(140);
  assert.deepEqual(state.calls,[]);
  assert.equal(await page.js('preloads'),0);
  await page.click('#player');
  assert(await page.until('draws===1 && location.pathname==="/player/14"',2500),String(page.errors));
  await page.click('#system');
  assert(await page.until('draws===2 && location.pathname==="/galaxy/2/72/8"'));
  await page.js('history.back()');
  assert(await page.until('draws===3 && location.pathname==="/player/14"'));
  await page.js('askPlanets()');
  assert.equal(state.calls.filter(c=>c.url===check).length,3);
  assert.equal(state.calls[0].url,check);
  assert.equal(state.calls.at(-1).extra,'proof');
  assert(state.calls.every(c=>c.mark==='ab1234' && c.method==='GET'));
  assert.equal(await page.js('performance.timeOrigin'),started);
  assert.equal(await page.js('document.querySelector(".staff-view-banner").textContent'),'Read only');
  state.active=false;
  await page.js('history.forward()');
  assert(await page.until('!!document.querySelector("#end")'));
  assert.equal(state.calls.at(-1).url,check);
  state.active=true;
  state.mismatch=true;
  await page.go(base+'/overview');
  await page.click('#player');
  assert(await page.until('!!document.querySelector("#end")'));
  assert.equal(state.calls.at(-1).url,check);
});

test('returning before a staff check resolves never draws the abandoned destination',async t=>{
  const {page,base,state}=await fixture(t);
  let release;
  state.hold=new Promise(resolve=>{release=resolve});
  t.after(release);
  await page.go(base+'/overview');
  await page.click('#system');
  assert(await page.until('location.pathname==="/galaxy/2/72/8"'));
  await page.js('history.back()');
  assert(await page.until('location.pathname==="/overview"'));
  release();
  await sleep(300);
  assert.equal(await page.js('document.querySelector("#content").textContent'),'/overview');
  assert.deepEqual(state.calls.map(call=>call.url),[check]);
  await page.click('#admin');
  assert(await page.until('!!document.querySelector("#outside")'));
});

test('ordinary sign-in carries no staff header, preserves the optional CAPTCHA consent flow',async t=>{
  const {page,base,state}=await fixture(t);
  await page.go(base+'/login');
  await page.js('beginLogin()');
  assert(await page.until('!!document.querySelector("form button")',2500),String(page.errors));
  assert.equal(await page.js('!!window.consent || !!document.querySelector("script[src]")'),false);
  assert.equal(state.calls.length,1);
  await page.click('form button');
  assert(await page.until('window.done===true',2500),String(page.errors));
  assert.equal(await page.js('window.consent'),'login');
  assert.equal(state.calls.length,2);
  assert(state.calls.every(c=>c.url===login && c.method==='POST' && !c.mark));
  assert.deepEqual(state.calls.at(-1).body,{username:'Fixture',challenge:{captcha:'test-response'}});
});
