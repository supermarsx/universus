// Capture only the throwaway stack created by tests/admin-configuration/stack.rs.
import {prepare} from './world.mjs';
import {browser,GAME,sleep} from '../admin-configuration/driver.mjs';
import {mkdirSync,writeFileSync} from 'node:fs';
import {join,resolve} from 'node:path';
const out=resolve(process.env.DEMO_RAW||'target/demo-raw');
mkdirSync(out,{recursive:true});
const world=await prepare();
console.log('Seeded demo');
async function capture(role) {
  const b=await browser();
  try {
    const page=await b.tab();
    await page.size(1440,950);
    if(role==='admin')await page.cdp('Page.addScriptToEvaluateOnNewDocument',{source:'window.WebSocket=undefined;'});
    const base=await world[role](page)||GAME;
    const {origin,pathname}=new URL(base);
    const prefix=pathname.replace(/\/$/,'');
    const start=role==='player'?'/overview':prefix;
    const data={capturedAt:Date.now(),pages:{},responses:{},files:[],origin,prefix};
    const save=()=>writeFileSync(join(out,role+'.json'),JSON.stringify(data));
    await page.cdp('Page.addScriptToEvaluateOnNewDocument',{source:`{
      const get=window.fetch;
      window.sample={};
      window.fetch=async (...args)=>{
        const res=await get(...args);
        const url=new URL(res.url);
        if(url.origin===location.origin && (args[1]?.method||'GET')==='GET' && res.ok && res.headers.get('content-type')?.includes('json')){
          sample[url.pathname+url.search]=await res.clone().json();
        }
        return res;
      };
    }`});
    const pending=new Set([start]);
    const add=path=>{
      if(!path?.startsWith(prefix+'/')||path.startsWith('//')||path.includes('logout')||path.includes('sign-out'))return;
      pending.add(path);
    };
    for(const path of pending){
      if(pending.size>150)throw Error('Unexpected route count');
      await page.go(origin+path);
      await sleep(220);
      const current=await page.js("location.pathname");
      if(current.endsWith('/login'))throw Error('Fixture login expired');
      const html=await page.js("fetch(location.href).then(r=>r.text())");
      if(!html.includes('<main'))throw Error('Unexpected page '+path.replace(prefix,''));
      data.pages[path]=html;
      if(path===start||path.endsWith('/account/settings')||path.endsWith('/alliance')){
        const links=await page.js("[...document.querySelectorAll('.rail a,.settings-tabs a,.tab-bar a')].map(a=>a.getAttribute('href'))");
        for(const link of links)add(link);
        if(role==='player')for(const p of await page.js('Object.keys(globalThis.universusPages||{})'))add(p);
        if(role==='admin')add(prefix+'/security');
      }
      if(role==='player'){
        const first=await page.js("new DOMParser().parseFromString("+JSON.stringify(html)+",'text/html').querySelector('#first-answers')?.content.textContent");
        for(const [key,value] of Object.entries(JSON.parse(first||'{}')))data.responses['/game-api'+key]=JSON.parse(value);
      }
      if(path===start){
        if(role==='player'){
          const links=await page.js("fetch('/help').then(r=>r.text()).then(s=>[...new DOMParser().parseFromString(s,'text/html').links].map(a=>a.getAttribute('href')))");
          for(const link of [...links,'/help','/impressum','/terms','/returns','/privacy-policy']){
            if(!/^\/(?:help(?:\/[a-z0-9_-]+)?|impressum|terms|returns|privacy-policy)$/.test(link)||data.pages[link])continue;
            const doc=await page.js('fetch('+JSON.stringify(link)+').then(r=>r.ok?r.text():null)');
            if(doc)data.pages[link]=doc;
          }
        }
        const extra=role==='admin'?['/api/admin/users','/api/admin/settings','/api/admin/universes','/api/admin/places',...Array.from({length:9},(_,i)=>'/api/admin/users/'+(i+1))]:['/api/planets','/api/users/me','/api/achievements/check-in'];
        if(role==='admin'){
          const more=['settings/history','events?universeId=1','payments/reconciliation','grants','promotions','ads/counts','ads/consent','communications/sms','mcp/policy/versions','mcp/calls','anticheat/trials','permissions','sign-in-providers','users/4/gifts','settings?universeId=1','universes/1/registrations'];
          extra.push(...more.map(path=>'/api/admin/'+path),'/api/universe/1/merge');
        }else{
          extra.push('/api/funding','/api/account/language','/api/player-blocks','/api/messages?box=sent&limit=30');
          extra.push('/api/themes/current','/api/themes/user/preferences',
            '/api/notifications?paged=true&limit=30','/api/notifications?paged=true&limit=30&archived=true');
          for(const board of ['players','alliances'])for(const kind of ['total','economy','military','research'])extra.push('/api/leaderboard/'+board+'?category='+kind+'&page=1');
          for(let i=1;i<=8;i++)extra.push('/api/users/'+i+'/profile?intel=true','/api/shop-enhanced/worn?players='+i);
          const items=key=>data.responses['/game-api/api/'+key]?.data||[];
          for(const p of items('planets')){
            for(const suffix of ['buildings','build-queue','energy','production-settings','space-dock'])extra.push('/api/planets/'+p.id+'/'+suffix);
            extra.push('/api/shipyard/'+p.id+'/queue','/api/shipyard/'+p.id+'/build-options?locked=true','/api/research/tech-tree?planetId='+p.id,'/api/galaxy/'+p.galaxy+'/'+p.system);
          }
          for(const moon of items('moons'))for(const suffix of ['buildings','build-queue','units','unit-queue','phalanx/scans'])extra.push('/api/moons/'+moon.id+'/'+suffix);
          const channels=await page.js("fetch('/game-api/api/chat/channels').then(r=>r.json()).then(b=>b.data)");
          for(const c of channels)extra.push('/api/chat/channels/'+c.id+'/lines?limit=50');
        }
        for(let i=0;i<extra.length;i+=4){
          const urls=extra.slice(i,i+4).map(key=>(prefix||'/game-api')+key);
          await page.js('Promise.all('+JSON.stringify(urls)+'.map(u=>fetch(u).then(r=>r.status)))');
        }
      }
      Object.assign(data.responses,await page.js('sample'));
      console.log(role,path.slice(prefix.length),pending.size,Object.keys(data.responses).length);
      save();
    }
    data.files=[...new Set(page.requests.map(r=>new URL(r.url)).filter(u=>u.origin===origin&&/^\/(?:static|assets)\//.test(u.pathname.slice(prefix.length))).map(u=>u.pathname))];
    save();
  }finally{await b.close()}
}
await Promise.all(['player','admin'].map(capture));
console.log('Captured game and staff pages');
