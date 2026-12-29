import { test } from 'node:test';
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { browser } from '../admin-configuration/driver.mjs';

const read = file => readFileSync(new URL('../../crates/app-web-frontend/' + file, import.meta.url), 'utf8');
const css = ['tokens','base','components','account','social'].map(key => read('src/styles/' + key + '.css')).join('\n').replace(/@font-face\s*\{[^}]*\}/g,'');

test('chat, message privacy and staff badge controls stay grouped and usable on phone and desktop',async t=>{
  const b=await browser();
  t.after(()=>b.close());
  const tab=await b.tab();
  await tab.size(320,780);
  const js=expr=>tab.js(expr);
  await js(`(async()=>{
    document.head.appendChild(document.createElement('style')).textContent = ${JSON.stringify(css)};
    const $=window.q=(s,r=document)=>r.querySelector(s), $$=(s,r=document)=>Array.from(r.querySelectorAll(s));
    const texts={...${read('locales/en-US/account.json')},...${read('locales/en-US/social.json')}},t=k=>texts[k]||k;
    const escapeHtml=String, meta=()=>window.impersonating, jsonBody=JSON.stringify, numeric=Number,asksMotion=()=>false;
    const registerView=()=>{},loading=()=>{},finish=()=>{},notify=()=>{},withButtonLock=(b,fn)=>fn();
    const daytime={choice:()=>'auto'},floatingChat={apply:s=>window.last=s},chatBadge=code=>'<span class="chat-role">'+code+'</span>';
    window.saved=[];
    const settings=window.settings={themes:[],motion:'reduced',dmPrivacy:'alliance',chatAllowed:true,
      chatAutoScrollAllowed:true,floatingChat:true,chatPosition:'left',chatUnread:true,eligibleStaffBadge:'admin',
      eligibleStaffRole:'superadmin',showStaffBadge:true};
    const api=async(path,options)=>{
      if(path.endsWith('/custom-css'))return {removed:[],customCss:''};
      if(path!=='/api/themes/user/preferences')throw Error('wrong endpoint');
      if(options){
        if(window.offline)throw Error('offline');
        const change=JSON.parse(options.body);saved.push(change);Object.assign(settings,change);
      }
      return structuredClone(settings);
    };
    ${read('src/client/account/fields.js')}
    ${read('src/client/account/look.js')}
    window.draw=()=>loadAppearance(document.body);
    window.select=(id,value)=>{const f=q(id);f.value=value;f.dispatchEvent(new Event('change',{bubbles:true}))};
    await draw();
  })()`);
  const root='#message-settings';
  assert.equal(await js('document.querySelectorAll("#message-settings [data-chat-settings]").length'),1);
  assert.equal(await js('q("#message-settings").scrollWidth<=q("#message-settings").clientWidth'),true);
  assert.equal(await js('q("#message-settings .account-links a").getAttribute("href")'),'/messages?tab=blocked');
  await js('select("#look-dm","nobody")');
  await tab.click(root+' [data-flag=floatingChat]');
  await js('select("#look-chat_side","right")');
  assert.deepEqual(await js('saved'),[{dmPrivacy:'nobody'},{floatingChat:false},{chatPosition:'right'}]);
  assert.equal(await js('last.chatPosition'),'right');
  await js('window.offline=true');
  await js('select("#look-dm","everyone")');
  assert.equal(await js('q("#look-dm").value'),'nobody');
  await tab.size(1200,820);
  assert.equal(await js('q(".message-options").offsetTop===q(".chat-options").offsetTop'),true);
  await js('(settings.chatAllowed=false,settings.chatAutoScrollAllowed=false,settings.eligibleStaffBadge=null,draw())');
  assert.equal(await js('!!q("#look-dm") && !q(".chat-options") && !q("[data-staff-badge]")'),true);
  await js('(window.impersonating=true,draw())');
  assert.equal(await js('!!q("#message-settings")'),false);
  assert.deepEqual(tab.errors,[]);
});
