import { test } from 'node:test';
import { readFileSync } from 'node:fs';
import assert from 'node:assert/strict';
import { browser } from '../admin-configuration/driver.mjs';

const read = file => readFileSync(new URL('../../crates/app-web-frontend/src/client/' + file + '.js', import.meta.url), 'utf8');
test('fleet commands update existing controls and ignore out-of-order results', async t => {
  const b = await browser();
  t.after(() => b.close());
  const tab = await b.tab();
  await tab.js(`(() => {
    const $=(key,root=document)=>root.querySelector(key);
    const $$=(key,root=document)=>[...root.querySelectorAll(key)];
    const root=document.body, page={root}, shell={refresh(){}}, issued=[];
    const send=async path=>issued.push(path), t=String, id=String, confirmAction=async()=>true;
    const startCountdowns=()=>{}, soon=()=>{}, notify=({tone,text})=>{if(tone!=='good')throw Error(text);};
    ${read('core').match(/function describeFocus\([\s\S]*?function restoreFocus\([\s\S]*?\n  \}/)[0]}
    ${read('gameplay/fleet')}
    ${read('gameplay/joint')}
    const html = text => '<ul><li class="movement" data-fleet="3">'+text+'<button data-details="3">Info</button></li></ul><details><summary>History</summary></details>';
    root.innerHTML='<div id="fleet-movements">'+html('initial')+'</div><form><input data-ship="cruiser" type="number" value="2"></form>';
    root._fleet={updateRules(){},drawCounts(){},checkGroup(){}};
    window.kept=$('[data-details]');
    window.draft=$('input');
    draft.value=9;draft.focus();
    $('details').open=true;
    const snapshot=text=>({fleets:[{fleetId:'3',status:'returning',totalShips:4,phaseDueAt:200}],attacks:[],groups:[],past:[],rules:{},places:[],text});
    fleetState=async()=>snapshot('posted');
    window.act=async()=>{await recallFleet('3');await openJointAttack('3');await declineJointAttack('9');return issued};
    window.race=async()=>{
      let end;
      fleetState=()=>new Promise(resolve=>{end=resolve});
      const old=refreshFleet(root);
      fleetState=async()=>snapshot('latest');
      await refreshFleet(root);
      end(snapshot('old'));
      await old;
    };
    window.patch=()=>{
      root.innerHTML='<div data-homeworld><canvas></canvas></div><div data-player-events>Event</div><form id="rename-planet-form"><input></form><p>Old</p>';
      const canvas=$('canvas'), name=$('input');name.value='My planet';name.focus();
      patchFlightBoard(root,'<div data-homeworld></div><div data-player-events hidden></div><form id="rename-planet-form"><input></form><p>New</p>');
      return [canvas.isConnected,document.activeElement===name,name.value,$('[data-player-events]').textContent,$('p').textContent];
    };
  })()`.replace(/const movementPanels = [\s\S]*?\n  };/, 'const movementPanels=({text})=>html(text);'));
  assert.deepEqual(await tab.js('act()'), ['/api/fleet/3/recall','/api/acs','/api/acs/9/decline']);
  await tab.js('race()');
  assert.deepEqual(await tab.js('[kept.isConnected,document.activeElement===draft,draft.value,document.querySelector("details").open,document.querySelector("li").textContent]'),[true,true,'9',true,'latestInfo']);
  assert.deepEqual(await tab.js('patch()'),[true,true,'My planet','Event','New']);
  assert.deepEqual(tab.errors, []);
});
