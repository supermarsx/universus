import assert from 'node:assert/strict';
import test from 'node:test';
import { readFileSync } from 'node:fs';

const read = file => readFileSync(new URL('../' + file, import.meta.url), 'utf8');
const script = ['common', 'game'].map(file => read('src/client/configuration/' + file + '.js')).join('\n');
const rules = [
  ['enabled', 'false', null],
  ['cost', '0', 1000000],
  ['hours', '48', 87600],
  ['limit', '1', 1000000],
  ['cooldown_hours', '0', 87600]
];

function setup(language, scope, permitted = true) {
  const texts = JSON.parse(read('locales/' + language + '/configuration.json'));
  const env = {
    language, texts, registerView() {},
    can: right => right === 'game:config' || (permitted && right === 'game:config:universe'),
    t: (key, values = {}) => {
      const phrase = texts[key];
      const label = typeof phrase === 'object' ? phrase.other : phrase || key;
      return label.replace(/\{(\w+)\}/g, (_, name) => values[name]);
    },
    staffApi: async (path, { headers }) => {
      assert.deepEqual(headers, scope.universeId ? { 'X-Universus-Universe': '3' } : {});
      assert.equal(path, '/api/admin/settings?' + new URLSearchParams({ ...scope, category: 'planets' }));
      return {
        categories: [{ category: 'planets', settings: rules.length }],
        settings: rules.map(([key, value, max]) => ({
          ...scope, key: 'planets.relocation_' + key, category: 'planets', editable: true,
          inherited: Boolean(scope.universeId), value, defaultValue: value,
          dataType: max ? 'number' : 'boolean', integer: !!max,
          minValue: max ? '0' : null, maxValue: max && String(max)
        }))
      };
    }
  };
  return new Function(...Object.keys(env), script +
    '\nreturn { settingGroups, readSettings, settingField, settingValue, mayChangeSetting };')(...Object.values(env));
}

test('planet relocation follows universe permissions, numeric bounds and translated zero meanings', async () => {
  for (const language of ['en-US','de-DE','es-ES','fr-FR','it-IT','pt-PT']) {
    const texts = JSON.parse(read('locales/' + language + '/configuration.json'));
    for (const scope of [{}, { universeId: 3 }]) {
      const app = setup(language, scope);
      const viewer = setup(language, scope, false);
      const { categories, settings } = await app.readSettings(scope, 'planets');
      assert.equal(app.settingGroups(categories)[0].name, 'world');
      assert.equal(categories[0].displayName, texts['configuration.settings.planets']);
      assert.equal(categories[0].description, texts['configuration.settings.planets_hint']);
      for (const [index, row] of settings.entries()) {
        const [key, ,max] = rules[index];
        const label = 'configuration.settings.relocation_' + key;
        assert.ok(row.name && row.description);
        assert.equal(row.name, texts[label]);
        assert.equal(row.description, texts[label + '_hint']);
        assert.equal(row.inherited, Boolean(scope.universeId));
        assert.equal(app.mayChangeSetting(row), true);
        assert.equal(viewer.mayChangeSetting(row), false);
        assert.equal(app.mayChangeSetting({ ...row, editable: false }), false);
        const field = app.settingField(row);
        if (!max) {
          assert.deepEqual(field.options.map(([value]) => value), ['true','false']);
          assert.equal(app.settingValue(row, row.value), texts['configuration.off']);
          continue;
        }
        const meaning = key === 'cost' ? 'relocation.free' : key === 'cooldown_hours' ? 'relocation.no_wait' : 'unlimited';
        assert.equal(app.settingValue(row, '0'), texts['configuration.' + meaning]);
        for (const value of ['0', row.defaultValue, String(max)]) assert.equal(field.check(value), '');
        for (const value of ['-1','1.5',String(max + 1),'bad']) assert.ok(field.check(value));
        assert.ok(field.hint.includes(String(max)));
        assert.ok(field.hint.includes(app.settingValue(row, row.defaultValue)));
      }
    }
  }
});
