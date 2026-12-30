import assert from 'node:assert/strict';
import test from 'node:test';
import { readFileSync } from 'node:fs';

const read = file => readFileSync(new URL('../' + file, import.meta.url), 'utf8');
const script = ['common','multipliers','game'].map(file => read('src/client/configuration/' + file + '.js')).join('\n');
const first = { key: 'resources.production_multiplier', by: 'days', at: 1, value: 1.5 };
const later = { ...first, at: 10, value: 2 };
const setting = { category: 'gameplay', key: 'gameplay.multiplier_schedule', editable: true, dataType: 'json',
  minValue: null, maxValue: null, defaultValue: '[]', value: JSON.stringify([later,first], null, 2) };

function load(language = 'en-US') {
  const texts = JSON.parse(read('locales/' + language + '/configuration.json'));
  const env = {
    texts, language, escapeHtml: String, registerView() {}, can: () => true, icon: String, formatNumber: String,
    t: (key, values = {}) => String(texts[key] || key).replace(/\{(\w+)\}/g, (_, name) => values[name]),
    staffApi: async (path, { headers }) => {
      const universeId = Number(headers['X-Universus-Universe']) || undefined;
      assert.equal(path, '/api/admin/settings?' + (universeId ? 'universeId=' + universeId + '&' : '') + 'category=gameplay');
      return { categories: [], settings: [{ ...setting, universeId, inherited: !!universeId }] };
    },
    $$: (selector, node) => node.map(values => ({ values, dataset: { row: '{}' } })),
    $: (selector, row) => ({ value: String(row.values[/name="(\w+)"/.exec(selector)[1]]) })
  };
  return new Function(...Object.keys(env), script + '\nreturn { settingField, readSettings, fieldHtml, multiplierProblem, multiplierSummary, multiplierKeys, multiplierAxes, multiplierLabel, maxMultiplierRows, schedule: FIELD_TYPES.multiplierSchedule };')(...Object.values(env));
}

test('global rules and inherited universe overrides use translated rows and ordered previews', async () => {
  for (const language of ['en-US','fr-FR','es-ES','pt-PT','de-DE','it-IT']) {
    const app = load(language);
    for (const label of [...app.multiplierAxes, ...Object.values(app.multiplierKeys)]) {
      assert.doesNotMatch(app.multiplierLabel(label), /configuration\./);
    }
    for (const scope of [{}, { universeId: 7 }]) {
      const { settings: [row] } = await app.readSettings(scope, 'gameplay');
      assert.ok(row.name && row.description);
      assert.equal(row.inherited, Boolean(scope.universeId));
      const field = app.settingField(row);
      const html = app.fieldHtml(field, row.value, 'edit');
      assert.doesNotMatch(html, /configuration\.|textarea/);
      assert.equal(html.match(/data-remove-row/g).length, 2);
      assert.match(html, /data-add-row="value"/);
      assert.match(html, /data-schedule-preview/);
      assert.match(app.multiplierSummary(row.value), /≥ 1 .*\n.*≥ 10 /);
      assert.equal(app.schedule.read(field, [first,later]), row.value);
      assert.equal(app.schedule.read(field, []), '[]');
      assert.deepEqual(JSON.parse(app.schedule.read(field, [later,{ ...first, at: 2 }])), [{ ...first, at: 2 }, later]);
    }
  }
});

test('each parameter uses one axis, distinct thresholds and finite positive multipliers', () => {
  const { multiplierProblem: check, maxMultiplierRows } = load();
  assert.equal(check([]), '');
  assert.equal(check([{ ...first, value: 100, at: 365000 }]), '');
  assert.equal(check([{ ...first, value: 0.125, by: 'total', at: Number.MAX_SAFE_INTEGER }]), '');
  assert.ok(check([{ ...first, at: 365001 }]));
  assert.ok(check([{ ...first, value: 0.1111 }]));
  assert.ok(check([{ ...first, key: 'research.time_multiplier', value: 11 }]));
  assert.ok(check([first], [{ key: first.key, maxValue: 1 }]));
  assert.equal(check([{ ...first, at: 0 }, later]), '');
  for (const change of [{ by: 'economy' },{ by: 'other' },{ key: 'illegal' },{ at: first.at },{ at: -1 },{ at: 1.2 },{ value: NaN },{ value: 0 },{ value: -1 }]) {
    assert.ok(check([first, { ...later, ...change }]));
  }
  assert.ok(check(Array.from({ length: maxMultiplierRows + 1 }, (_,at) => ({ ...first, at }))));
});
