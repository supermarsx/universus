import { test } from 'node:test';
import { readFileSync } from 'node:fs';
import { createServer } from 'node:http';
import assert from 'node:assert/strict';
import { browser } from '../admin-configuration/driver.mjs';
import { withFonts } from '../browser-fonts.mjs';

const read = f => readFileSync(new URL('../../crates/app-web-frontend/' + f, import.meta.url), 'utf8');
const css = withFonts(['tokens','base','components','gameplay','shell','social'].map(n => read('src/styles/' + n + '.css')).join('\n'));
const auth = read('src/client/auth.js');
const rules = auth.slice(auth.indexOf('  function registrationRules('),auth.indexOf('  // Use only the same public projection'));

test('lobby handles ordinary and seasonal entry, account preferences, staff restrictions and safe fallback', async t => {
  const server = createServer((_,response) => {
    response.setHeader('content-type','text/html');
    response.end('<!doctype html><meta name="viewport" content="width=device-width, initial-scale=1"><main></main>');
  });
  await new Promise(resolve => server.listen(0,'127.0.0.1',resolve));
  t.after(() => server.close());
  const b = await browser();
  t.after(() => b.close());
  const tab = await b.tab();
  await tab.go('http://127.0.0.1:' + server.address().port + '/lobby');
  await tab.js(`(() => {
    document.head.appendChild(document.createElement('style')).textContent = ${JSON.stringify(css)};
    const $ = (key,r=document) => r.querySelector(key), $$=(key,r=document) => [...r.querySelectorAll(key)];
    const query=()=>new URLSearchParams(location.search);
    const icon=()=>'<i class="icon"></i>',escapeHtml=x=>String(x).replaceAll('<','&lt;').replaceAll('>','&gt;');
    let language,words;
    const t=(k,values={})=>words[k].replace(/\\{(\\w+)\\}/g,(_,name)=>values[name]);
    const statusChip=(s)=>'<span class="status-chip">'+escapeHtml(s)+'</span>';
    const formatDateTime=n=>new Date(n).toISOString(), formatNumber=String;
    const meta=()=>window.staff,finish=()=>{},failure=(_,error)=>{throw error;};
    const feedback=(area,text)=>$('.form-feedback',area).textContent=text;
    const withButtonLock=(_,job)=>job(),withIdentity=(job,back)=>{window.proof=back;return job();};
    const confirmAction=async()=>window.consent,leaveSession=to=>window.out=to;
    const base={speed:2,registrationOpen:true,playerCount:2,state:'online',season:null,seasonId:0,createdAt:1700102400,paidBoosts:'none',rules:{'fleet.speed_multiplier':6,
        'resources.production_multiplier':3,'buildings.time_multiplier':0.5,'research.time_multiplier':1.25,
        'combat.debris_field_percentage':0.3,'fleet.acs_enabled':true,'combat.noob_protection_enabled':false}};
    window.info={eligible:true,terms:{version:'v3',minimumAge:17},preferredUniverseId:null,worlds:[
      {...base,universeId:1,name:'Lyra',joined:true,home:true,current:true,username:'Elara',progress:{moons:2,planets:7,points:190508}},
      {...base,universeId:2,name:'Nova',description:'<img> '+ 'Z'.repeat(43),canJoin:true,invitationOnly:true,approvalRequired:true},
      {...base,universeId:3,name:'Helix',canJoin:true,preregistration:true,launchAt:1840300000,
        seasonId:7,season:{name:'Aurora',startsAtUnix:1840300000,endsAtUnix:1846300000,price:200}},
      {...base,universeId:4,name:'Orion',joined:true,canEnter:true,username:'Vela',
        playHours:{timeZone:'UTC',windows:[{days:[1,2],start:'12:00',end:'14:00'}]}}
    ]};
    window.calls=[];window.reads=0;
    const api=async path=>{if(path!=='/api/lobby') throw Error(path); reads++; return info;};
    const send=async(path,body)=>{
      calls.push([path,body]);
      if(window.fail) throw new Error('Rejected');
      if(path.endsWith('/preference')) return {preferredUniverseId:info.preferredUniverseId=body.universeId};
      if(path.endsWith('/join')) Object.assign(info.worlds[body.universeId-1],{joined:true,canJoin:false,review:'pending',username:body.username});
      return {};
    };
    ${rules}
    ${read('src/client/social/season_worlds.js')}
    ${read('src/client/social/lobby.js')}
    window.draw=async(lang,dict)=>{
      if(lang){language=lang;words=dict;}
      await loadLobby($('main'));
    };
    window.act=(selector)=>$(selector).click();
    window.visible=()=>$$('.lobby-world').filter(c=>c.offsetWidth).map(c=>c.dataset.world);
    window.find=(q,v)=>{$('[data-find]').value=q;$('[data-filter]').value=v;$('[data-filter]').dispatchEvent(new Event('change'));};
    window.join=(world,consent)=>{
      const f=$('[data-world="'+world+'"] form');
      f.closest('details').open=true;
      f.elements.username.value='Pilot';
      if (f.elements.invitation) f.elements.invitation.value=' PRE ';
      f.elements.accept.checked=f.elements.age.checked=consent;
      f.requestSubmit();
    };
  })()`);
  for (const [width,lang] of [[320,'de-DE'],[360,'fr-FR'],[390,'pt-PT'],[650,'es-ES'],[880,'it-IT'],[1240,'en-US']]) {
    const labels=Object.assign({},...['shell','public','social','prizes','gameplay'].map(area=>JSON.parse(read('locales/'+lang+'/'+area+'.json'))));
    await tab.size(width,840,width<500);
    await tab.js('draw('+JSON.stringify(lang)+','+JSON.stringify(labels)+')');
    await tab.js('document.fonts.ready.then(()=>true)');
    assert.deepEqual(await tab.js('visible()'),['1','4','3','2']);
    assert.equal(await tab.js('document.images.length'),0);
    assert.equal(await tab.js('document.querySelectorAll(".lobby-progress").length'),1);
    assert.equal(await tab.js('document.querySelectorAll(".lobby-world:first-of-type .lobby-metrics dd").length'),12);
    assert.ok(await tab.js('document.querySelector(".lobby-progress").textContent.includes("190508")'));
    assert.ok(await tab.js('document.querySelectorAll(".lobby-highlights")[1].textContent.includes("12:00–14:00 UTC")'));
    assert.equal(await tab.js('getComputedStyle(document.querySelector(".lobby-world")).borderInlineStartWidth'), '1px');
    await tab.js(`document.querySelectorAll('details').forEach(el=>el.open=true)`);
    assert.ok(await tab.until('!!document.querySelector("[data-rules] dl")'));
    assert.ok(await tab.js('document.documentElement.scrollWidth <= document.documentElement.clientWidth'),lang);
    assert.ok(await tab.js('document.querySelector("[data-rules]").textContent.includes("6×")'));
  }
  await tab.js('draw()');
  await tab.js(`act('[data-world="1"] [data-rules-toggle]')`);
  assert.ok(await tab.until('!!document.querySelector("[data-rules] dl")'));
  await tab.js(`act('[data-world="2"] [data-signup]')`);
  assert.ok(await tab.js('document.activeElement.name === "username" && document.activeElement.offsetWidth > 0'));
  await tab.js('find("vela","joined")');
  assert.deepEqual(await tab.js('visible()'),['4']);
  await tab.js('find("","season")');
  assert.deepEqual(await tab.js('visible()'),['3']);
  await tab.js('find("","all"),join(2,false)');
  assert.equal(await tab.js('calls.length'),0);
  await tab.js('join(2,true)');
  assert.deepEqual(await tab.js('calls[0]'),['/api/lobby/join',{universeId:2,seasonId:0,username:'Pilot',invitationToken:'PRE',
    terms:{acceptTerms:true,confirmAge:true,termsVersion:'v3',minimumAge:17}}]);
  assert.equal(await tab.js('proof'),'/lobby');
  assert.ok(await tab.until('document.body.innerText.includes("Awaiting approval")'));
  await tab.js('join(3,true)');
  assert.equal(await tab.js('calls[1][1].seasonId'),7);
  const click=selector=>tab.js('act('+JSON.stringify(selector)+')');
  await click('[data-world="4"] [data-play]');
  assert.equal(await tab.js('calls.length'),2);
  const prefer = id => tab.js(`(() => {
    const menu=document.querySelector('[data-prefer]');
    menu.value=${JSON.stringify(id)};
    menu.dispatchEvent(new Event('change'));
  })()`);
  await prefer('4');
  assert.deepEqual(await tab.js('calls.at(-1)'),['/api/lobby/preference',{universeId:4}]);
  await tab.js('window.fail=true, history.replaceState(null,"","/lobby?auto=1"),draw()');
  assert.equal(await tab.js('location.search'),'');
  assert.equal(await tab.js('window.out || ""'),'');
  assert.ok(await tab.js('document.body.innerText.includes("preferred universe is unavailable")'));
  await tab.js('draw()');
  assert.equal(await tab.js('calls.length'),4);
  await tab.js('window.fail=false, history.replaceState(null,"","/lobby?auto=1"),draw()');
  assert.deepEqual(await tab.js('calls.at(-1)'),['/api/lobby/enter',{universeId:4}]);
  assert.equal(await tab.js('window.out'),'/overview');
  await tab.js('window.out="",info.eligible=false,info.isSeasonPlayer=true,info.worlds[0].current=false,info.worlds[0].canEnter=true,info.worlds[3].current=true,draw()');
  await prefer('');
  assert.deepEqual(await tab.js('calls.at(-1)'),['/api/lobby/preference',{universeId:null}]);
  await tab.js('window.consent=true');
  await click('[data-world="1"] [data-play]');
  assert.deepEqual(await tab.js('calls.at(-1)'),['/api/lobby/enter',{universeId:1}]);
  assert.equal(await tab.js('window.out'),'/overview');
  await tab.js('window.fail=true');
  await prefer('4');
  assert.ok(await tab.js('document.querySelector("[data-prefer]").value === "" && document.body.innerText.includes("Rejected")'));
  await tab.js('info.worlds=[info.worlds[3]],window.fail=false,draw()');
  assert.ok(await tab.js('["[data-find]","[data-filter]","[data-prefer]"].every(k => !document.querySelector(k).offsetWidth)'));
  assert.ok(await tab.js('document.querySelector(".lobby-entry a").offsetWidth > 0'));
  const before=await tab.js('reads');
  await tab.js('window.staff=true, draw()');
  assert.equal(await tab.js('reads'),before);
  assert.deepEqual(await tab.js('visible()'),[]);
  assert.deepEqual(tab.errors,[]);
});
