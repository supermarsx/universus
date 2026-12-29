// Chrome fixture for the actual search, table, selection and confirmation code.
// No admin service, accounts or real moderation commands.
import { withFonts } from '../browser-fonts.mjs';
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { browser } from './driver.mjs';

const read = file => readFileSync(new URL('../../crates/app-admin-web/' + file, import.meta.url), 'utf8');
const common = read('src/client/people/common.js');
const playerDetail = read('src/client/people/player.js');
const components = read('../app-web-frontend/src/client/components.js');
const css = withFonts(['tokens', 'base', 'components'].map(file => read('../app-web-frontend/src/styles/' + file + '.css'))
  .concat(read('src/styles/admin.css'), read('src/styles/players.css')).join('\n'));
const chrome = await browser();
try {
  const tab = await chrome.tab();
  await tab.js(`document.head.innerHTML='<meta name="viewport" content="width=device-width, initial-scale=1">'`);
  await tab.size(360, 800);
  await tab.js(`(async () => {
    document.body.className='admin'; document.body.innerHTML='<main></main>';
    const style=document.createElement('style'); style.textContent=${JSON.stringify(css)}; document.head.append(style);
    const $=(key,r=document)=>r.querySelector(key), $$=(key,r=document)=>Array.from(r.querySelectorAll(key));
    const escapeHtml=value=>String(value).replaceAll('&','&amp;').replaceAll('<','&lt;').replaceAll('>','&gt;').replaceAll('"','&quot;');
    const words=${read('locales/en-US/people.json')};
    const t=(key,args={})=>String(words[key]?.other || words[key] || key).replace('{count}',args.count).replace('{name}',args.name);
    const staffAddress = () => new URL(location.href);
    const apiPrefix='', numeric=Number, formatNumber=String, formatDateTime=String, jsonBody=JSON.stringify;
    const can=role=>window.rights.includes(role);
    window.rights=['user:read','user:warn','user:personal'];
    const rows=[{id:7,shardId:'north',username:'<img>',universeId:1,leaderboardRank:3,totalScore:22,canViewGame:true},
      {id:7,shardId:'south',username:'A'.repeat(50),universeId:2,totalScore:42}];
    const listed=r=>({ rows:r }), loading=()=>{}, finish=()=>{}, missingShards=()=>'', failure=(_,e)=>{throw e;};
    const registerView=()=>{}, withButtonLock=(_,f)=>f(), notify=e=>{throw Error(e.text)}, done=()=>{};
    const shardOf=({shardId})=>({shardId});
    window.calls=[];
    const staffApi=async(path,o)=>{
      if(path==='/api/admin/places') return {universes:[{id:1,name:'First',shardId:'north'},{id:2,name:'Second',shardId:'south'}]};
      if(!o.body){
        window.last=path;
        if(!window.large) return rows;
        const params=new URL(path,location.origin==='null'?'http://fixture':location.origin).searchParams;
        const desc=params.get('direction')==='desc';
        const start=Number(params.get('afterId')||(desc?100001:0));
        return Array.from({length:Number(params.get('limit'))},(_,i)=>{
          const id=start+(i+1)*(desc?-1:1);
          return {id,username:'pilot'+id,isBot:id%2===0,universeId:1,totalScore:id,sortKey:String(id)};
        }).filter(row=>row.id>0&&row.id<=100000);
      }
      const body=JSON.parse(o.body); calls.push([o.headers.shardId,body.userIds,body.confirmedCount??null]);
      return {count:1,results:[{userId:7,done:true}]};
    };
    const act=async({target,send})=>{window.review=target; return send({reason:'test',commandId:'fixture'});};
    const confirmAction=async()=>true;
    ${components.slice(components.indexOf('function dataTable('),components.indexOf('  // Give fast views'))}
    ${common.slice(common.indexOf('const DAY ='),common.indexOf('  function act('))}
    ${common.slice(common.indexOf('function wireActions('),common.indexOf('  /** Tabs.'))}
    ${read('src/client/people/gifts.js')}
    ${read('src/client/people/players.js')}
    ${components.split('\n').find(line => line.includes('const statusChip ='))}
    ${playerDetail.slice(playerDetail.indexOf('  function playerActions'), playerDetail.indexOf('  function personalOf'))}
    window.summary = row => { $('main').innerHTML = playerActions(row) + playerChecks(row); };
    window.draw=()=>showPlayers($('main'));
    await draw();
  })()`);
  const fits = 'document.documentElement.scrollWidth <= innerWidth';
  assert(await tab.js(fits));
  await tab.js('new Promise(resolve=>requestAnimationFrame(()=>requestAnimationFrame(()=>resolve(true))))');
  assert.match(await tab.js('document.querySelector("[data-sort=leaderboard]").textContent'), /Leaderboard/);
  assert.equal(await tab.js('document.querySelector("tbody tr td:nth-child(2)").textContent.trim()'), '#3');
  await tab.click('[data-pick]');
  assert(await tab.js('document.querySelector("[data-select-page]").indeterminate'));
  await tab.click('[data-select-page]');
  assert(await tab.js('document.querySelectorAll("[data-pick]:checked").length===2 && !document.querySelector("[data-act=block]")'));
  assert(await tab.js(fits));
  await tab.click('[data-act=warn]');
  assert(await tab.until('calls.length===4'));
  assert.deepEqual(await tab.js('calls'), [['north',[7],null],['south',[7],null],['north',[7],1],['south',[7],1]]);
  assert(await tab.js('review.includes("&lt;img&gt;") && !review.includes("<img>")'));
  await tab.set('[name=search]', 'Ada');
  await tab.click('[type=submit]');
  assert(await tab.js('last.includes("search=Ada") && !location.search'));
  await tab.click('[data-clear-search]');
  assert(await tab.js('!last.includes("search=") && document.activeElement.name==="search"'));
  await tab.js('(rights=["user:read"], draw())');
  assert(await tab.js('!document.querySelector("[data-select-page],[data-pick],[name=email],[name=inactivity]")'));
  for (const width of [320, 680, 1024, 1440]) {
    await tab.size(width, 800, width < 680);
    assert(await tab.js(fits), String(width));
  }
  await tab.js('window.large=true,rights=["user:read","user:warn"],draw()');
  assert.equal(await tab.js('document.querySelectorAll("tbody tr").length'),50);
  await tab.click('[data-sort=leaderboard]');
  assert(await tab.until('document.querySelector("[data-pick]")?.dataset.pick==="100000"'));
  await tab.click('[data-pick]');
  const scroll = dest => tab.js(`(()=>{const p=document.querySelector('.player-window');p.scrollTop=${dest};return true})()`);
  for (let i=1;i<=5;i++) {
    await scroll('p.scrollHeight');
    assert(await tab.until(`document.querySelector('tbody:last-child tr:last-child [data-pick]')?.dataset.pick==='${100001-50*(i+1)}'`));
    assert(await tab.js('document.querySelectorAll("tbody tr").length<=150'));
  }
  for (const id of [99900,99950,100000]) {
    await scroll('0');
    assert(await tab.until(`document.querySelector('[data-pick]')?.dataset.pick==='${id}'`));
  }
  assert(await tab.js('document.querySelector("[data-pick]").checked'));
  await tab.click('[data-sort=score]');
  assert(await tab.until('last.includes("sort=score") && last.includes("direction=asc")'));
  await tab.set('[name=bot]','true');
  await tab.click('[type=submit]');
  assert(await tab.until('last.includes("bot=true")&&!document.querySelector("[data-pick]:checked")'));
  await tab.size(360, 800, true);
  await tab.set('[data-column]', 'registered');
  assert(await tab.until('last.includes("sort=registered")'));
  const touch = await tab.js(`(()=>{const el=document.querySelector('[data-direction]');el.scrollIntoView({block:'center'});const r=el.getBoundingClientRect();return {x:r.x+r.width/2,y:r.y+r.height/2}})()`);
  await tab.cdp('Input.dispatchTouchEvent', {type:'touchStart',touchPoints:[touch]});
  await tab.cdp('Input.dispatchTouchEvent', {type:'touchEnd',touchPoints:[]});
  assert(await tab.until('last.includes("sort=registered")&&last.includes("direction=desc")'));
  await tab.js('window.large=false,rights=["user:read"]');
  await tab.js('summary({})');
  assert(await tab.js('!document.querySelector(".player-actions, .player-checks")'));
  await tab.js(`rights=['user:warn','user:ban','user:personal'], summary({
    canVerifyEmail:true, canViewGame:true, personal:{email:'hidden@example.test', emailVerified:false,
      verification:{phoneVerified:true,phoneAtUnix:1700000000,authenticatorAtUnix:1700000001,passkeys:2,lastPasskeyAtUnix:1700000002}}
  })`);
  assert(await tab.js('document.querySelectorAll(".player-checks time").length === 3'));
  assert(await tab.js('!!document.querySelector("[data-act=verify-email]") && !document.querySelector("[data-act=gift]")'));
  assert(await tab.js('!document.body.innerText.includes("hidden@example.test")'));
  for (const width of [320, 680, 1440]) {
    await tab.size(width, 800, width < 680);
    assert(await tab.js(fits), String(width));
  }
  assert.deepEqual(tab.errors, []);
  console.log('Player filters, role gating, same-ID shard isolation, confirmation and responsive widths passed');
} finally { await chrome.close(); }
