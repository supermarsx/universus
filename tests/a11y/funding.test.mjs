import test from 'node:test';
import { withFonts } from '../browser-fonts.mjs';
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { browser } from '../admin-configuration/driver.mjs';

const read = file => readFileSync(new URL('../../crates/app-web-frontend/' + file,import.meta.url), 'utf8');
test('server funding requires fresh consent, protects access and uses only the expected hosted destination',async t=>{
  const b=await browser();
  t.after(()=>b.close());
  const tab=await b.tab();
  const js=value=>tab.js(value);
  await tab.size(420,820);
  await js(`(async()=>{
    const $=(s,r=document)=>r.querySelector(s), $$=(s,r=document)=>[...r.querySelectorAll(s)];
    const language='en-US',words=${read('locales/en-US/commerce.json')};
    const t=(key,values={})=>(words[key]||key).replace(/\\{(\\w+)\\}/g,(_,k)=>values[k]);
    const escapeHtml=s=>String(s).replaceAll('&','&amp;').replaceAll('<','&lt;').replaceAll('"','&quot;');
    const jsonBody=JSON.stringify,meta=()=>'',signedOut=false,signedOutHandlers=new Set(),shortOf=String;
    const finish=()=>{},loading=()=>{},failure=(_,err)=>{throw err},query=()=>new URLSearchParams('');
    document.head.appendChild(document.createElement('style')).textContent=${JSON.stringify(withFonts(['tokens','base','components','funding'].map(s=>read('src/styles/'+s+'.css')).join('\n')))};
    document.body.innerHTML='<div data-funding-menu></div><div data-funding-top></div><div id="content"></div><div data-funding-bottom></div>';
    const data=window.data={now:150,accessRequired:false,currencyInherited:true,currency:'EUR',stripeAvailable:true,
      settings:{donationEnabled:true,allowCustom:true,monthlyEnabled:true,membershipMode:'optional',overview:true,title:'<i>demo</i>',message:'x',top:true,bottom:true,startsAt:100,endsAt:300,
        links:[{url:'https://ko-fi.com/game',label:'One'},{url:'https://evil.example/',label:'Two'}]},
      prices:[{currency:'EUR',membershipCents:500,suggestedCents:[200,400]},{currency:'USD',membershipCents:700,suggestedCents:[300,450]}]};
    window.writes=[];window.urls=[];
    const api=async(path,init)=>{
      if(path==='/api/funding/currency' && init.method==='PUT'){
        const {currency}=JSON.parse(init.body);
        data.currencyInherited=!currency;
        data.currency=currency;
        return {};
      }
      if(path!='/api/funding')throw Error(path);
      return structuredClone(data);
    };
    const withButtonLock=(_,fn)=>fn(),visitDestination=url=>urls.push(url);
    const send=async(path,payload)=>{
      writes.push({path,payload});
      return {url:window.redirect||(path.endsWith('portal')?'https://billing.stripe.com/p/session':'https://checkout.stripe.com/c/pay/test')};
    };
    const tellRefusal=e=>window.error=e.message;
    ${read('src/client/social/shared.js').split('  /** What a refusal')[0]}
    ${read('src/client/commerce/funding.js')}
    window.visit=funding.visit;
    window.load=()=>funding.load($('#content'));
    window.q=$;
    visit('funding');
    await load();
  })()`);
  const donation='form[data-funding=donation] ',member='form[data-funding=membership] ';
  assert.equal(await js('q(".funding-intro i")'),null);
  assert.equal(await js('document.querySelectorAll(".funding-links a").length'),1);
  assert.equal(await js('q("button[type=submit]").disabled'),true);
  assert.equal(await js('document.body.scrollWidth <= innerWidth'),true);
  await tab.click(donation+'input[value="200"]');
  await tab.click(donation+'input[name=consent]');
  await tab.click(donation+'input[name=monthly]');
  assert.equal(await js('q("form[data-funding=donation] button").disabled'),true);
  await tab.click(donation+'input[name=consent]');
  await tab.click(donation+'button');
  assert.equal(await js('writes[0].payload.kind'), 'monthly');
  assert.equal(await js('writes[0].payload.amountCents'),200);
  assert.equal(await js('writes[0].payload.consent'),true);
  assert.match(await js('writes[0].payload.requestId'),/^[0-9a-f-]{36}$/);
  await js('(q("[data-currency]").value="USD",q("[data-currency]").dispatchEvent(new Event("change")))');
  assert(await tab.until('!!q("input[value=\\\"450\\\"]")'));
  await tab.click(member+'input[name=consent]');
  await tab.click(member+'button');
  assert.equal(await js('writes[1].payload.currency'), 'USD');
  assert.equal(await js('writes[1].payload.amountCents'),700);
  await js('window.redirect="https://checkout.stripe.com.evil.example/"');
  await tab.click(donation+'input[value=custom]');
  await js('(q("[name=custom]").value="4,25",q("[name=custom]").dispatchEvent(new Event("input",{bubbles:true})))');
  await tab.click(donation+'input[name=consent]');
  await tab.click(donation+'button');
  assert.equal(await js('writes[2].payload.amountCents'),425);
  assert.equal(await js('urls.length'),2);
  assert.equal(await js('window.error'),'shell.error.request_refused');
  await js('(window.redirect="",data.donationPortal=true,data.donationActive=true,data.memberUntil=550,data.membershipPortal=true,load())');
  assert.equal(await js('!!q("[name=monthly]") || !!q("form[data-funding=membership]")'),false);
  await tab.click('[data-portal=monthly]');
  assert.deepEqual(await js('writes[3]'),{path:'/api/funding/portal',payload:{kind:'monthly'}});
  await js('visit("overview")');
  assert.equal(await js('document.querySelectorAll(".funding-banner").length'),2);
  await js('(data.now=300,load())');
  assert.equal(await js('!!q(".funding-shortcut") && !q(".funding-banner")'),true);
  await js('(data.accessRequired=true,load())');
  assert.equal(await js('q("#content").hidden && !!q(".funding-gate")'),true);
  await js('visit("support")');
  assert.equal(await js('q("#content").hidden'),false);
  assert.deepEqual(tab.errors,[]);
});
