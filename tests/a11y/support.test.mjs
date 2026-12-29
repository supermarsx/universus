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
    const meta=()=>'', momentOf=String, query=()=>new URLSearchParams(window.search);
    window.search='category=withdrawal&order=28';
    const style=document.createElement('style');
    style.textContent=${JSON.stringify(read('src/styles/components.css'))};
    document.head.append(style);
    ${client('picker')}
    const api=async()=>({cases:[{id:2,category:'refund',status:'resolved',submittedAt:1767225600}]}), saveFile=blob=>window.download=blob.text();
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
    window.reopen=async value=>{window.search=value;await loadSupport(document.body);return [$('[name=category]').value,$('[name=subject]').value]};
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
    category:'withdrawal', subject:'withdrawal', orderId:28, details:'Ship skin', fullName:'Test <em>player</em>', confirmationEmail:'test@example.com', contract:'Contract 123'
  }]]);
  assert.equal(await tab.js('!!find("details b, details em")'), false);
  const receipt = await tab.js('(find("[data-receipt]").click(),download)');
  for (const value of ['#12', '2026-01-01T00:00:00.000Z', 'Sales · Contract withdrawal', '#28', 'test@example.com', 'Test <em>player</em>', 'Contract 123', 'Ship skin']) {
    assert.ok(receipt.includes(value), value);
  }
  assert.match(await tab.js('find("details:last-child summary").textContent'), /Sales · Request a refund/);
  const pick = async (field, label) => {
    await tab.click('select[name=' + field + ']');
    const selector = await tab.js(`[...document.querySelectorAll('.field-menu [role=option]')].find(row=>row.textContent===${JSON.stringify(label)})?.id`);
    assert.ok(selector, label);
    await tab.click('#' + selector);
  };
  await pick('category', 'Privacy (GDPR)');
  assert.equal(await tab.js('find("[name=subject]").value'), 'other');
  assert.equal(await tab.js('!!find("[name=subject] [value=withdrawal]")'), false);
  await pick('subject', 'Access my data');
  await tab.js('find("textarea").value="Copy"');
  await tab.js('find("[type=submit]").click()');
  assert.deepEqual(await tab.js('items[1][1]'), {category:'privacy',subject:'access',details:'Copy'});
  assert.match(await tab.js('find("summary").textContent'), /Privacy .*Access my data/);
  assert.match(await tab.js('(find("[data-receipt]").click(),download)'), /Access my data/);
  assert.deepEqual(await tab.js('reopen("order=28")'), ['sales', 'other']);
  assert.deepEqual(await tab.js('reopen("category=sales&subject=payment_error&order=28")'), ['sales', 'payment_error']);
  await tab.click('[type=submit]');
  assert.deepEqual(await tab.js('items[2][1]'), {category:'sales',subject:'payment_error',orderId:28});
  assert.deepEqual(await tab.js('reopen("category=abuse&subject=withdrawal")'), ['abuse', 'other']);
  await pick('subject','Phishing');
  await tab.click('[type=submit]');
  assert.deepEqual(await tab.js('items[3][1]'), {category:'abuse',subject:'phishing'});
  assert.deepEqual(await tab.js('reopen("category=other&subject=technical")'), ['other','technical']);
  await tab.click('[data-withdrawal]');
  assert.equal(await tab.js('document.activeElement.name'), 'contract');
  assert.equal(await tab.js('find("[name=contract]").required'), true);
  assert.deepEqual(await tab.js('reopen("category=nonconformity&order=28")'), ['sales','nonconformity']);
  await tab.click('[type=submit]');
  assert.deepEqual(await tab.js('items[4][1]'), {category:'nonconformity',subject:'nonconformity',orderId:28});
  assert.deepEqual(await tab.js('reopen("category=suggestion&order=28")'), ['suggestion','suggestion']);
  assert.ok(await tab.js('find("#case-review-warning").hidden'));
  assert.ok(await tab.js('find("textarea").required && find("[name=subject]").parentElement.hidden'));
  await tab.js('(find("textarea").value="Improve filters", find("[type=submit]").click())');
  assert.deepEqual(await tab.js('items[5][1]'), {category:'suggestion',subject:'suggestion',details:'Improve filters'});
  await pick('category','Report a moderator');
  assert.ok(await tab.js('!find("#case-review-warning").hidden'));
  assert.match(await tab.js('find("#case-review-warning").textContent'), /temporary or permanent bans.*good faith/i);
  assert.ok(await tab.js('find("[name=moderatorName]").required'));
  await tab.js('(find("[name=moderatorName]").value="Orion",find("textarea").value="Review a warning",find("[type=submit]").click())');
  assert.deepEqual(await tab.js('items[6][1]'), {category:'moderator_report',subject:'moderator_report',moderatorName:'Orion',details:'Review a warning'});
  for (const kind of ['resolution_report','appeal']) {
    await tab.js(`find('[data-review="${kind}"]').click()`);
    assert.ok(await tab.js('!find("#case-review-warning").hidden && find("textarea").getAttribute("aria-describedby").includes("case-review-warning")'));
    assert.equal(await tab.js('find("[name=relatedCaseId]").value'),'2');
    assert.equal(await tab.js('find("[name=relatedCaseId]").options.length'),2);
    await tab.js('(find("textarea").value="Please review",find("[type=submit]").click())');
    assert.deepEqual(await tab.js('items.at(-1)[1]'),{category:kind,subject:kind,relatedCaseId:2,details:'Please review'});
  }
  assert.deepEqual(tab.errors, []);
});
