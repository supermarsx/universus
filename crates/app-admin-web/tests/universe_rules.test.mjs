import { test } from 'node:test';
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';

const read = file => readFileSync(new URL('../' + file, import.meta.url), 'utf8');
const source = read('src/client/configuration/platform.js');
const code = source.slice(source.indexOf('  const RULE_MODES'),source.indexOf('  function showTrials'));
const header = read('src/client/configuration/common.js').split('\n').find(line => line.includes('const universeOf ='));
const defaults = { key:'pushing', mode:'observe', action:'flag', severity:2, version:12, windowHours:72, params:{} };

async function panel(world, inherited, returned = world?.id) {
  const calls = [];
  const env = {
    registerView(){},can:()=>true,t:k=>k,wordFor:(_,key)=>key,showValue:(_,value)=>String(value),
    same:(a,b)=>JSON.stringify(a)===JSON.stringify(b),statusChip:String,formatNumber:String,escapeHtml:String,
    actButton:String,actions:(...args)=>args.join(' '),section:(_,html)=>html,
    dataTable:({rows,columns})=>rows.flatMap(row=>columns.map(c=>(c.html||c.value)(row))).join(' '),
    staffApi:async (path,options)=>{
      calls.push({path,headers:options.headers});
      return {universeId:returned??null,rules:[{rule:{...defaults,version:inherited?12:1000000002},default:defaults,params:[],isValid:true,inherited}],opinions:{state:'off'},versions:[]};
    },
    loadPanel:async (target,read,show,headers)=>{target.headers=headers;show(await read(),'rev',()=>{});},
    wireActions:(target,actions)=>{target.actions=actions;},changeSomething:opts=>opts,showDetails:()=>{}
  };
  const show=new Function(...Object.keys(env),header+'\n'+code+'\nreturn showRules;')(...Object.values(env));
  const target={};
  await show(target,world);
  return {...target,calls};
}

test('anti-cheat read, save, reset and history bind to the same universe and revision',async()=>{
  const {headers,calls,actions,innerHTML}=await panel({id:9,name:'Ninth'},false);
  assert.deepEqual(headers,{'X-Universus-Universe':'9'});
  assert.deepEqual(calls[0],{path:'/api/admin/anticheat/rules?universeId=9',headers});
  assert.match(innerHTML,/configuration.settings.override/);
  assert.match(innerHTML,/reset/);
  const edit=actions.edit('pushing');
  assert.match(edit.title,/Ninth #9/);
  assert.deepEqual(edit.shard,headers);
  const change=edit.request({...edit.values,mode:'active'});
  assert.equal(change.body.universeId,9);
  assert.equal(change.body.expectedVersion,1000000002);
  assert.equal(change.body.mode,'active');
  const reset=actions.reset('pushing');
  assert.deepEqual(reset.shard,headers);
  assert.deepEqual(reset.request().body,{universeId:9,expectedVersion:1000000002,expectedGlobalVersion:12});
  await actions.history('pushing');
  assert.deepEqual(calls.at(-1),{path:'/api/admin/anticheat/rules/pushing/history?universeId=9',headers});
});

test('inherited rules, global writes and mismatched responses remain distinct',async()=>{
  const inherited=await panel({id:7,name:'Seventh'},true);
  assert.match(inherited.innerHTML,/configuration.settings.inherited/);
  assert.doesNotMatch(inherited.innerHTML,/reset/);
  const global=await panel(undefined,true);
  assert.deepEqual(global.headers,{});
  assert.equal(global.calls[0].path,'/api/admin/anticheat/rules');
  assert.equal(global.actions.edit('pushing').request(defaults).body.universeId,undefined);
  await assert.rejects(panel({id:7},true,8),/unavailable/);
});
