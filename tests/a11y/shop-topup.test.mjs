import { withFonts } from '../browser-fonts.mjs';
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { test } from 'node:test';
import { browser } from '../admin-configuration/driver.mjs';

const read = file => readFileSync(new URL('../../crates/app-web-frontend/' + file, import.meta.url), 'utf8');
const css = withFonts(['tokens', 'base', 'components', 'gameplay', 'social'].map(name => read('src/styles/' + name + '.css')).join('\n'));
const scripts = ['social/shared','commerce/shared','commerce/shop','commerce/checkout','commerce/matrix-shop'].map(file => read('src/client/' + file + '.js')).join('\n');
const words = JSON.parse(read('locales/en-US/commerce.json'));

test('unavailable Dark Matter offers show the empty bag and keep errors as text', async t => {
  const b = await browser();
  t.after(() => b.close());
  const page = await b.tab();
  const bag = readFileSync(new URL('../../crates/app-web-frontend/static/art/empty-bag.webp', import.meta.url)).toString('base64');
  const styles = css.replace('static:empty-bag.webp', 'data:image/webp;base64,' + bag);
  await page.size(320,740);
  const result = await page.js(`(async () => {
    document.head.appendChild(document.createElement('style')).textContent = ${JSON.stringify(styles)};
    const texts = ${JSON.stringify(words)}, t = key => texts[key], escapeHtml = s => s.replaceAll('<','&lt;');
    ${scripts}
    document.body.innerHTML = packList({providers:[],packs:[]}) + unavailablePacks('<img>');
    const bags = [...document.querySelectorAll('.empty-bag')];
    const image = new Image();
    image.src = getComputedStyle(bags[0]).backgroundImage.split('"')[1];
    await image.decode();
    return [image.naturalWidth, bags.length, bags.every(el => el.offsetWidth === el.offsetHeight && el.offsetWidth >= 64),
      document.documentElement.scrollWidth <= innerWidth, document.querySelectorAll('img,button').length];
  })()`);
  assert.deepEqual(result,[256,2,true,true,0]);
});

test('underfunded shop reviews use validated prices, preserve consent and never order on a top-up click', async t => {
  const b = await browser();
  t.after(() => b.close());
  const page = await b.tab();
  await page.size(320, 740);
  await page.js(`(() => {
    document.head.appendChild(document.createElement('style')).textContent = ${JSON.stringify(css)};
    const texts = ${JSON.stringify(words)}, language = 'en-US';
    const t = (k, vars = {}) => (texts[k]?.other || texts[k] || k).replace(/\\{(\\w+)\\}/g, (_, key) => vars[key]);
    const $ = (s,r=document) => r.querySelector(s), $$ = (s,r=document) => [...r.querySelectorAll(s)];
    const named = (k,fallback) => texts[k] || fallback, numeric = Number, escapeHtml = String, id = encodeURIComponent;
    const icon = () => '', formatNumber = String, jsonBody = JSON.stringify, validateForm = form => form.checkValidity();
    const openDialog = dialog => dialog.showModal(), withButtonLock = (_,fn) => fn();
    const feedback = (form,text) => $('.form-feedback',form).textContent = text;
    const packs = [2500, 500, 6500].map(n => ({code:'dm-'+n, darkMatter:n, prices:[{currency:'USD',amount:'1.00',amountMinor:100}]}));
    const offer = {packs, providers:[{provider:'stripe'}], seller:{}, supportsGifts:true, allowedCountries:['US'],minimumAge:18};
    const captureApi = async () => ({ok:true,value:offer});
    window.calls = [];
    const send = async (path,body) => {
      calls.push({path,body});
      if (path.endsWith('validate')) {
        if (body.promoCode === 'slow') return new Promise(resolve => window.finishPromo = () => resolve({prices:[{code:'pilot',price:1}]}));
        return {prices:['pilot','ad-free'].map(code => ({code, price:body.promoCode==='free' ? 100 : 600}))};
      }
      throw Object.assign(new Error('changed'),{code:'insufficient_funds',answer:{balance:10,price:100}});
    };
    ${scripts}
    window.start = cosmetic => cosmetic ? openCosmetic({code:'pilot',price:9500,sale:{price:7500}},100,orderKeys())
      : openPurchase({code:'ad-free',category:'officer',price:1800,effects:{}},{shop:{balance:100}, me:{}, keys:orderKeys()});
    window.code = value => {
      const field = $('dialog form').elements.code;
      field.value = value; field.dispatchEvent(new Event('input'));
    };
    start(false);
  })()`);
  const evaluate = s => page.js(s);
  const text = () => evaluate('document.querySelector(".dm-shortfall").textContent');
  assert.match(await text(),/short by 1700 Dark Matter.*2500 Dark Matter.*800 Dark Matter left/s);
  assert(await evaluate('document.querySelector("dialog [type=submit]").disabled'));
  await evaluate('code("discount")');
  assert.equal(await evaluate('document.querySelector("[data-top-up]")'), null);
  await page.click('[data-try]');
  assert.match(await text(),/short by 500 Dark Matter.*500 Dark Matter.*0 Dark Matter left/s);
  assert(await evaluate('document.querySelector("dialog").scrollWidth <= document.querySelector("dialog").clientWidth'));
  await page.click('[data-top-up]');
  assert.equal(await evaluate('document.querySelectorAll("dialog[open]").length'), 2);
  assert.equal(await evaluate('document.querySelectorAll(".consents input:required:not(:checked)").length'), 3);
  assert.equal(await evaluate('document.querySelector("[name=delivery]")'), null);
  assert.equal(await evaluate('calls.length'), 1);
  await evaluate('document.querySelectorAll("dialog")[1].close()');
  assert(await page.until('document.querySelectorAll("dialog").length === 1'));
  assert.equal(await evaluate('document.querySelector("input[name=code]").value'), 'discount');
  await evaluate('document.querySelector("dialog").close()');
  assert(await page.until('!document.querySelector("dialog")'));
  await evaluate('start(true)');
  assert.match(await text(),/short by 7400 Dark Matter.*6500 Dark Matter.*still be short by 900 Dark Matter/s);
  await evaluate('code("slow")');
  await page.click('[data-try]');
  await evaluate('code("free"),finishPromo()');
  assert.equal(await evaluate('document.querySelector("[data-top-up]")'), null);
  await page.click('[data-try]');
  assert(await evaluate('document.querySelector(".dm-shortfall").hidden && !document.querySelector("[type=submit]").disabled'));
  await page.click('[type=submit]');
  assert.match(await text(), /short by 90 Dark Matter/);
  assert.equal(await evaluate('calls.at(-1).body.price'), 100);
  assert.equal(await evaluate('calls.at(-1).body.promoCode'), 'free');
  assert.equal(await evaluate('calls.some(x=>x.path.includes("payments"))'), false);
});

test('custom orders require a server quote and fresh consent, including full-balance delivery', async t => {
  const b = await browser();
  t.after(() => b.close());
  const page = await b.tab();
  await page.size(320,740);
  const evaluate = s => page.js(s);
  await evaluate(`(() => {
    document.head.appendChild(document.createElement('style')).textContent = ${JSON.stringify(css)};
    const texts = ${JSON.stringify(words)}, language = 'en-US';
    const t = (k, vars = {}) => (texts[k]?.other || texts[k] || k).replace(/\\{(\\w+)\\}/g, (_, key) => vars[key]);
    const $ = window.q = (s,r=document) => r.querySelector(s), $$ = (s,r=document) => [...r.querySelectorAll(s)];
    const named = (k,fallback) => texts[k] || fallback, numeric = Number, escapeHtml = String, id = encodeURIComponent;
    const icon = () => '', formatNumber = String, jsonBody = JSON.stringify, validateForm = form => form.checkValidity();
    const openDialog = dialog => dialog.showModal(), withButtonLock = (_,fn) => fn();
    const feedback = (form,text) => $('.form-feedback',form).textContent = text;
    const costList = r=>Object.values(r).join(' '), place = () => '[1:2:3]', notify=()=>{}, shell={refresh(){}};
    window.calls = [];
    const send = async (path,body) => {
      calls.push({path,body});
      if (path === '/api/shop/quote') return {...body, quoteId:'q'+calls.length, balance:1200,
        price:body.planetId?1200:body.days*100, premiumPercent:4.25,
        resources:body.planetId?{metal:900,crystal:200,deuterium:20}:null};
      if (window.stale) throw Object.assign(new Error('stale'),{code:'price_changed'});
      return {};
    };
    ${scripts}
    const planets = [1,2].map(id=>({id,name:'Home '+id,metal:30,crystal:20,deuterium:10}));
    const flexShop = {officers:true,boosters:true,packs:true,minDays:1,maxDays:30,shortPremium:20,packMin:200,packMax:2000,packPremium:4};
    const shop = {flexShop,balance:1200};
    const pack = {code:'pack-starter',category:'resource_pack'};
    const pilot = {code:'ad-free',category:'officer'};
    const keys = {sign:order=>({...order,commandId:'command'}),done(){}};
    window.buttons = [flexShopButton(pack,shop,true),flexShopButton(pack,{...shop,balance:99},false),
      flexShopButton(pilot,{...shop,needsTwoFactor:true},false),flexShopButton({...pilot,category:'booster'},shop,false)];
    window.start = isPack => openCustomPurchase(isPack?pack:pilot,{shop,home:{planet:planets[0],planets},keys,reload(){}});
    start(false);
  })()`);
  const pay = () => page.click('[type=submit]');
  assert.equal(await evaluate('buttons[0]+buttons[2]'),'');
  assert.match(await evaluate('buttons[1]'),/disabled/);
  assert.match(await evaluate('buttons[3]'),/Choose duration/);
  await page.click('[data-days="30"]');
  await pay();
  assert.match(await evaluate('q("[data-flex-quote]").textContent'),/short by 1800/);
  await page.click('[data-days="7"]');
  await pay();
  assert.match(await evaluate('q("[data-flex-quote]").textContent'),/4.25%.*500 Dark Matter/s);
  await pay();
  assert.equal(await evaluate('calls.length'),2);
  await page.click('[name=confirmPrice]');
  await page.click('[data-days="1"]');
  assert.equal(await evaluate('!!q("[name=confirmPrice]")'),false);
  await pay();
  await page.click('[name=confirmPrice]');
  await pay();
  assert.deepEqual(await evaluate('calls.at(-1)'),{path:'/api/shop/custom-purchases',body:{item:'ad-free',days:1,price:100,quoteId:'q3',commandId:'command'}});
  assert(await page.until('!document.querySelector("dialog")'));
  await evaluate('start(true)');
  await pay();
  assert.match(await evaluate('q("[data-flex-quote]").textContent'),/Home 1.*930.*0 Dark Matter/s);
  assert.equal(await evaluate('q("dialog").scrollWidth <= q("dialog").clientWidth'),true);
  await evaluate('(q("select").value="2",q("select").dispatchEvent(new Event("change")))');
  assert.equal(await evaluate('!!q("[name=confirmPrice]")'),false);
  await pay();
  await page.click('[name=confirmPrice]');
  await evaluate('window.stale=true');
  await pay();
  assert.deepEqual(await evaluate('calls.at(-1).body'),{item:'pack-starter',planetId:2,price:1200,quoteId:'q6',commandId:'command'});
  assert.equal(await evaluate('!!q("[name=confirmPrice]")'),false);
  assert.match(await evaluate('q(".form-feedback").textContent'),/price has changed/);
  assert.deepEqual(page.errors,[]);
});

test('return shortcuts are limited to the matching credited order and a local product code', () => {
  const storage = new Map();
  const {rememberTopUp,topUpReturn,topUpPack} = new Function('sessionStorage','t','escapeHtml','id','numeric',
    scripts + '\nreturn {rememberTopUp,topUpReturn,topUpPack};')({setItem:(k,v) => storage.set(k,v),getItem:k => storage.get(k)},String,String,encodeURIComponent,Number);
  const order = {reference:'a1',credited:true,status:'paid'};
  rememberTopUp(order,{code:'pilot',cosmetic:true,promoCode:'private'});
  assert.match(topUpReturn(order), /matrix-shop.*resume=pilot/);
  assert.equal(topUpReturn({...order,credited:false}),'');
  assert.equal(topUpReturn({...order,reference:'b1'}),'');
  assert.doesNotMatch([...storage.values()][0],/private/);
  rememberTopUp(order,{code:'../logout',cosmetic:false});
  assert.equal(topUpReturn(order),'');
  assert.equal(topUpPack({providers:[],packs:[]},1),null);
  assert.equal(topUpPack({providers:[{}],packs:[{darkMatter:50,prices:[]}]},1),null);
});

test('planet estimates update cards and open details together and fit a phone', async t => {
  const b = await browser();
  t.after(() => b.close());
  const page = await b.tab();
  await page.size(320, 740);
  const gameplay = read('src/client/gameplay/shared.js');
  const catalog = Object.assign({}, words, JSON.parse(read('locales/en-US/gameplay.json')));
  await page.js(`(async () => {
    document.head.appendChild(document.createElement('style')).textContent = ${JSON.stringify(css)};
    const language = "en-US", texts = ${JSON.stringify(catalog)}, t = key => texts[key] || key;
    const $$ = (s, root=document) => [...root.querySelectorAll(s)], numeric = Number;
    const formatNumber = n => n.toLocaleString('en-US'), escapeHtml = String, formatDuration = String;
    const captureApi = async path => {
      if (path.includes('/shipyard/7/')) return {ok:true, value:[{shipType:'rocketLauncher', stats:{attack:80,shield:20,hull:200}}]};
      return {ok:false};
    };
    ${gameplay}
    ${read('src/client/commerce/shared.js')}
    ${read('src/client/commerce/shop.js')}
    const planet = {id:7, name:'New Terra', metal:987654321, crystal:50000, deuterium:400,
      resources:{energy:{supply:4200, net:100},raidPercent:50}, defences:{rocket_launcher:50}};
    const shop = {items:[{code:'engineer',effects:{energy:10,defence:10}},
      {code:'protection',effects:{protection:50}}, {code:'admiral',effects:{fleet_slots:2, ship_losses:5}}]};
    document.body.innerHTML='<main><div data-shop-example="engineer"></div><div data-shop-example="protection"></div><div data-shop-example="admiral"></div></main><dialog open class="shop-details"><div data-shop-example="engineer"></div></dialog>';
    await loadShopExamples(document.querySelector('main'),shop,{planet,planets:[planet]});
  })()`);
  assert.match(await page.js('document.querySelector("main table").textContent'), /4,200.*4,620/s);
  assert.match(await page.js('document.querySelector("dialog table").textContent'), /4,000.*4,400/s);
  assert.match(await page.js('document.querySelector("[data-shop-example=admiral]").textContent'), /Example/);
  assert.equal(await page.js('document.querySelectorAll("main table").length'), 3);
  assert(await page.js('document.documentElement.scrollWidth <= innerWidth'));
  assert.deepEqual(page.errors, []);
});
