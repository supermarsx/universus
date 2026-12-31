import { test } from 'node:test';
import { readFileSync } from 'node:fs';
import assert from 'node:assert/strict';
import { browser } from '../admin-configuration/driver.mjs';
import { withFonts } from '../browser-fonts.mjs';

const read = (file, encoding='utf8') => readFileSync(new URL('../../crates/app-web-frontend/' + file, import.meta.url), encoding);
const script = name => read('src/client/' + name + '.js');
const css = withFonts(['tokens','base','components','gameplay','shop_art','social']
  .map(name => read('src/styles/' + name + '.css')).join('\n'))
  .replace('static:shop-avatars.webp','data:image/webp;base64,'+read('static/art/shop-avatars.webp','base64'));

test('Matrix cards keep artwork, availability and actions legible across devices', async t => {
  const b = await browser();
  t.after(() => b.close());
  const tab = await b.tab();
  await tab.js(`(() => {
    document.head.innerHTML='<meta name="viewport" content="width=device-width, initial-scale=1">';
    document.head.appendChild(document.createElement('style')).textContent=${JSON.stringify(css)};
    document.body.innerHTML='<main data-view="matrix-shop"><ul class="order-grid" data-matrix-grid></ul></main>';
    let texts;
    const escapeHtml=String, numeric=Number, named=(key,value)=>texts[key]||value, icon=()=>'<i class="icon"></i>', formatNumber=String;
    const t=(key,data)=> (texts[key]?.other || texts[key] || key).replace(/\\{(\\w+)\\}/g,(_,name)=>data[name]);
    const isMoment=()=>false;
    const $$=(s,r=document)=>Array.from(r.querySelectorAll(s));
    const fieldHtml=()=>'', formDialog=({fields,opened})=>{
      const dialog=document.createElement('dialog');
      dialog.className='wide-dialog';
      dialog.innerHTML='<form>'+fields+'</form>';
      document.body.append(dialog);
      dialog.showModal();
      opened(dialog.querySelector('form'));
    };
    ${script('gameplay/details').match(/function showShopDetails\([\s\S]*?\n  \}/)[0]}
    ${script('components').match(/const statusChip = .*/)[0]}
    ${script('gameplay/details').match(/const isThing =[\s\S]*?escapeHtml\(name\)\);/)[0]}
    ${script('gameplay/shared').match(/function orderCard\([\s\S]*?\n  \}/)[0]}
    ${script('commerce/shared')}
    ${script('commerce/matrix-shop')}
    wirePurchasePrice=()=>({});
    window.tryTheme = () => {
      const item={kind:'theme',code:'spring-dark',price:1000,rarity:'legendary',unlocked:true};
      const grid=document.querySelector('ul');
      grid.innerHTML=cosmeticCard(item);
      const card=grid.firstElementChild;
      card.querySelector('[data-cosmetic]').onclick=()=>openCosmetic(item,5000);
      card.querySelector('[data-thing]').onclick=()=>{
        const dialog=document.createElement('dialog');
        dialog.className='thing-window';
        document.body.append(dialog);
        showShopDetails(dialog,card,'','',card.querySelector('.shop-specs'));
        dialog.showModal();
      };
      wireThemePreviews(grid);
      return !!card.querySelector('[data-theme-preview]') && !skinPreview('arbitrary-dark') &&
        !skinPreview('spring-dark extra');
    };
    window.draw = words => {
      texts=words;
      const base = {kind:'avatar',price:1200,rarity:'epic',unlocked:true};
      for (const owned of [true,false]) {
        const sample=document.createElement('ul'), dialog=document.createElement('dialog');
        sample.innerHTML=cosmeticCard({...base,kind:'ship_skin',code:'neon-fleet-trail',owned});
        const card=sample.firstElementChild;
        if (card.querySelector('.neon-preview')) return false;
        showShopDetails(dialog,card,'','',card.querySelector('.shop-specs'));
        if (dialog.querySelectorAll('.neon-preview').length!==1) return false;
      }
      const items=[
        {code:'voidwhale-avatar',stockRemaining:9,stockLimit:25},
        {code:'archivist-avatar',unlocked:false,matrixLevel:12},
        {code:'catpilot-avatar',owned:true,stockRemaining:0,stockLimit:25},
        {code:'eclipse-avatar',owned:true,stockRemaining:7,stockLimit:25},
        {code:'spore-avatar',stockRemaining:0,stockLimit:25},
        {code:'doomer-avatar',sale:{price:750,regularPrice:1200}}
      ];
      document.querySelector('ul').innerHTML=items.map(row=>cosmeticCard({...base,...row},'catpilot-avatar')).join('');
      window.tiles=[...document.querySelectorAll('li')];
      for (const [index,left] of [[2,0],[3,7]]) {
        const card=tiles[index], dialog=document.createElement('dialog');
        showShopDetails(dialog,card,'','',card.querySelector('.shop-specs'));
        const label = t('commerce.limited',{left,total:25});
        if (!card.textContent.includes(label) || !dialog.textContent.includes(label) || dialog.querySelector('[data-shop-continue]')) return false;
      }
      return ['badge','theme','ship_skin','fleet_beam','decoration'].every(kind=>{
        const item={...base,kind,code:'example',stockRemaining:3,stockLimit:10};
        const html=cosmeticCard(item);
        const empty={...item,stockRemaining:0};
        openCosmetic(empty);
        const owned=cosmeticCard({...item,owned:true});
        return owned.includes(t('commerce.limited',{left:3,total:10})) && !owned.includes('data-cosmetic') &&
          html.includes(t('commerce.limited',{left:3,total:10})) && html.includes('data-cosmetic') &&
          !cosmeticCard(empty).includes('data-cosmetic') && cosmeticCard(empty).includes(t('commerce.sold_out'));
      });
    };
  })()`);
  for (const [width,language] of [[320,'de-DE'],[768,'fr-FR'],[1190,'en-US']]) {
    await tab.size(width,850,width<500);
    const words = Object.assign({},...['shell','commerce','account','gameplay'].map(area=>JSON.parse(read('locales/'+language+'/'+area+'.json'))));
    assert.ok(await tab.js('draw('+JSON.stringify(words)+')'));
    await tab.js('document.fonts.ready.then(()=>true)');
    assert.ok(await tab.js(`(() => {
      const price = tiles[0].querySelector('.premium-price .amount');
      return parseFloat(getComputedStyle(price).fontSize) <= 0.875 * parseFloat(getComputedStyle(document.documentElement).fontSize)
        && price.scrollWidth <= price.clientWidth + 1;
    })()`));
    assert.deepEqual(await tab.js(`tiles.map(node=>!!node.querySelector('[data-cosmetic]'))`),[true,false,false,false,false,true]);
    assert.ok(await tab.js(`!!tiles[1].querySelector('.order-reason') && !!tiles[1].querySelector('a') && !!tiles[2].querySelector('[data-off]') && !!tiles[3].querySelector('[data-wear]')`));
    const metrics = await tab.js(`tiles.map(tile=>{
      const rect=tile.getBoundingClientRect(), art=tile.querySelector('.shop-art').getBoundingClientRect();
      return {right:rect.right, top:rect.top, size:art.width, action:tile.querySelector('.order-action').getBoundingClientRect().bottom,
        fits:tile.scrollWidth<=tile.clientWidth+1&&art.width===art.height};
    })`);
    for (const row of metrics) {
      assert.ok(row.right<=width+1 && row.size>=160 && row.fits, JSON.stringify(row));
      assert.ok(metrics.every(next=>next.top!==row.top || Math.abs(next.action-row.action)<1));
    }
    await tab.js('tiles[0].hidden=true');
    assert.equal(await tab.js('tiles[0].offsetHeight'),0);
  }
  await tab.size(320,800,true);
  assert.ok(await tab.js('tryTheme()'));
  await tab.click('[data-theme-preview]');
  const check = selector => tab.js(`!!document.querySelector(${JSON.stringify(selector)})`);
  assert.ok(await check('dialog[open].swatch-spring-dark'));
  await tab.click('dialog[open] [data-try-palette="1"]');
  assert.ok(await check('dialog[open].swatch-spring-light'));
  assert.equal(await check('html[class*="swatch"],body[class*="swatch"]'),false);
  await tab.click('dialog[open] [data-try-palette="2"]');
  assert.equal(await check('dialog[class*="swatch"]'),false);
  await tab.click('[data-shop-continue]');
  assert.ok(await check('dialog.wide-dialog[open].swatch-spring-dark'));
  await tab.click('dialog[open] [data-try-palette="1"]');
  assert.ok(await check('dialog.wide-dialog[open].swatch-spring-light'));
  assert.ok(await tab.js('Array.from(document.querySelectorAll("dialog[open] .matrix-sample button")).every(x=>x.getBoundingClientRect().right<=320)'));
  await tab.key('Escape');
  assert.ok(await tab.until('!document.querySelector("dialog[open],dialog[class*=swatch]")'));
  assert.deepEqual(tab.errors, []);
});
