import { test } from 'node:test';
import { readFileSync } from 'node:fs';
import assert from 'node:assert/strict';
import { browser } from '../admin-configuration/driver.mjs';
import { withFonts } from '../browser-fonts.mjs';

const read = f=>readFileSync(new URL('../../crates/app-web-frontend/'+f,import.meta.url),'utf8');
const css=withFonts(['tokens','base','components','gameplay'].map(n=>read('src/styles/'+n+'.css')).join('\n'));
const source=read('src/client/gameplay/buildings.js');
const fields=source.match(/<section class="panel fields-panel.*?<\/section>/)[0];

test('fields and production stay compact next to long queues on narrow and wide layouts',async t=>{
  const chrome=await browser();
  t.after(()=>chrome.close());
  const tab=await chrome.tab();
  await tab.js(`(()=>{
    document.head.innerHTML='<meta name="viewport" content="width=device-width, initial-scale=1">';
    document.head.appendChild(document.createElement('style')).textContent=${JSON.stringify(css)};
    let language,words;
    const t=(k,params={})=>words[k].replace(/\\{(\\w+)\\}/g,(_,name)=>params[name]);
    const escapeHtml=String,numeric=Number,icon=()=>'<i class="icon"></i>';
    const ruleKey=field=>field.replace(/[A-Z]/g,c=>'_'+c.toLowerCase());
    const unitName=k=>t('gameplay.unit.'+ruleKey(k)), buildingName=k=>t('gameplay.building.'+ruleKey(k));
    ${source.match(/function buildingProduction\([\s\S]*?\n  \}/)[0]}
    ${read('src/client/page_head.js').match(/function fieldShare\([\s\S]*?\n  \}/)[0]}
    window.show=(lang,texts,full)=>{
      language=lang; words=texts;
      const planet={fieldsUsed:full?188:64,fieldsMax:188};
      const output={visible:['metalMine','crystalMine','deuteriumSynthesizer','solarPlant','fusionReactor','solarSatellite'],values:{crystalMine:60}};
      const box=\`${fields}\`;
      document.body.innerHTML='<div class="play-top building-summary"><section class="panel" style="height:360px">'+t('gameplay.buildings.queue')+'</section>'+buildingProduction(output)+box+'</div>';
    };
  })()`);
  for(const [width,lang] of [[320,'de-DE'],[390,'pt-PT'],[800,'fr-FR'],[1100,'es-ES'],[1220,'it-IT'],[1400,'en-US']]){
    const words=JSON.parse(read('locales/'+lang+'/gameplay.json'));
    await tab.size(width,840,width<500);
    for(const full of [true,false]){
      await tab.js(`show('${lang}',${JSON.stringify(words)},${full})`);
      await tab.js('document.fonts.ready.then(()=>true)');
      const result=await tab.js(`(()=>{
        const f=document.querySelector('.fields-panel'),p=document.querySelector('.production-summary');
        return [f.offsetHeight,p.offsetHeight,document.documentElement.scrollWidth,
          f.querySelector('progress').value,p.querySelectorAll('dd').length,p.querySelector('[data-output]').offsetHeight];
      })()`);
      const [fh,ph,wide,used,count,control]=result;
      if(width>=768) assert.ok(await tab.js('document.querySelector(".fields-panel").offsetWidth<=240 && document.querySelector(".production-summary").offsetWidth<=304'));
      if(full) assert.equal(await tab.js('document.querySelector(".fields-panel.is-full .field-hint").innerText'),words['gameplay.buildings.fields_full']);
      if(width>=1088) {
        assert.equal(fh,ph,lang+' adjacent cards');
        assert.ok(await tab.js(`(() => {
          const fields=document.querySelector('.fields-panel'), production=document.querySelector('.production-summary');
          return fields.offsetTop===production.offsetTop && [fields,production].every(card=>card.scrollHeight<=card.clientHeight+1);
        })()`));
        assert.ok(await tab.js(`(() => {
          const fields=document.querySelector('.fields-panel'), production=document.querySelector('.production-summary');
          const queue=production.previousElementSibling;
          queue.style.height='auto';
          production.querySelectorAll('dl > div:not(:first-child)').forEach(item=>item.remove());
          const height=production.offsetHeight;
          queue.style.height='650px';
          return fields.offsetHeight===height && production.offsetHeight===height &&
            [fields,production].every(card=>card.scrollHeight<=card.clientHeight+1);
        })()`),lang+' a long queue must not stretch either card');
      } else assert.ok(fh<=150,lang+' stacked fields height');
      assert.ok(ph<=275&&wide<=width&&control>=32,lang+' '+result);
      assert.equal(used,full?188:64);
      assert.equal(count,6);
    }
  }
  assert.deepEqual(tab.errors,[]);
});
