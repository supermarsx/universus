import {test} from 'node:test';
import assert from 'node:assert/strict';
import {readFileSync} from 'node:fs';
import {browser} from '../admin-configuration/driver.mjs';

const read = file=>readFileSync(new URL('../../crates/app-web-frontend/'+file,import.meta.url),'utf8');
const clip = (file,start,end) => {
  const script=read('src/client/'+file+'.js');
  return script.slice(script.indexOf(start),script.indexOf(end,script.indexOf(start)));
};
test('merchant requires a fitting quote and explicit confirmation before one irreversible order', async t=>{
  const b=await browser();
  t.after(()=>b.close());
  const tab=await b.tab();
  await tab.size(375,780,true);
  const js=expr=>tab.js(expr);
  await js(`(()=>{
    const $=window.q=(s,r=document)=>r.querySelector(s),texts=${read('locales/en-US/gameplay.json')};
    const t=(key,values={})=>Object.entries(values).reduce((s,[k,v])=>s.replace('{'+k+'}',v),texts[key]||key);
    const id=String,meta=()=>window.staff,escapeHtml=String,formatNumber=String,unitName=String,place=()=>'[1:1:1]';
    const planet={id:'8',name:'Talos'},stock=[['solar_satellite',3],['cruiser',1]];
    window.calls=[];window.output=[];
    const send=async(path,body)=>{calls.push({path,body});return {percent:35,owned:3,refund:{metal:0,crystal:1400,deuterium:350},fits:window.fits}};
    const amountsText=refund=>Object.values(refund).join(' + '),feedback=(root,line)=>$('.form-feedback',root).textContent=line,
      notify=msg=>output.push(msg.text),shell={refresh(){output.push('refresh')}};
    ${clip('gameplay/fleet','  const commands =','  /** Which way')}
    ${clip('components','  function openDialog','  const NOTICE_ICONS')}
    ${clip('core','  async function withButtonLock','  /**')}
    ${clip('gameplay/shipyard','  function scrapPanel','  async function loadUnits')}
    const root=document.body;
    root._orderSite=planet.id;
    root.innerHTML=scrapPanel(planet,stock,35);
    wireScrap(root,planet,new Map(stock),()=>output.push('reload'));
  })()`);
  assert.equal(await js('q("#scrap-count").max'),'3');
  await js('q("#scrap-count").value=2, q("form").requestSubmit()');
  assert.equal(await js('q("dialog")===null'),true);
  assert.match(await js('q(".form-feedback").textContent'),/room for 1400 \+ 350/);
  await js('window.fits=true, q("form").requestSubmit()');
  assert.match(await js('q("dialog").textContent'),/Talos.*1400 \+ 350.*35%/);
  await js('q("[data-close]").click()');
  await js('new Promise(resolve=>requestAnimationFrame(()=>requestAnimationFrame(()=>resolve(true))))');
  assert.equal(await js('calls.length'),2);
  await js('q("form").requestSubmit()');
  await js('q("[data-confirm]").click()');
  await js('new Promise(resolve=>requestAnimationFrame(()=>requestAnimationFrame(()=>resolve(true))))');
  const calls=await js('calls');
  assert.equal(calls.length,4);
  assert.deepEqual(calls[2],{path:'/api/planets/8/scrap/quote',body:{unit:'solar_satellite',quantity:2}});
  const {commandId,...body}=calls[3].body;
  assert.match(commandId,/^[0-9a-f]{32}$/);
  assert.equal(calls[3].path,'/api/planets/8/scrap');
  assert.deepEqual(body,{unit:'solar_satellite',quantity:2,percent:35,expectedOwned:3});
  assert.deepEqual(await js('output.slice(-2)'),['refresh','reload']);
});
