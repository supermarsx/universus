import { test } from 'node:test';
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { browser } from '../admin-configuration/driver.mjs';

const read = file => readFileSync(new URL('../../crates/app-web-frontend/' + file, import.meta.url), 'utf8');
const css = ['tokens','base','components','gameplay'].map(key => read('src/styles/' + key + '.css')).join('\n').replace(/@font-face\s*\{[^}]*\}/g,'');
const fleet = read('src/client/gameplay/fleet.js');

test('compare flights previews only, honors missions and stock, and handles partial or stale results',async t=>{
  const b = await browser();
  t.after(()=>b.close());
  const tab = await b.tab();
  await tab.size(320,780);
  const js = expr=>tab.js(expr);
  await js(`(()=>{
    document.head.appendChild(document.createElement('style')).textContent = ${JSON.stringify(css)};
    const $=window.q=(s,r=document)=>r.querySelector(s), $$=(s,r=document)=>Array.from(r.querySelectorAll(s));
    const words = ${read('locales/en-US/gameplay.json')};
    const t=(key,values={})=>(words[key]?.other||words[key]||key).replace(/\\{(\\w+)\\}/g,(_,name)=>values[name]);
    const icon=()=>'', numeric=x=>Number(x)||0,formatNumber=String,formatDuration=String;
    const simulatorImage=()=>'<span class="simulator-image"></span>',unitName=x=>t('gameplay.unit.'+x);
    const RESOURCE_LABELS={metal:()=>'Metal',crystal:()=>'Crystal',deuterium:()=>'Deuterium'};
    const FLYING=['small_cargo','large_cargo','salvager','espionage_probe'],place=p=>'['+p.galaxy+':'+p.system+':1]';
    const camel=x=>x.replace(/_([a-z])/g,(_,c)=>c.toUpperCase()),presentUnits=Object.entries;
    const escapeHtml=x=>String(x).replaceAll('<','&lt;'),withButtonLock=(button,fn)=>fn();
    const feedback=(root,line)=>$('.form-feedback',root).textContent=line;
    const named=t,missionName=k=>t('gameplay.mission.'+k),sum=o=>Object.values(o).reduce((total,n)=>total+n,0),jsonBody=JSON.stringify;
    window.calls=[];window.replies=[];
    const captureApi=(path,options)=>{
      const body=JSON.parse(options.body);
      calls.push({path,method:options.method,body});
      return new Promise(resolve=>replies.push(()=>resolve(body.speedPercent===100?{ok:false,error:'<img>fuel'}:
        {ok:true,value:{now:500,arrivesAt:760,returnsAt:body.mission==='deploy'?null:1020,distance:36,fuelRequired:200,freeCargo:50,cargoCapacity:80}})));
    };
    ${fleet.slice(fleet.indexOf('  const MISSIONS'),fleet.indexOf('  const fleetStatus'))}
    ${read('src/client/gameplay/simulator_flight.js')}
    const planets=[{name:'Home',id:1,galaxy:2,system:32,position:1,ships:{small_cargo:5,solar_satellite:250}},
      {name:'Iona',id:2,galaxy:3,system:40,position:4,ships:{large_cargo:70,salvager:1}}];
    const amountOf = v=>String(v.amount), openDialog = dialog=>dialog.showModal();
    ${read('src/client/social/market.js').slice(read('src/client/social/market.js').indexOf('  function tradePlanner('),read('src/client/social/market.js').indexOf('  function openAccept('))}
    window.previewTrade=()=>{
      document.body.replaceChildren();
      tradePlanner({place:{galaxy:5,system:8,position:9},seller:{username:'X'},wanted:{resource:'crystal',amount:750}},
        planets,planets[0],{small_cargo:2},(from,ships)=>window.copied=[from.id,ships]);
    };
    flightPlanner(document.body,planets[0],planets);
    window.change=(name,value)=>{const field=q('[name="'+name+'"]');field.value=value;
      field.dispatchEvent(new Event('input',{bubbles:true}));field.dispatchEvent(new Event('change',{bubbles:true}))};
    window.reply=()=>replies.splice(0).forEach(send=>send());
  })()`);
  const submit=()=>tab.click('#compare-flight [type=submit]');
  await js('(change("own",2),change("metal",20))');
  await tab.click('[data-compare-all]');
  await submit();
  assert.deepEqual(await js('calls.map(r=>r.body.speedPercent)'),[50,80,100]);
  assert.deepEqual(await js('calls[0]'),{path:'/api/fleet/preview',method:'POST',body:{
    sourceKind:'planet',originPlanetId:'1',targetGalaxy:3,targetSystem:40,targetPosition:4,targetKind:'planet',mission:'transport',
    cargo:{metal:20,crystal:0,deuterium:0},holdSeconds:0,speedPercent:50,ships:[{shipType:'smallCargo',count:5}]
  }});
  await js('(change("mission","deploy"),reply())');
  assert.equal(await js('!!q(".flight-comparison")'),false);
  await submit();
  await js('reply()');
  assert.match(await js('q(".flight-comparison").textContent'),/50%.*260 after departure.*Stays there.*80%.*100%.*fuel/s);
  assert.equal(await js('!!q("img")'),false);
  assert.equal(await js('document.documentElement.scrollWidth <= document.documentElement.clientWidth'),true);
  await js('change("mission","espionage")');
  await submit();
  assert.equal(await js('calls.length'),6);
  assert.match(await js('q(".form-feedback").textContent'),/Espionage probe/i);
  await js('(change("origin",2),change("mission","harvest"),change("position",9))');
  await tab.click('[data-compare-all]');
  await submit();
  await js('reply()');
  assert.equal(await js('calls[6].body.targetKind'),'debris');
  assert.equal(await js('calls[6].body.originPlanetId'),'2');
  assert.equal(await js('calls[6].body.cargo.metal'),0);
  assert.equal(await js('calls.every(call=>call.path==="/api/fleet/preview"&&!call.body.commandId)'),true);
  await js('previewTrade()');
  assert.equal(await js("q('#compare-small_cargo').value"),'2');
  await js("change('origin',2)");
  assert.equal(await js("q('#compare-salvager')"),null);
  await tab.click('[data-compare-all]');
  await submit();
  await js('reply()');
  assert.deepEqual(await js('calls.at(-1).body'),{
    sourceKind:'planet',originPlanetId:'2',mission:'transport',targetKind:'planet',
    targetGalaxy:5,targetSystem:8,targetPosition:9,ships:[{shipType:'largeCargo',count:70}],
    cargo:{metal:0,crystal:750,deuterium:0},holdSeconds:0,speedPercent:100
  });
  await tab.click('#compare-flight > button.secondary');
  assert.deepEqual(await js('copied'),[2,{large_cargo:70}]);
  assert.ok(await js('calls.every(call=>call.path==="/api/fleet/preview")'));
  assert.deepEqual(tab.errors,[]);
});
