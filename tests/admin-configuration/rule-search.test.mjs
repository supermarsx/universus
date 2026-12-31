import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import test from 'node:test';
import { browser } from './driver.mjs';

const source = name => readFileSync(new URL(
  '../../crates/app-admin-web/src/client/configuration/' + name + '.js', import.meta.url
), 'utf8');

test('rule search formats once per dialog, keeps identical results and isolates universe changes', async t => {
  const chrome = await browser();
  t.after(() => chrome.close());
  const tab = await chrome.tab();
  const result = await tab.js(`(() => {
    let constructed = 0, formatted = 0;
    const language = 'de-DE', FIELD_TYPES = {}, registerView = () => {}, t = key => key;
    const Intl = { NumberFormat: class extends window.Intl.NumberFormat {
      constructor(...args) { super(...args); constructed++; }
      format(value) { formatted++; return super.format(value); }
    } };
    const $ = (s, r = document) => r.querySelector(s), $$ = (s, r) => [...r.querySelectorAll(s)];
    const escapeHtml = text => String(text).replaceAll('<', '&lt;');
    ${source('game')}
    ${source('player_events')}
    function open(value, count) {
      document.body.innerHTML = '<select id="edit-audience"><option value="all"></option></select>' +
        '<div id="edit-ruleOverrides"><input data-rule-search><div data-rule-picker></div><div data-rule-list></div></div>';
      wireEventRules(document.body, Array.from({length:count}, (_, index) => ({
        name: 'Production <b>' + index, key:'rule_' + index, group:'Economy', description:'Output',
        dataType:'number', value
      })));
    }
    const filter = value => {
      const input = $('[data-rule-search]');
      input.value = value;
      input.dispatchEvent(new Event('input'));
      return $('[data-pick-rule]');
    };
    open('1.25', 200);
    const first = filter('ou');
    const stable = first === filter('OUTPUT');
    const label = first.textContent;
    const narrow = filter('rule_199').dataset.pickRule;
    const empty = !filter('unmatched');
    filter('');
    const escaped = !$('[data-rule-picker] b');
    open('3.5', 1);
    const current = filter('production').textContent;
    return { constructed, formatted, stable, label, narrow, empty, escaped, current };
  })()`);
  assert.deepEqual(result, {
    constructed: 1, formatted: 201, stable: true,
    label: '+ Production <b>0 · 1,25rule_0', narrow: '199', empty: true, escaped: true,
    current: '+ Production <b>0 · 3,5rule_0'
  });
  assert.deepEqual(tab.errors, []);
});
