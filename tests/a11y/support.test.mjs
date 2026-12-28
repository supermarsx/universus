import { test } from 'node:test';
import { readFileSync } from 'node:fs';
import assert from 'node:assert/strict';
import { browser } from '../admin-configuration/driver.mjs';

const read = file => readFileSync(new URL('../../crates/app-web-frontend/' + file, import.meta.url), 'utf8');
const client = path => read('src/client/' + path + '.js');

test('withdrawal review is explicit and the saved receipt includes the submitted contract and server time', async t => {
  const b = await browser();
  t.after(() => b.close());
  const tab = await b.tab();
  const labels = Object.assign({}, ...['social', 'account', 'commerce', 'shell', 'gameplay', 'public']
    .map(name => JSON.parse(read('locales/en-US/' + name + '.json'))));
  await tab.js(`(async () => {
    const $ = (key,r=document) => r.querySelector(key);
    const t = (name,data) => (${JSON.stringify(labels)}[name] || name).replace('{id}',data?.id);
    const meta=()=>'', momentOf=String, query=()=>new URLSearchParams('category=withdrawal&order=28');
    const api=async()=>({cases:[]}), saveFile=blob=>window.download=blob.text();
    window.items=[];
    const send=async(path,data)=>{
      items.push([path,data]);
      return {case:{...data,id:12,status:'open',emailQueued:true,submittedAt:1767225600,response:'<b>review</b>'}};
    };
    ${client('core').match(/const escapeHtml = [\s\S]*?\n  \}\)\[character\]\);/)[0]}
    ${client('core').match(/async function withButtonLock\([\s\S]*?\n  \}/)[0]}
    ${client('components').match(/function openDialog\([\s\S]*?function confirmAction\([\s\S]*?\n  \}/)[0]}
    ${client('social/support')}
    await loadSupport(document.body);
    window.find=$;
    const fields=$('form').elements;
    fields.fullName.value='Test <em>player</em>';
    fields.confirmationEmail.value='test@example.com';
    fields.details.value='Ship skin';
    fields.contract.value='Contract 123';
    $('[type=submit]').click();
  })()`);
  assert.equal(await tab.js('items.length'), 0);
  assert.match(await tab.js('find("dialog[open]").textContent'), /Contract 123/);
  assert.equal(await tab.js('!!find("dialog em")'), false);
  await tab.js('find("[data-close]").click()');
  await tab.until('!find("dialog")');
  assert.equal(await tab.js('items.length'), 0);
  await tab.js('find("[type=submit]").click()');
  await tab.js('find("[data-confirm]").click()');
  await tab.until('!!find("details[open] [data-receipt]")');
  assert.match(await tab.js('find("[role=status]").textContent'), /queued for email/);
  assert.deepEqual(await tab.js('items'), [['/api/support/cases', {
    category:'withdrawal', orderId:28, details:'Ship skin', fullName:'Test <em>player</em>', confirmationEmail:'test@example.com', contract:'Contract 123'
  }]]);
  assert.equal(await tab.js('!!find("details b, details em")'), false);
  const receipt = await tab.js('(find("[data-receipt]").click(),download)');
  for (const value of ['#12', '2026-01-01T00:00:00.000Z', '#28', 'test@example.com', 'Test <em>player</em>', 'Contract 123', 'Ship skin']) {
    assert.ok(receipt.includes(value), value);
  }
  await tab.js('find("[value=privacy]").click()');
  await tab.js('find("textarea").value="Copy"');
  await tab.js('find("[type=submit]").click()');
  assert.deepEqual(await tab.js('items[1][1]'), {category:'privacy',details:'Copy'});
  assert.deepEqual(tab.errors, []);
});
