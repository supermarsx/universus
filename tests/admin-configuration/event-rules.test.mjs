import test from 'node:test';
import { withFonts } from '../browser-fonts.mjs';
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
  assert.throws(()=>editor.request({...values,duration:'open'}));
  assert.ok(eventRuleConflict([{...overlap,endsAt:null}],{[item.key]:'2'},now+99999,null));
  assert.equal(eventRuleConflict([overlap],{[item.key]:'2'},overlap.endsAt,null),undefined);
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
  await js('set("#edit-duration","open"),set("[data-event-metric]","utcHour")');
  assert.equal(await js('read()'),null);
  assert.equal(await js('q("#event-hour-help").hidden'), false);
  assert.match(await js('q("#event-hour-help").textContent'), /18:00.*20:59.*22–23.*0–2/);
  assert.equal(await js('q("#event-latch-help").hidden'), false);
  assert.match(await js('q("#event-latch-help").textContent'), /first match.*ends.*paus/i);
  await js('set("[data-event-min]",0),set("[data-event-max]",24)');
  assert.equal(await js('read()'),null);
  await js('set("[data-event-max]",23)');
  assert.deepEqual(await js('read().condition'),{metric:'utcHour',min:0,max:23});
  await js('set("[data-event-metric]","total"),set("[data-event-min]",100),set("[data-event-players] input",2)');
  await tab.click('[data-event-latch]');
  assert.equal(await js('q("#event-hour-help").hidden'), true);
  assert.equal(await js('q("#event-latch-help").hidden'), false);
  assert.deepEqual(await js('read().condition'),{metric:'total',min:100,players:2,latch:true});
  await js('next()');
  assert.match(await js('q("[data-comparison]").textContent'),/No end date.*Total points ≥ 100.*Players required ≥ 2.*Keep active once reached/s);
  assert.deepEqual(tab.errors,[]);
});

test('overall multiplier and its four independent effect switches round-trip through event rules',()=>{
  const env = {escapeHtml:String, registerView(){},can:key=>[...permissions,'game:config:features'].includes(key), t:key=>key, FIELD_TYPES:{}, clock:{now:()=>now*1000}, language:'en-US',formatDuration:String};
  const {eligibleEventRules,playerEventEditor} = new Function(...Object.keys(env),game+events+
    ';return {eligibleEventRules,playerEventEditor}')(...Object.values(env));
  const prefix = 'gameplay.overall_';
  const names = ['multiplier','production','construction','research','fleet'];
  const settings = names.map((name,i)=>({...item,key:prefix+name,category:'gameplay',dataType:i?'boolean':'number',minValue:0.1,maxValue:100}));
  const rules = eligibleEventRules(5,{settings});
  assert.equal(rules.length,5);
  const editor = playerEventEditor({id:5,name:'West'},rules);
  const ruleOverrides=Object.fromEntries(names.map((name,i)=>[prefix+name,i===0?'2.125':i%2?'true':'false']));
  const values={...editor.values,duration:'open',audience:'all',ruleOverrides};
  for (const bad of ['2.3333','0.001','100.1']) assert.throws(()=>editor.request({...values,ruleOverrides:{...ruleOverrides,[prefix+'multiplier']:bad}}));
  assert.deepEqual(editor.request(values).body.ruleOverrides,ruleOverrides);
});

test('direct event page on mobile reviews UTC date and time, shared latch and approval before returning', async t => {
  const b = await browser();
  t.after(() => b.close());
  const tab = await b.tab();
  const js = code => tab.js(code);
  const css = withFonts(['tokens','base','components'].map(file => read('../app-web-frontend/src/styles/'+file+'.css')).join('\n') + read('src/styles/admin.css'));
  await tab.size(375,810);
  await js(`(async () => {
    document.head.appendChild(document.createElement('style')).textContent = ${JSON.stringify(css)};
    document.title = 'Seasons · Admin';
    document.body.className = 'admin';
    document.body.innerHTML = '<main id="main"><h1>Seasons</h1><div id="content"><div data-view="seasons"></div></div></main>';
    const $ = window.q = (s,r=document) => r.querySelector(s), $$ = (s,r=document) => [...r.querySelectorAll(s)];
    const page = { root:$('[data-view]') }, apiPrefix='/staff', language='en-US', location={href:'https://example.test/staff/seasons'};
    const texts = ${read('locales/en-US/configuration.json')}, t=k=>texts[k]||k, can=key=>['game:events','admin:manage','user:read'].includes(key);
    const clock = {now:()=>${now}*1000}, crypto={randomUUID:()=>'sample-command'}, jsonBody=JSON.stringify;
    const feedback=()=>{}, formatNumber=String, formatDuration=String, escapeHtml=String, reasonField=()=>'<input name="reason" id="edit-reason">',
      fieldError=(node,error)=>node.setAttribute('aria-invalid',String(!!error)), fieldProblem=el=>el.validationMessage;
    const loading=()=>{},finish=()=>{},validateForm=()=>true,submitForm=(_,title,fn)=>fn(),notify=message=>window.notice=message;
    const visitStaffPage=(url,mode)=>window.done=[url.pathname+url.search,mode];
    const registerView=(name,fn)=>{if(name==='seasons') window.start=fn;};
    const staffAddress=()=>new URL('https://example.test/staff/seasons?universe=5&tab=new-event');
    const staffApi=async (path,options)=>{
      if(path==='/api/admin/revision') return {revision:'rev5'};
      if(path==='/api/admin/places') return {universes:[{id:1,name:'First'},{id:5,name:'West'}]};
      if(path==='/api/admin/events?universeId=5') return {events:[]};
      if(path.startsWith('/api/admin/users?')){
        const params=new URL(path,location.href).searchParams;
        if(params.get('universeId') !== '5' || options.headers['X-Universus-Universe'] !== '5') throw Error('Wrong universe');
        const name = params.get('eventMentions') || params.get('eventPrefix');
        return {players:['No','Nova','nova'].includes(name) ? [{id:61,username:'Nova',universeId:5}] : []};
      }
      window.saved={path, headers:options.headers,body:JSON.parse(options.body)};
      return {waiting:true};
    };
    ${read('src/client/configuration/common.js')}
    ${events}
    ${read('src/client/configuration/seasons.js')}
    await window.start(page.root);
    window.set=(s,v)=>{$(s).value=v;$(s).dispatchEvent(new Event('change',{bubbles:true}))};
    set('#edit-title','May'); set('#edit-audience','all'); set('#edit-message','Test'); set('#edit-when','later'); set('#edit-duration','until');
    set('#edit-startsAt','2031-01-03'); set('#edit-endsAt','2031-01-04');
    set('#edit-announceAt','2031-01-02');
    set('[data-event-metric]','population'); set('[data-event-min]',10);
  })()`);
  assert.equal(await js('document.title'), 'New event · Admin');
  assert.equal(await js('q("#editor-title").textContent'), 'New event · West #5');
  assert.equal(await js('q("dialog")'),null);
  assert.equal(await js('q(".event-return").getAttribute("href")'),'/staff/seasons?universe=5&tab=events');
  assert.equal(await js('[...document.querySelectorAll("input[type=time]")].filter(el=>el.offsetWidth>0 && el.getBoundingClientRect().right<=innerWidth).length'),3);
  await js('q("[data-edit]").requestSubmit()');
  assert.equal(await js('q("#edit-startsAt").getAttribute("aria-invalid")'),'true');
  await js(`set('#edit-startsAt + label input','19:45'), set('#edit-announceAt + label input','15:05'), set('#edit-endsAt + label input','06:00'), document.activeElement.blur()`);
  await tab.click('[data-add-condition]');
  assert.equal(await js('q("[data-clauses]").children.length'),2);
  await js(`set('[data-event-mode]','any'), set('.event-clause:last-child [data-event-metric]','military'),
    set('.event-clause:last-child [data-event-players] input',2), set('.event-clause:last-child [data-event-min]',4000)`);
  await tab.click('[data-event-latch]');
  await tab.click('[data-edit] button[type=submit]');
  assert.match(await js('q("[data-comparison]").textContent'), /2031-01-03 19:45:00 UTC.*2031-01-04 06:00:00 UTC.*Any condition.*4000.*Keep active once reached/s);
  await tab.click('[data-back]');
  await tab.click('[data-add-condition]');
  await tab.click('.event-clause:last-child [data-drop-condition]');
  await js(`set('#edit-audience','ids'),set('#edit-playerIds','@Unknown'),q('[data-edit]').requestSubmit()`);
  assert(await tab.until('q("#edit-playerIds").getAttribute("aria-invalid")==="true"'));
  await js(`set('#edit-playerIds','61, @nova'),q('[data-edit]').requestSubmit()`);
  assert(await tab.until('q("#edit-playerIds").getAttribute("aria-invalid")==="true"'));
  assert.equal(await js('q("[data-review]").hidden'),true);
  await js(`set('#edit-playerIds','42, #73, @No'),q('#edit-playerIds').focus(),q('#edit-playerIds').dispatchEvent(new Event('input'))`);
  assert(await tab.until('!!q(".event-mentions button")'));
  await tab.key('ArrowDown');
  await tab.key('Enter');
  assert.equal(await js('q("#edit-playerIds").value.trim()'),'42, #73, @Nova');
  await tab.click('[data-edit] button[type=submit]');
  assert(await tab.until('!q("[data-review]").hidden'));
  assert.match(await js('q("[data-comparison]").textContent'), /#42, #73, @Nova \(#61\)/);
  await js('set("#edit-reason","Planned test event")');
  await tab.click('[data-review] button[type=submit]');
  await tab.until('!!window.done');
  const saved = await js('window.saved');
  assert.equal(saved.path,'/api/admin/events');
  assert.deepEqual(saved.headers,{'X-Universus-Universe':'5','X-Universus-Seen-Revision':'rev5'});
  assert.deepEqual(saved.body.playerIds,[42,73,61]);
  assert.equal(saved.body.reason, 'Planned test event');
  assert.equal(saved.body.commandId, 'sample-command');
  assert.equal(saved.body.endsAt, Date.UTC(2031,0,4,6)/1000);
  assert.equal(saved.body.announceAt, Date.UTC(2031,0,2,15,5)/1000);
  assert.deepEqual(saved.body.condition, {mode:'any',conditions:[{metric:'population',min:10},{metric:'military',players:2,min:4000}],latch:true});
  assert.equal(await js('notice.text'),'shell.grant_waiting');
  assert.deepEqual(await js('done'),['/staff/seasons?universe=5&tab=events','replace']);
  assert.deepEqual(tab.errors,[]);
});
