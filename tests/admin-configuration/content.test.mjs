import test from 'node:test';
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { browser } from './driver.mjs';

const read = file=>readFileSync(new URL('../../crates/app-admin-web/'+file,import.meta.url),'utf8');
const parts = ['common','branding','content'].map(name=>read('src/client/configuration/'+name+'.js')).join('\n');
const code = read('src/client/configuration/game.js').split('  async function showSettingHistory(')[0];

test('CMS uses superadmin controls and only accepts internal links with paired labels',()=>{
  const texts=JSON.parse(read('locales/en-US/configuration.json'));
  let superadmin=false;
  const env = {texts,t:key=>texts[key],can:right=>right!=='*'||superadmin};
  const api = new Function(...Object.keys(env),parts+code+';return {contentProblem,mayChangeSetting,settingField}')(...Object.values(env));
  const setting={category:'content',key:'content.blocks',editable:true,value:'[]',minValue:null,maxValue:null};
  assert.equal(api.mayChangeSetting(setting),false);
  superadmin=true;
  assert.equal(api.mayChangeSetting(setting),true);
  assert.equal(api.settingField(setting).type,'contentBlocks');
  const block={title:'Hello',link:'/player/17',action:'View'};
  assert.equal(api.contentProblem(block),'');
  for(const link of ['', '//outside.test','https://outside.test','/\\outside.test','/%2f','/ space']) assert.ok(api.contentProblem({...block,link}));
  assert.ok(api.contentProblem({...block,action:''}));
  assert.ok(api.contentProblem({...block,page:'login',universe:1}));
  assert.ok(api.contentProblem({...block,start:'2030-01-02T00:00:00Z',end:'2030-01-01T00:00:00Z'}));
});

test('Chrome adds drafts, previews text and raster pixels, reorders, schedules UTC, limits, and deletes',async t=>{
  const b=await browser();
  t.after(()=>b.close());
  const tab=await b.tab();
  await tab.js(`(async()=>{
    const $=window.q=(key,root=document)=>root.querySelector(key),$$=(key,root=document)=>[...root.querySelectorAll(key)];
    const texts=${read('locales/en-US/configuration.json')},t=key=>{if(!texts[key]) throw Error(key); return texts[key]};
    const crypto={randomUUID:()=>String(Math.random()).slice(2)};
    const language='en-US',escapeHtml=text=>String(text).replaceAll('&','&amp;').replaceAll('<','&lt;').replaceAll('"','&quot;'),formatNumber=String;
    ${parts}
    const field={type:'contentBlocks',original:'[]',label:'Blocks',name:'value'};
    document.body.innerHTML=fieldHtml(field,'[]','edit');
    wireContent(document.body,'[]',[{id:2,name:'North'}]);
    const node=$('#edit-value');
    window.data=()=>JSON.parse(FIELD_TYPES.contentBlocks.read(field,node));
    window.problem=()=>FIELD_TYPES.contentBlocks.problem(field,node,JSON.stringify(data()));
    window.set=(key,value)=>{const field=$('[data-key="'+key+'"]');field.value=value;field.dispatchEvent(new Event('input',{bubbles:true}))};
    window.upload=async()=>{
      const file=await new Promise(r=>document.createElement('canvas').toBlob(r));
      const files=new DataTransfer();
      files.items.add(new File([file],'example.png',{type:file.type}));
      $('[data-picture]').files=files.files;
      $('[data-picture]').dispatchEvent(new Event('change',{bubbles:true}));
    };
  })()`);
  const js=code=>tab.js('(()=>{'+code+'})()');
  await js('q("[data-add-block]").click()');
  assert.deepEqual(tab.errors, []);
  assert.equal(await js('return data()[0].enabled'),false);
  assert.ok(await js('return problem()'));
  await js('set("title","<b>News</b>");set("universe","2");set("start","2030-07-08T14:00");set("page","overview");q("[data-key=enabled]").click()');
  assert.equal(await js('return q(".cms-preview strong").textContent'),'<b>News</b>');
  assert.equal(await js('return !!q("b")'),false);
  assert.equal(await js('return data()[0].start'),'2030-07-08T14:00:00.000Z');
  assert.equal(await js('return data()[0].universe'),2);
  assert.equal(await js('return data()[0].enabled'),true);
  await tab.js('upload()');
  assert(await tab.until('q("canvas").hidden===false',2000),String(tab.errors));
  assert.ok(await js('return problem()'));
  await js('set("alt","Image");q("[data-add-block]").click();q("[data-cms=down]").click();set("title","First")');
  assert.equal(await js('return problem()'),'');
  assert.deepEqual(await js('return data().map(b=>b.title)'),['First','<b>News</b>']);
  await js('q("[data-cms=delete]").click();q("[data-cms=remove]").click()');
  assert.equal(await js('return data()[0].image'),'');
  assert.equal(await js('return data().length'),1);
  assert.ok(await js('q("[data-key=text]").value="é".repeat(68000);return problem()'));
  assert.deepEqual(tab.errors, []);
});
