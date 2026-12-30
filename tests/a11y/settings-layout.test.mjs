import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { test } from 'node:test';
import { browser } from '../admin-configuration/driver.mjs';

const read = path => readFileSync(new URL('../../crates/app-web-frontend/src/' + path, import.meta.url), 'utf8');
const css = ['tokens', 'base', 'components', 'space', 'account', 'gameplay'].map(name => read('styles/' + name + '.css')).join('\n');
const profile = read('client/account/profile.js');
const languages = { 'en-US':'English', 'fr-FR':'Français', 'de-DE':'Deutsch', 'pt-PT':'Português', 'it-IT':'Italiano', 'es-ES':'Español' };

test('language row, six flags, Save and queue tabs fit at phone and desktop sizes', async t => {
  const chrome = await browser();
  t.after(() => chrome.close());
  for (const native of [false, true]) {
    const page = await chrome.tab();
    await page.js(`(async () => {
      document.head.innerHTML = '<meta name="viewport" content="width=device-width,initial-scale=1">';
      document.head.appendChild(document.createElement('style')).textContent = ${JSON.stringify(css + (native ? read('styles/picker.css') : ''))};
      document.body.className = 'app';
      document.body.innerHTML = '<main><div class="settings-frame"><div class="account-view"></div></div><div class="panel queue-panel">Queue</div><div class="tabs"></div></main><div class="languages" hidden></div>';
      const $ = (s, root=document) => root.querySelector(s), $$ = (s, root=document) => [...root.querySelectorAll(s)];
      const languages = ${JSON.stringify(languages)};
      for (const [tag, name] of Object.entries(languages)) {
        const button = document.createElement('button');
        button.name = 'lang'; button.value = tag; button.textContent = name;
        button.onclick = () => window.chosen = tag;
        $('.languages').append(button);
      }
      for (const caption of ['Technologies', 'Arbre technologique', 'File de construction', 'Historique']) {
        const button = document.createElement('button');
        button.className = 'tab'; button.textContent = caption;
        $('.tabs').append(button);
      }
      const language = 'fr-FR', t = k => ({'account.save':'Enregistrer','account.language.label':'Langue'})[k] || '…';
      const loading = () => {}, finish = loading, loadAccountAvatars = loading, keyboardNavigation = { settings: loading };
      const api = async (path, request) => request ? window.saved = [path,request.method,request.body.language] : {household:[],id:1};
      const escapeHtml = String, jsonBody = v => v, emptyState = () => '', accountField = emptyState;
      const loadHandovers = loading, meta = () => '/icons.svg';
      ${read('client/components.js').match(/const icon = [\s\S]*?\n  };/)[0]}
      const FORM_FEEDBACK = '<p class="form-feedback" role="status"></p>';
      const onSubmit = (form, _, cb) => form.onsubmit = e => { e.preventDefault(); cb(form); };
      ${profile.slice(profile.indexOf('async function loadAccount(root)'),profile.indexOf('// --- How the player'))}
      await loadAccount($('.account-view'));
      ${native ? '' : read('client/picker.js')}
      window.flags = selector => [...new Set($$(selector).map(el => getComputedStyle(el, '::before').backgroundImage))];
    })()`);
    for (const width of [320, 375, 1024]) {
      await page.size(width, 760, false);
      const issues = await page.js(`(() => {
        const $ = s => document.querySelector(s), box = s => $(s).getBoundingClientRect();
        const errors = [], save = box('[data-language] button'), select = box('#language');
        if (select.right > save.left || Math.abs(select.top+select.height/2-save.top-save.height/2) > 1 || save.right > box('.language-panel').right) errors.push('save');
        if (box('.tabs').top - box('.queue-panel').bottom < 8 || getComputedStyle($('.tabs')).boxShadow !== 'none') errors.push('gap');
        const tabs = [...document.querySelectorAll('.tab')].map(tab => tab.getBoundingClientRect());
        if (tabs.some((a,i) => a.right > innerWidth || tabs.slice(i+1).some(b => a.right>b.left && a.bottom>b.top))) errors.push('tabs');
        return errors;
      })()`);
      assert.deepEqual(issues, [], JSON.stringify({width,native,issues}));
    }
    const marks = await page.js(native ? 'flags("#language option")' : '(document.querySelector("#language").click(),flags(".field-menu .locale-flag"))');
    assert.equal(marks.length, 6);
    assert.ok(!marks.includes('none'));
    if (!native) {
      await page.js('document.querySelector(\'.field-menu .locale-flag[lang="it-IT"]\').click()');
      assert.equal(await page.js('document.querySelector(".language-choice > span").lang'), 'it-IT');
      await page.js('document.querySelector("[data-language] button").click()');
      assert.deepEqual(await page.js('[window.saved,window.chosen]'), [['/api/account/language','PUT','it-IT'],'it-IT']);
    }
  }
});
