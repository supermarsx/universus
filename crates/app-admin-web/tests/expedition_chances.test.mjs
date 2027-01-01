import assert from 'node:assert/strict';
import test from 'node:test';
import { readFileSync } from 'node:fs';

const read = file => readFileSync(new URL('../' + file, import.meta.url), 'utf8');
const script = ['common','expedition_chances','game'].map(file => read('src/client/configuration/' + file + '.js')).join('\n');
const old = { nothing: 45, metal: 30, darkMatter: 15, shipLoss: 10 };
const current = { nothing: 25, metal: 30, crystal: 15, deuterium: 10, darkMatter: 5, shipLoss: 5, pirates: 6, aliens: 4 };
const key = 'fleet.expedition_outcomes';
const setting = { category: 'ships', key, editable: true, dataType: 'json', minValue: null, maxValue: null,
  defaultValue: JSON.stringify(current), value: JSON.stringify(old) };

function load(language) {
  const texts = JSON.parse(read('locales/' + language + '/configuration.json'));
  const env = {
    texts, language, escapeHtml: String, registerView() {}, can: () => true,
    t: (key, values = {}) => (texts[key] || key).replace(/\{(\w+)\}/g, (_, name) => values[name]),
    staffApi: async (path, { headers }) => {
      const universeId = Number(headers['X-Universus-Universe']) || undefined;
      assert.equal(path, '/api/admin/settings?' + (universeId ? 'universeId=' + universeId + '&' : '') + 'category=ships');
      return { categories: [], settings: [{ ...setting, universeId, inherited: !!universeId }] };
    },
    $: (selector, values) => ({ value: String(values[/name="(\w+)"/.exec(selector)[1]]) })
  };
  return new Function(...Object.keys(env), script + '\nreturn { settingField, readSettings, fieldHtml, chances: FIELD_TYPES.expeditionChances };')(...Object.values(env));
}

test('global and scoped expedition percentages retain legacy chances until deliberately changed', async () => {
  for (const language of ['en-US','fr-FR','es-ES','pt-PT','de-DE','it-IT']) {
    const app = load(language);
    for (const scope of [{}, { universeId: 7 }]) {
      const { settings: [row] } = await app.readSettings(scope, 'ships');
      assert.ok(row.name && row.description);
      assert.equal(row.inherited, Boolean(scope.universeId));
      const field = app.settingField(row);
      const html = app.fieldHtml(field, row.value, 'edit');
      assert.doesNotMatch(html, /configuration\.|textarea/);
      assert.equal(html.match(/type="number"/g).length, 10);
      assert.match(html, /data-outcome-total/);
      const legacy = { ...old, crystal: 0, deuterium: 0, pirates: 0, aliens: 0, ships: 0, blackHole: 0 };
      for (const [name, value] of Object.entries(legacy)) assert.ok(html.includes('name="' + name + '" value="' + value + '"'));
      assert.equal(app.chances.read(field, legacy), row.value);
      assert.deepEqual(JSON.parse(app.chances.read(field, { ...current, nothing:19, ships:5, blackHole:1 })), { ...current, nothing:19, ships:5, blackHole:1 });
      assert.equal(app.chances.problem(field, null, row.value), '');
      assert.equal(app.chances.problem(field, null, row.defaultValue), '');
      assert.doesNotMatch(app.chances.show(field, row.defaultValue), /configuration\.|[{}]/);
    }
  }
});

test('missing, fractional, negative and unbalanced percentages cannot proceed', () => {
  const { chances } = load('en-US');
  for (const values of [{ nothing: '' },{ crystal: 14.5, aliens: 4.5 },{ shipLoss: -1, pirates: 12 },{ metal: 101 },{ aliens: 3 },{ nothing: 26 }]) {
    const encoded = chances.read({ original: setting.value }, { ...current, ships:0, blackHole:0, ...values });
    assert.ok(chances.problem({}, null, encoded));
  }
});
