import { test } from 'node:test';
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { browser } from '../admin-configuration/driver.mjs';

const read = file => readFileSync(new URL('../../crates/app-web-frontend/src/client/' + file, import.meta.url), 'utf8');
const part = (file, first, last) => {
  const src = read(file);
  return src.slice(src.indexOf(first), src.indexOf(last, src.indexOf(first)));
};

test('address snapshots are searchable, isolated and editable without changing the observation', async t => {
  const b = await browser();
  t.after(() => b.close());
  const tab = await b.tab();
  await tab.js(`(() => {
    const store = new Map();
    Object.defineProperty(window,'localStorage',{value:{
      setItem:(k,v)=>store.set(k,v),getItem:k=>store.get(k),removeItem:k=>store.delete(k)
    }});
    const $=window.q=(s,r=document)=>r.querySelector(s),t=(k,v)=>v?.action ? v.action+' '+v.place : k,formatDateTime=String,numeric=Number;
    const escapeHtml=x=>String(x).replaceAll('&','&amp;').replaceAll('<','&lt;').replaceAll('>','&gt;');
    const meta=()=>'/icons.svg', sum=()=>0,emptyState=x=>x,confirmAction=async opts=>{window.confirmed=opts;return window.allowRemove;},notify=()=>{};
    ${part('components.js','  const icon =','  /** `tone`')}
    ${part('tooltip.js','  const tipText =','\n')}
    const formDialog=opts=>{window.editor=opts;};
    ${part('components.js','  function dataTable','  // Give fast views')}
    ${part('gameplay/shared.js','  const place =','  const galaxyLink')}
    ${read('gameplay/addresses.js')}
    window.openBook=(player,universe)=>{
      document.body.innerHTML='<section></section>';
      window.book=galaxyAddresses($('section'),player,universe,at=>window.visited=at);
      book.draw();
    };
    openBook(1,2);
    book.edit({at:'1:2:3',name:'Iona',player:'Mira',moon:'Luna',tag:'Sun',seen:123});
    editor.task({note:{value:'<img src=x> mining'}});
  })()`);
  const js = exp => tab.js(exp);
  assert.equal(await js("!!q('img')"),false);
  assert.match(await js("q('tbody').textContent"),/Iona.*Luna.*Sun.*Mira.*mining/s);
  await tab.click('[data-visit]');
  assert.deepEqual(await js('visited'),{galaxy:1,system:2,position:3});
  await tab.click('[data-note]');
  await js("editor.task({note:{value:'Ally'}})");
  assert.deepEqual(await js(`[...document.querySelectorAll('.slot-actions .tool')].map(el=>[
    el.textContent.trim(), !!el.querySelector('svg[aria-hidden="true"]'), el.dataset.tip, el.getAttribute('aria-label')
  ])`), ['gameplay.galaxy.address_edit','gameplay.galaxy.address_share','gameplay.simulator.remove']
    .map(label=>['',true,label,label+' [1:2:3]']));
  await js('window.editor=null');
  await tab.click('[data-edit] svg');
  assert.match(await js('editor.fields'), /Ally/);
  await js("editor.task({note:{value:'Ally private'}})");
  for (const [player,universe] of [[2,2],[1,1],[1,2]]) {
    await js(`openBook(${player},${universe})`);
    assert.equal(await js("!!q('[data-note]')"),player===1 && universe===2);
  }
  assert.match(await js("q('tbody').textContent"),/123.*Ally/s);
  for (const query of ['unknown','mira']) {
    await js(`(q('input').value='${query}',q('input').dispatchEvent(new Event('input')))`);
    assert.equal(await js("!!q('tbody')"),query==='mira');
  }
  await js(`q('.slot-actions a').addEventListener('click',event=>{
    event.preventDefault(); window.share=event.currentTarget.getAttribute('href');
  })`);
  await tab.click('.slot-actions a');
  assert.equal(await js('share'), '/messages?coordinates=1:2:3');
  await tab.click('[data-remove]');
  assert.equal(await js('confirmed.danger && !!q("tbody")'),true);
  await js('window.allowRemove=true');
  await tab.click('[data-remove]');
  await js('openBook(1,2)');
  assert.equal(await js("!!q('tbody')"),false);
  await js(`(async () => {
    const $=q,$$=(s,r)=>r.querySelectorAll(s), t=k=>k,numeric=Number,escapeHtml=String;
    const query=()=>new URL(share,'https://game.test').searchParams;
    const orderKeys=()=>({}), wantedTab=()=>'inbox',tabStrip=()=>'<div class="tabs"></div>';
    const icon=()=>'',emptyState=()=>'',wireTabs=()=>{},wireDeeds=()=>{},follow=()=>{},loading=()=>{},finish=()=>{},wireOlder=()=>{},whenLeft=()=>{};
    const api=async()=>[], shell={messageCounts:async()=>({ok:false})}, whenSent=(form,submit)=>form.onsubmit=submit;
    ${part('gameplay/shared.js','  const place =','  const galaxyLink')}
    ${part('social/shared.js','  function fieldHtml','  // A leading')}
    ${read('social/messages.js')}
    await loadMessages(q('section'));
  })()`);
  assert.deepEqual(await js(`[document.activeElement.id,q('#compose-to').value,q('#compose-subject').value,q('#compose-body').value]`),
    ['compose-to','','gameplay.galaxy.place [1:2:3]','[1:2:3]']);
  assert.deepEqual(tab.errors,[]);
});
