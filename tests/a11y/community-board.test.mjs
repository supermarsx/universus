import { test } from 'node:test';
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { browser } from '../admin-configuration/driver.mjs';

const read = file => readFileSync(new URL('../../crates/app-web-frontend/src/' + file, import.meta.url), 'utf8');
const css = ['tokens', 'base', 'components', 'gameplay'].map(name => read('styles/' + name + '.css')).join('\n');
const core = read('client/core.js');
const galaxy = read('client/gameplay/galaxy.js');

test('only canonical, resolved player and alliance IDs link inside monospace profiles', async t => {
  const b = await browser();
  t.after(() => b.close());
  const page = await b.tab();
  await page.size(320, 740);
  const art = '\n   /\\   \n  /__\\\n\t   \n' + '='.repeat(128);
  const content = art + '\n<img src=x> [go](https://example.org) [[player:1]] [[player:1]] [[alliance:2]] [[player:3]] [[player:4]] [[player:01]] [[alliance:4/]]';
  const result = await page.js(`(async () => {
    document.head.appendChild(document.createElement('style')).textContent = ${JSON.stringify(css)};
    ${core.slice(core.indexOf('const escapeHtml'), core.indexOf('const numeric'))}
    ${read('client/social/community.js')}
    const calls = [];
    const captureApi = async path => {
      calls.push(path);
      if (path === '/api/users/1/profile') return { ok:true, value:{id:1, username:'<img>'} };
      if (path === '/api/alliances/2') return { ok:true, value:{id:2, tag:'ACT'} };
      return {ok:path.endsWith('4/profile'), value:{id:5,username:'other'}};
    };
    document.body.innerHTML = communityText(${JSON.stringify(content)});
    await wireCommunityText(document.body);
    const pre = document.querySelector('pre');
    return [pre.textContent, document.images.length, Array.from(document.links, a => a.getAttribute('href')), calls.length,
      pre.scrollWidth > pre.clientWidth, document.documentElement.scrollWidth <= innerWidth];
  })()`);
  assert.ok(result[0].startsWith(art));
  assert.ok(result[0].includes('@<img> @<img> [ACT] [[player:3]] [[player:4]]'));
  assert.deepEqual(result.slice(1), [0, ['/players?id=1','/players?id=1','/alliance?id=2'],4,true,true]);
});

test('one system per group, with separate moon queues and public neighbours', () => {
  const env = {
    t: key => key, numeric: Number, escapeHtml: String, icon: String, id: String, worldName: () => 'Ocean',
    globe: () => '', queuePortrait: o => '[photo-' + o.item + ']', formatNumber: String, tipText: () => '', galaxyPlayer: o => o.occupant,
    place: o => String(o.position), placeKey: o => String(o.position), techName: String, buildingName: String, unitName: String
  };
  const render = new Function(...Object.keys(env), galaxy.slice(galaxy.indexOf('function colonyBoard'), galaxy.indexOf('// --- Maps')) + 'return colonyBoard;')(...Object.values(env));
  const body = {id:'1',galaxy:1,system:2,position:4,name:'Home'};
  const html = render([body, {...body,id:'2',position:7}], [{...body,id:1,planetId:1,name:'Rock'}], [{galaxy:1,stars:'AG'}],
    { neighbors:[{...body,occupant:'Neighbor'}], orders:[
      {planet:1,kind:'buildings',item:'Mine',status:'queued',ends:300},
      {moon:1,kind:'shipyard',item:'Probe',amount:3,status:'paused'}
    ] });
  assert.equal(html.match(/colony-system/g).length,1);
  assert.equal(html.match(/colony-site/g).length,3);
  assert.equal(html.match(/Neighbor/g).length,1);
  assert.match(html,/star_g/);
  assert.match(html,/buildings.*?\[photo-Mine\]Mine.*data-ends="300000"/);
  assert.match(html,/Rock[\s\S]*Probe × 3.*gameplay.paused/);
});
