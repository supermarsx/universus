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
    const $=window.q=(s,r=document)=>r.querySelector(s),t=k=>k,formatDateTime=String,numeric=Number;
    const escapeHtml=x=>String(x).replaceAll('&','&amp;').replaceAll('<','&lt;').replaceAll('>','&gt;');
    const icon=()=>'', sum=()=>0,emptyState=x=>x,confirmAction=async()=>true,notify=()=>{};
    const formDialog=opts=>{window.editor=opts;};
    ${part('components.js','  function dataTable','  // Give fast views')}
    ${part('gameplay/shared.js','  const parsePlace','  const galaxyLink')}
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
  for (const [player,universe] of [[2,2],[1,1],[1,2]]) {
    await js(`openBook(${player},${universe})`);
    assert.equal(await js("!!q('[data-note]')"),player===1 && universe===2);
  }
  assert.match(await js("q('tbody').textContent"),/123.*Ally/s);
  for (const query of ['unknown','mira']) {
    await js(`(q('input').value='${query}',q('input').dispatchEvent(new Event('input')))`);
    assert.equal(await js("!!q('tbody')"),query==='mira');
  }
  await tab.click('[data-remove]');
  await js('openBook(1,2)');
  assert.equal(await js("!!q('tbody')"),false);
  assert.deepEqual(tab.errors,[]);
});
