import test from 'node:test';
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { browser } from './driver.mjs';

const read = file => readFileSync(new URL('../../crates/app-admin-web/'+file,import.meta.url),'utf8');
const game = read('src/client/configuration/game.js');
const common = read('src/client/configuration/common.js').split('  function choose(')[0];
const initial = {timeZone:'Europe/Lisbon',pauseGameplay:true,windows:[
  {days:[1,2,3,4,5], start:'12:00',end:'14:00'},
  {days:[6,7],start:'18:00',end:'02:00'}
]};

test('weekly hours opt in on access step and pass exact ISO days, time zone and paused overnight data through review',async t=>{
  const b=await browser();
  t.after(()=>b.close());
  const tab=await b.tab();
  const js=expr=>tab.js(expr);
  await tab.size(420,820);
  await js(`(()=>{
    const language='en-US', registerView=()=>{}, t=k=>texts[k]||k, texts=${read('locales/en-US/configuration.json')};
    const $=(s,r=document)=>r.querySelector(s), $$=(s,r=document)=>[...r.querySelectorAll(s)];
    const feedback=()=>{}, formatNumber=String, openDialog=d=>d.showModal(), escapeHtml=String,reasonField=()=>'<input id="edit-reason">',
      fieldError=(node,error)=>node.setAttribute('aria-invalid',String(!!error)),fieldProblem=el=>el.validationMessage;
    ${common}
    ${game}
    const opts=universeCreation([{shardId:'west',takesUniverses:true}],()=>{});
    window.read=()=>readFields(opts.fields,'edit');
    window.data=()=>opts.request(read()).body;
    openEditor(opts);
    $('#edit-name').value='Atlas';
    window.next=()=>$('[data-edit]').requestSubmit();
    window.q=$;
  })()`);
  assert.equal(await js('q("#edit-playHours").hidden'),true);
  await js('next(),next()');
  assert.equal(await js('q("#edit-playHours").hidden'),false);
  assert.equal(await js('data().playHours'),null);
  await tab.click('[data-limit-hours]');
  assert.equal(await js('read()'),null);
  assert.equal(await js('q("[data-pause-gameplay]").checked'),false);
  await tab.click('[data-add-window=lunch]');
  await tab.click('[data-day-group=week]');
  await tab.click('[data-add-window=evening]');
  await tab.click('.play-window:last-child [data-day-group=weekend]');
  await js('q("[data-zone]").value="Europe/Lisbon",q(".play-window:last-child [data-end]").value="18:00"');
  assert.equal(await js('read()'),null);
  await js('q(".play-window:last-child [data-end]").value="02:00"');
  await tab.click('[data-pause-gameplay]');
  assert.deepEqual(await js('data().playHours'),initial);
  await js('next()');
  assert.equal(await js('q("[data-review]").hidden'),false,JSON.stringify(tab.errors));
  assert.match(await js('q("[data-comparison]").textContent'),/Europe\/Lisbon.*12:00–14:00.*18:00–02:00.*\+1 day.*pauses/s);
  await tab.click('[data-back]');
  await tab.click('[data-add-window=custom]');
  assert.equal(await js('data().playHours.windows[2].end'),'24:00');
  await tab.click('.play-window:last-child [data-drop-window]');
  await tab.click('[data-limit-hours]');
  assert.equal(await js('data().playHours'),null);
  assert.deepEqual(tab.errors,[]);
});

test('world edit keeps shard, permissions of the parent editor and explicit null reset',()=>{
  const row = { id:5, name:'Test', playHours:initial, state:'online', shardId:'west' };
  const env = {
    FIELD_TYPES:{}, registerView(){},t:key=>key,formatNumber:String,language:'en-US',apiPrefix:'',
    fromUnits:String, formatDateTime:String, can:()=>false,canManagePlayerEvents:()=>false,
    changeSomething:opts=>opts, loadPanel:(_,load,show)=>show([row],9,()=>{}),
    wireActions:(target, actions)=>{target.actions=actions},shardOf:r=>r.shardId,
    section:(title,html,options)=>html+(options?.action||''),facts:()=>'',statusChip:String,
    tipWord:String,tipText:String,actButton:key=>'['+key+']',escapeHtml:String,showValue:String,readPlaces:()=>[]
  };
  const {showUniverses,playHoursProblem}=new Function(...Object.keys(env),game+';return {showUniverses,playHoursProblem}')(...Object.values(env));
  const root={};
  showUniverses(root,'5');
  const change=root.actions['play-hours']('5');
  assert.equal(change.shard,'west');
  assert.equal(change.command,true);
  assert.deepEqual(change.values.playHours,initial);
  assert.deepEqual(change.request({playHours:null}),{path:'/api/admin/universes/5',method:'PATCH',body:{change:'play_hours',playHours:null}});
  assert.equal(playHoursProblem(initial),'');
  for(const win of [{days:[],start:'00:00',end:'24:00'},{days:[1],start:'24:00',end:'10:00'},{days:[2],start:'09:45',end:'09:45'}]){
    assert.ok(playHoursProblem({...initial,windows:[win]}));
  }
  row.mergedInto=7;
  assert.equal(root.actions['play-hours']('5'),undefined);
});
