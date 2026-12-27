import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { test } from 'node:test';
import { browser } from './driver.mjs';

const read = file => readFileSync(new URL('../../crates/' + file, import.meta.url), 'utf8');
test('staff can select filtered achievements and edit a picture and localized copy', async t => {
  const chrome = await browser();
  t.after(() => chrome.close());
  const tab = await chrome.tab();
  await tab.js(`(() => {
    const texts = ${read('app-admin-web/locales/en-US/configuration.json')};
    const language = 'en-US', t = k => texts[k] || k, escapeHtml = String, formatNumber = String;
    const $ = (s,root=document) => root.querySelector(s), $$ = (s,root=document) => Array.from(root.querySelectorAll(s));
    const page = {root:document.body}, withButtonLock = (_,fn) => fn(), openDialog = d => d.showModal();
    const reasonField = id => '<input id="'+id+'">', feedback = () => {}, fieldError = () => {};
    const fieldProblem = input => input.validity.valid ? '' : 'invalid';
    const entryName = (_,e) => e.name || e.code, pretty = String, statusChip = String, boostName = String;
    const dataTable = ({rows,columns}) => rows.map(e => columns.map(c => c.html?.(e) || '').join('')).join('');
    const registerView = (_,fn) => window.start = fn;
    ${read('app-web-frontend/src/client/social/badge_art.js')}
    ${read('app-admin-web/src/client/configuration/common.js')}
    ${read('app-admin-web/src/client/configuration/achievements.js')}
    loadPanel = (root,read,show) => show([1,2,3].map(id => ({
      id, code:'item'+id, active:id!==2, secret:id!==3, threshold:1, points:5, name:'Test '+id, description:'Details',statistic:'ships'
    })),1,()=>{});
    changeSomething = opts => {window.opts=opts;openEditor(opts)};
    start(document.body);
  })()`);
  const result = await tab.js(`(() => {
    const state = document.querySelector('[data-state]');
    state.value='secret';
    state.dispatchEvent(new Event('change'));
    document.querySelector('[data-all]').click();
    document.querySelector('[data-act=disable]').click();
    return opts.request().body;
  })()`);
  assert.deepEqual(result, {ids:[1],active:false});
  await tab.js("document.querySelector('dialog').close()");
  await tab.until("!document.querySelector('dialog')");
  await tab.click('[data-act=change]');
  assert(await tab.until("!!document.querySelector('dialog[open]')"));
  assert.equal(await tab.js("document.querySelectorAll('dialog [data-art-choice]').length"),32);
  await tab.js(`document.querySelector('[data-art-choice=moonrise]').click(),
    document.querySelector('#edit-title-de-DE').value='Mond',
    document.querySelector('[data-edit]').requestSubmit()`);
  assert.equal(await tab.js("document.activeElement.id"),'edit-about-de-DE');
  await tab.js(`document.querySelector('#edit-about-de-DE').value='Ein Mond',
    document.querySelector('[data-edit]').requestSubmit()`);
  assert.equal(await tab.js("document.querySelector('[data-review]').hidden"),false);
  assert.equal(await tab.js("document.querySelector('[data-art-choice=moonrise]').ariaPressed"),'true');
  assert.deepEqual(tab.errors, []);
});
