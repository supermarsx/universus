import { test } from 'node:test';
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { browser } from '../admin-configuration/driver.mjs';

const read = file => readFileSync(new URL('../../crates/app-web-frontend/' + file, import.meta.url), 'utf8');
const css = ['tokens','base','components','gameplay'].map(key => read('src/styles/' + key + '.css')).join('\n').replace(/@font-face\s*\{[^}]*\}/g,'');

test('expedition planner uses editable mobile fleets and discards stale estimates without dispatch', async t=>{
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
    const icon=()=>'', numeric=x=>Number(x)||0,formatNumber=String,formatDuration=String,statusChip=String;
    const simulatorImage=()=>'<span class="simulator-image"></span>',unitName=x=>t('gameplay.unit.'+x),RESOURCE_LABELS={metal:()=>'Metal',crystal:()=>'Crystal',deuterium:()=>'Deuterium'};
    const FLYING=['small_cargo','large_cargo','surveyor','espionage_probe'],place=p=>'['+p.galaxy+':'+p.system+':'+(p.position||1)+']';
    const camel=x=>x.replace(/_([a-z])/g,(_,c)=>c.toUpperCase()),presentUnits=Object.entries;
    const escapeHtml=x=>String(x).replaceAll('<','&lt;'),withButtonLock=(button,fn)=>fn();
    const feedback=(root,line)=>$('.form-feedback',root).textContent=line;
    window.calls=[];
    const send=(path,body)=>{
      calls.push({path,body});
      return new Promise(resolve=>window.reply=()=>resolve({
        weights:{nothing:30,metal:40,darkMatter:15,shipLoss:15},maxMetal:3400,maxDarkMatter:255,
        expectedMetal:980.5,expectedDarkMatter:19.2,metalLimit:5000,activeExpeditions:1,expeditionSlots:3,
        targetPosition:16,fuelRequired:20,cargoCapacity:3400,durationSeconds:120,arrivesAt:230,returnsAt:350,now:100,distance:250,
        losses:[{shipType:'large_cargo',lost:17}],surveyorBonus:true
      }));
    };
    ${read('src/client/gameplay/simulator_expedition.js')}
    window.preview=expeditionResult;
    const planets=[{name:'<img>',id:1,galaxy:2,system:32,ships:{small_cargo:5,solar_satellite:250}},
      {name:'Iona',id:2,galaxy:3,system:40,ships:{large_cargo:70,surveyor:1}}];
    document.body.innerHTML=expeditionPlanner(planets[0],planets,{});
    wireExpedition(document.body,planets[0],planets,{});
    window.change=(selector,value,event='input')=>{q(selector).value=value;q(selector).dispatchEvent(new Event(event,{bubbles:true}))};
  })()`);
  assert.equal(await js('q("[data-exp-ship=small_cargo]").value'),'5');
  assert.equal(await js('!!q("img,[data-exp-ship=solar_satellite]")'),false);
  const submit=()=>tab.click('#expedition-form [type=submit]');
  await tab.click('[data-exp-clear]');
  await submit();
  assert.equal(await js('calls.length'),0);
  await js('change("[name=origin]",2,"change")');
  await tab.click('[data-exp-mine]');
  await submit();
  assert.deepEqual(await js('calls[0]'),{path:'/api/fleet/expedition-calculator',body:{
    originPlanetId:'2',targetGalaxy:3,targetSystem:40,speedPercent:100,ships:[{shipType:'largeCargo',count:70},{shipType:'surveyor',count:1}]
  }});
  await js('(change("[name=speed]",50,"change"),reply())');
  assert.equal(await js('q("#expedition-result").textContent'),'');
  await js('change("[name=explore]",12)');
  await submit();
  assert.equal(await js('calls[1].body.holdSeconds'),43200);
  await js('reply()');
  assert.equal(await js('calls[1].body.speedPercent'),50);
  assert.match(await js('q("#expedition-result").textContent'),/40%.*980.5.*19.2.*Pathfinder.*−17/s);
  assert.match(await js('q("#expedition-result").textContent'),/\[3:40:16\].*130 after departure.*250 after departure/s);
  assert.equal(await js('q(".exp-odds meter").value'),40);
  assert.equal(await js('document.documentElement.scrollWidth <= document.documentElement.clientWidth'),true);
  await js('change("[data-exp-ship=surveyor]",0)');
  assert.equal(await js('q("#expedition-result").textContent'),'');
  await js(`q('#expedition-result').innerHTML=preview({
    weights:{metal:30,crystal:15,deuterium:10,nothing:19,darkMatter:5,shipLoss:5,pirates:6,aliens:4,ships:5,blackHole:1},
    hourlyBonus:2,holdBonus:24,classBonus:75,maxShips:5,expectedShips:0.15,salvage:['light_fighter','large_cargo'],
    maxMetal:800,maxCrystal:700,maxDeuterium:600,maxDarkMatter:255,
    expectedMetal:140,expectedCrystal:84,expectedDeuterium:51,expectedDarkMatter:6.4,
    metalLimit:1000,crystalLimit:700,deuteriumLimit:600,piratePercent:32,alienPercent:48,
    activeExpeditions:1,expeditionSlots:3,targetPosition:16,fuelRequired:20,cargoCapacity:800,
    arrivesAt:230,returnsAt:350,now:100,distance:250,losses:[]
  },calls[1].body)`);
  assert.equal(await js('document.querySelectorAll(".exp-odds meter").length'),10);
  assert.match(await js('q("#expedition-result").textContent'), /75%.*24%.*5 ships.*entire fleet.*1%/s);
  assert.match(await js('q(".exp-finds").textContent'),/Crystal700.*Deuterium600.*Crystal84.*Deuterium51/s);
  assert.match(await js('q("#expedition-result").textContent'),/Pirates copy 32%.*Aliens copy 48%.*light fighter/s);
  assert.equal(await js('document.documentElement.scrollWidth <= document.documentElement.clientWidth'),true);
  assert.deepEqual(tab.errors,[]);
});
