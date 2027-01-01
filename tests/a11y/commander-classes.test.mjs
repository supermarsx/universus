import { test } from 'node:test';
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { browser } from '../admin-configuration/driver.mjs';
import { withFonts } from '../browser-fonts.mjs';

const read = file => readFileSync(new URL('../../crates/app-web-frontend/' + file, import.meta.url), 'utf8');
const overview = read('src/client/gameplay/overview.js');
const css = withFonts(['tokens','base','components','gameplay'].map(style => read('src/styles/' + style + '.css')).join('\n'));

test('only enabled classes appear and a permanent selection needs confirmation', async t => {
  const b = await browser();
  t.after(() => b.close());
  const page = await b.tab();
  await page.size(320,800);
  await page.js(`(() => {
    document.head.appendChild(document.createElement('style')).textContent = ${JSON.stringify(css)};
    const words=${read('locales/en-US/gameplay.json')};
    const t=k=>words[k], escapeHtml=String, $$=(selector,node)=>[...node.querySelectorAll(selector)];
    const root=document.body, listeners={}, shell={refresh(){}}, withButtonLock=(_,run)=>run();
    const confirmAction=async()=>window.proceed, send=async(path,data)=>{window.sent=[path,data.choice]}, reload=()=>{};
    ${overview.slice(overview.indexOf('  function specializationPanel'),overview.indexOf('  async function loadOverview'))}
    window.showClasses=state=>{
      root.innerHTML=specializationPanel(state);
      ${overview.slice(overview.indexOf("      $$('[data-specialize]'"),overview.indexOf("      $('[data-season-pass]'"))}
      return [...document.querySelectorAll('button')].map(button=>button.dataset.specialize);
    };
  })()`);
  assert.deepEqual(await page.js('showClasses({})'), []);
  assert.deepEqual(await page.js('showClasses({allianceEnabled:true})'), []);
  assert.deepEqual(await page.js('showClasses({allianceEnabled:true,founder:true})'), ['trader','warrior','researcher']);
  assert.deepEqual(await page.js('showClasses({playerEnabled:true,player:"general"})'), []);
  assert.deepEqual(await page.js('showClasses({playerEnabled:true})'), ['collector','general','discoverer']);
  assert.ok(await page.js('document.documentElement.scrollWidth <= innerWidth'));
  await page.click('[data-specialize=general]');
  assert.equal(await page.js('Boolean(window.sent)'), false);
  await page.js('window.proceed=true');
  await page.click('[data-specialize=general]');
  assert.deepEqual(await page.js('window.sent'), ['/api/marketplace/classes','general']);
  assert.deepEqual(page.errors, []);
});
