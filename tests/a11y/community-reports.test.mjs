import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { test } from 'node:test';
import { browser } from '../admin-configuration/driver.mjs';

const read = file => readFileSync(new URL('../../crates/app-web-frontend/' + file, import.meta.url), 'utf8');
const css = ['tokens', 'base', 'components', 'shell', 'gameplay', 'social'].map(name => read('src/styles/' + name + '.css')).join('\n');
const scripts = ['picker', 'social/shared', 'social/community', 'social/players', 'social/alliance']
  .map(name => read('src/client/' + name + '.js')).join('\n');
const words = JSON.parse(read('locales/en-US/social.json'));
const send = read('src/client/gameplay/shared.js').split('\n').find(line => line.includes('const send ='));

test('report dialogs keep the reason and note while the player or alliance subject changes', async t => {
  const chrome = await browser();
  t.after(() => chrome.close());
  const page = await chrome.tab();
  await page.size(360, 800);
  await page.js(`(async () => {
    document.head.appendChild(document.createElement('style')).textContent = ${JSON.stringify(css)};
    document.body.innerHTML = '<main></main>';
    const $ = (s, r = document) => r.querySelector(s), $$ = (s, r = document) => Array.from(r.querySelectorAll(s));
    const language = 'en-US', texts = ${JSON.stringify(words)}, t = (key, vars) => String(texts[key] || key).replace('{name}',vars?.name || '');
    const escapeHtml = s => String(s).replaceAll('&', '&amp;').replaceAll('<', '&lt;').replaceAll('>', '&gt;');
    const meta = () => '';
    ${read('src/client/tooltip.js').split('\n').find(line => line.includes('const tipText ='))}
    ${read('src/client/components.js').match(/const icon = [\s\S]*?\n  };/)[0]}
    const playerName = escapeHtml, emptyState = String, dataTable = () => '', SCORE_KINDS = [], scoreName = String;
    const loading = () => {}, finish = loading, loadRelationships = loading, notify = loading, failure = (_, e) => { throw e; };
    const numeric = Number, validateForm = form => form.checkValidity(), withButtonLock = (_, f) => f(), openDialog = d => d.showModal();
    const feedback = (form, message) => { $('.form-feedback', form).textContent = message; };
    const jsonBody = JSON.stringify, query = () => new URLSearchParams('id=8'), formatNumber = String, id = String;
    window.sent = [];
    const captureApi = async () => ({ok:true,value:[]});
    const ask = async path => {
      if (path !== '/api/users/8/profile-view') throw Error(path);
      window.counted = path;
    };
    const api = async (path, opts) => {
      if (opts?.method) { sent.push({path,method:opts.method,body:JSON.parse(opts.body)}); return {}; }
      if (path === '/api/users/me') return {id:7,username:'Ada'};
      if (path === '/api/users/8/profile?intel=true') return {id:8, username:'Mira', badges:[], bio:window.blank ? '' : 'Hello'};
      if (path === '/api/alliances/37') return {id:37, name:'Stars', tag:'ST', description:'Explore'};
      if (path === '/api/alliances/37/members' || path === '/api/alliance/my-applications') return [];
      throw Error(path);
    };
    ${send}
    ${scripts}
    window.profile = () => loadPlayer($('main'));
    window.alliance = () => showOtherAlliance($('main'), 37, null, loading);
    await profile();
  })()`);

  const expected = [];
  async function open(selector, initial, kinds) {
    const name = initial === 'player_bio' ? words['social.report.bio_action']
      : initial === 'alliance_text' ? words['social.report.open'] + ' · Stars' : words['social.report.name'];
    assert.deepEqual(await page.js(`(() => {
      const button = document.querySelector('${selector}');
      return [button.ariaLabel, button.dataset.tip, button.textContent, !!button.querySelector('svg.i-flag[aria-hidden=true]'),
        button.offsetWidth >= 32 && button.offsetWidth <= 44];
    })()`), [name, name, '', true, true]);
    await page.click(selector);
    assert.deepEqual(await page.js(`(() => {
      const field = document.querySelector('dialog[open] #report-subject');
      return [field.labels[0].textContent,field.value,Array.from(field.options, o => [o.value,o.label])];
    })()`), [words['social.report.subject'], initial, kinds.map(([kind, label]) => [kind,words[label]])]);
    assert.ok(await page.js('document.querySelector("#report-reason").required && !document.querySelector("dialog form").checkValidity()'));
    assert.ok(await page.js('document.querySelector("dialog").scrollWidth <= document.querySelector("dialog").clientWidth'));
    await page.set('#report-reason','harassment');
    await page.set('#report-note','  Line one\nLine two  ');
  }
  async function submit(kind, targetId) {
    assert.deepEqual(await page.js('Array.from(new FormData(document.querySelector("dialog form")).values())'),
      [kind,'harassment','  Line one\nLine two  ']);
    await page.click('dialog button[type=submit]');
    assert.ok(await page.until('!document.querySelector("dialog")', 1500));
    expected.push({ path:'/api/player-reports', method:'POST', body:{ kind, targetId, reason:'harassment', note:'Line one\nLine two' } });
    assert.deepEqual(await page.js('sent'), expected);
  }

  const player = [['player_profile','social.report.profile'], ['player_name','social.report.username'], ['player_bio','social.profile.bio']];
  await open('[data-report]', 'player_profile', player);
  await page.click('#report-subject');
  await page.key('ArrowDown');
  await page.key('Enter');
  await submit('player_name', 8);
  await open('[data-report-bio]', 'player_bio', player);
  await submit('player_bio', 8);
  await page.js('window.blank = true, profile()');
  assert.equal(await page.js('document.querySelector("[data-report-bio]")'), null);
  await open('[data-report]', 'player_profile', player.slice(0,2));
  await submit('player_profile', 8);

  await page.size(1100, 900);
  await page.js('alliance()');
  const alliance = [['alliance_text','social.report.alliance'], ['alliance_name','social.report.tag']];
  await open('[data-report]', 'alliance_text', alliance);
  await page.click('#report-subject');
  await page.click('.field-menu [role=option][aria-selected=false]');
  await submit('alliance_name', 37);
  await open('[data-report]', 'alliance_text', alliance);
  await submit('alliance_text', 37);
});
