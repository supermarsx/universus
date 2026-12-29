import test from 'node:test';
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { browser } from './driver.mjs';

const read = file => readFileSync(new URL('../../crates/app-admin-web/' + file, import.meta.url), 'utf8');
const game = read('src/client/configuration/game.js');
const events = read('src/client/configuration/player_events.js');
const common = read('src/client/configuration/common.js').split('  function choose(')[0];
const item = {
  key:'resources.metal_multiplier', name:'Metal production', description:'Mine output', category:'resources',
  editable:true, eventEligible:true, universeId:5, value:'1.25', defaultValue:'1', dataType:'number', minValue:0, maxValue:4
};
const settings = [item,{...item,name:'Enabled',description:'Allowed',key:'buildings.enabled',dataType:'boolean',value:'true'},
  ...[{category:'combat'},{universeId:9},{editable:false},{eventEligible:false},{secret:true}]
    .map((props,i)=>({...item,key:'blocked.'+i,...props}))];
const permissions = ['game:config','game:config:economy'];
const now = Date.UTC(2031,0,1)/1000;
const overlap = {startsAt:now+3600, endsAt:now+7200,ruleOverrides:{[item.key]:'3'},title:'Next shift'};

test('eligible settings use server flag, universe, permissions, typed validation and non-overlapping enabled schedules',()=>{
  const env = {escapeHtml:String, registerView(){},can:key=>permissions.includes(key), t:key=>key, FIELD_TYPES:{}, clock:{now:()=>now*1000}, language:'en-US',formatDuration:String};
  const {eligibleEventRules,playerEventEditor,eventRuleConflict} = new Function(...Object.keys(env),game+events+
    ';return {eligibleEventRules,playerEventEditor,eventRuleConflict}')(...Object.values(env));
  const rules = eligibleEventRules(5,{settings});
  assert.deepEqual(rules.map(rule=>rule.key),[item.key,'buildings.enabled']);
  const editor = playerEventEditor({id:5,name:'West'},rules,[overlap]);
  const values = {...editor.values,audience:'all',duration:60,ruleOverrides:{[item.key]:'2','buildings.enabled':'false'}};
  for (const invalid of [{audience:'ids',playerIds:'4'}, {duration:61}, ...[{x:'3'},{[item.key]:'5'},{[item.key]:2},{'buildings.enabled':'1'}].map(ruleOverrides=>({ruleOverrides}))]) {
    assert.throws(()=>editor.request({...values,...invalid}));
  }
  assert.deepEqual(editor.request(values).body.ruleOverrides,values.ruleOverrides);
  editor.preview(values);
  assert.equal(editor.request({...values,enabled:false,duration:61}).body.enabled,false);
  for(const other of [{enabled:false},{cancelled:true},{ruleOverrides:{'buildings.enabled':'true'}}]) {
    assert.equal(eventRuleConflict([{...overlap,...other}],{[item.key]:'2'},now,now+7200),undefined);
  }
});

test('temporary rule picker, presets, ID exclusion, review, overlap and removal in Chrome',async t=>{
  const b=await browser();
  t.after(()=>b.close());
  const tab=await b.tab();
  const js=expr=>tab.js(expr);
  await tab.size(420,820);
  await js(`(()=>{
    const style=document.createElement('style'); style.textContent=${JSON.stringify(read('src/styles/admin.css'))};document.head.append(style);
    const language='en-US', registerView=()=>{}, t=k=>texts[k]||k, texts=${read('locales/en-US/configuration.json')};
    const $=(s,r=document)=>r.querySelector(s), $$=(s,r=document)=>[...r.querySelectorAll(s)];
    const feedback=()=>{}, formatNumber=String, formatDuration=String, openDialog=d=>d.showModal(), escapeHtml=String,reasonField=()=>'<input id="edit-reason">',
      can=k=>${JSON.stringify(permissions)}.includes(k), clock={now:()=>${now}*1000},
      fieldError=(node,error)=>node.setAttribute('aria-invalid',String(!!error)),fieldProblem=el=>el.validationMessage;
    ${common}
    ${game}
    ${events}
    const opts=playerEventEditor({id:5,name:'West'},eligibleEventRules(5,{settings:${JSON.stringify(settings)}}),[${JSON.stringify(overlap)}]);
    window.read=()=>readFields(opts.fields,'edit');
    window.data=()=>opts.request(read()).body;
    openEditor(opts);
    window.next=()=>$('[data-edit]').requestSubmit();
    window.q=$;
    window.set=(s,v)=>{$(s).value=v;$(s).dispatchEvent(new Event('change',{bubbles:true}))};
    set('#edit-title','Test');set('#edit-message','Good news');set('#edit-audience','all');
    $('[data-rule-search]').value='mine';
    $('[data-rule-search]').dispatchEvent(new Event('input'));
  })()`);
  assert.equal(await js('document.querySelectorAll("[data-pick-rule]").length'),1);
  await tab.click('[data-pick-rule]');
  await tab.click('[data-set-rule="2"]');
  assert.equal(await js('read()'),null);
  await js('set("#edit-duration","60")');
  assert.deepEqual(await js('read().ruleOverrides'),{[item.key]:'2'});
  await js('set("#edit-audience","ids"),set("#edit-playerIds","42")');
  assert.deepEqual(await js('read().ruleOverrides'),{});
  assert.equal(await js('q("#edit-ruleOverrides").getBoundingClientRect().height'),0);
  await js('set("#edit-audience","all"),next()');
  assert.equal(await js('q("[data-review]").hidden'),false,JSON.stringify(tab.errors));
  assert.match(await js('q("[data-comparison]").textContent'),/Metal production · 1\.25 → 2/);
  await tab.click('[data-back]');
  await tab.click('[data-drop-rule]');
  assert.equal(await js('Object.hasOwn(data(),"ruleOverrides")'),false);
  assert.deepEqual(tab.errors,[]);
});
