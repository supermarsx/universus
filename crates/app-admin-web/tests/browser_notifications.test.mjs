import assert from 'node:assert/strict';
import test from 'node:test';
import { readFileSync } from 'node:fs';

const read = file => readFileSync(new URL('../' + file, import.meta.url), 'utf8');
const script = ['common', 'game'].map(file => read('src/client/configuration/' + file + '.js')).join('\n');
const keys = ['enabled', 'prompt_enabled', 'preview_allowed', 'min_priority', 'min_cooldown_seconds'];
const category = 'notifications';

function setup(language, scope, editable = true) {
  const texts = JSON.parse(read('locales/' + language + '/configuration.json'));
  let editor;
  const env = {
    language, texts, registerView() {}, escapeHtml: String, statusChip: String,
    can: right => right === 'game:config' || (editable && right === 'config:write'),
    t: (key, values = {}) => (texts[key] || key).replace(/\{(\w+)\}/g, (_, name) => values[name]),
    $$: () => [], loading() {}, finish() {},
    failure: (_, error) => { throw error; },
    page: { root: { getAttribute() {} } }, withButtonLock: (_, run) => run(),
    captureEditor: options => { editor = options; },
    dataTable: ({ caption, rows, columns }) => caption + rows.map(row =>
      columns.map(col => (col.html || col.value)(row)).join(' ')).join('\n'),
    staffApi: async (path, { headers }) => {
      const expected = scope.universeId ? { 'X-Universus-Universe': '7' } : {};
      assert.deepEqual(headers, expected);
      if (path === '/api/admin/revision') return { revision: 42 };
      assert.equal(path, '/api/admin/settings?' + new URLSearchParams({ ...scope, category }));
      const base = { ...scope, category, editable: true, minValue: null, maxValue: null,
        dataType: 'boolean', defaultValue: 'true', value: 'true', inherited: Boolean(scope.universeId) };
      const settings = keys.map((key, index) => ({
        ...base, key: 'notifications.browser_' + key,
        ...[{}, {}, {}, { minValue: '1', maxValue: '5', defaultValue: '1', value: '1' },
          { minValue: '0', maxValue: '3600', defaultValue: '0', value: '30', inherited: false, modified: true }][index],
        ...(index >= 3 ? { integer: true, dataType: 'number' } : {})
      })).reverse();
      settings.splice(2, 0, { ...base, key: 'notifications.default_preset', dataType: 'string',
        value: 'standard', defaultValue: 'standard' });
      return { categories: [{ category, settings: settings.length }], settings };
    }
  };
  const app = new Function(...Object.keys(env), script +
    '\nopenEditor = captureEditor; return { settingGroups, readSettings, showSettings, settingField, mayChangeSetting };')(...Object.values(env));
  return { ...app, texts, editor: () => editor };
}

test('browser policies are grouped, translated and permission gated at both scopes', async () => {
  for (const language of ['en-US','de-DE','es-ES','fr-FR','it-IT','pt-PT']) {
    for (const scope of [{}, { universeId: 7 }]) {
      const app = setup(language, scope);
      const viewer = setup(language, scope, false);
      const { categories, settings } = await app.readSettings(scope, category);
      const { texts } = app;
      assert.equal(app.settingGroups(categories)[0].name, 'people');
      assert.equal(categories[0].displayName, texts['configuration.settings.notifications']);
      const panel = {};
      const universe = scope.universeId && { id: 7, name: 'Aurora' };
      await app.showSettings(panel, categories[0], universe, scope);
      assert.ok(panel.innerHTML.includes(texts['configuration.browser.' + (universe ? 'universe' : 'global')]));
      let last = -1;
      for (const key of keys) {
        const row = settings.find(item => item.key === 'notifications.browser_' + key);
        const label = 'configuration.settings.browser_' + key;
        assert.ok(row.name && row.description);
        assert.equal(row.name, texts[label]);
        assert.equal(row.description, texts[label + '_hint']);
        assert.equal(app.mayChangeSetting(row), true);
        assert.equal(viewer.mayChangeSetting(row), false);
        const at = panel.innerHTML.indexOf('<code>' + row.key + '</code>');
        assert.ok(at > last);
        last = at;
        const field = app.settingField(row);
        if (row.dataType === 'boolean') {
          assert.deepEqual(field.options.map(([value]) => value), ['true','false']);
        } else if (key === 'min_priority') {
          assert.deepEqual(field.options, ['1','2','3','4','5'].map(value =>
            [value, value + ' · ' + texts['configuration.browser.priority_' + value]]));
        } else {
          for (const value of ['0','30','3600']) assert.equal(field.check(value), '');
          for (const value of ['-1','1.5','3601','bad']) assert.ok(field.check(value));
        }
      }
      assert.ok(panel.innerHTML.indexOf('<code>notifications.default_preset</code>') > last);
      await viewer.showSettings(panel, categories[0], universe, scope);
      assert.doesNotMatch(panel.innerHTML, /data-act="(?:edit|reset)"/);
    }
  }
});

test('browser policy edits and reset keep the selected scope and revision', async () => {
  for (const scope of [{}, { universeId: 7 }]) {
    const app = setup('en-US', scope);
    const panel = {};
    const key = 'notifications.browser_min_cooldown_seconds';
    await app.showSettings(panel, { category }, scope.universeId && { id: 7, name: 'Aurora' }, scope);
    const click = act => panel.onclick({ target: { closest: () => ({ dataset: { act, id: key } }) } });
    click('edit');
    assert.equal(app.editor().seen, 42);
    assert.deepEqual(app.editor().request({ value: '15' }), {
      path: '/api/admin/settings', method: 'PATCH', body: { ...scope, key, value: '15' }
    });
    click('reset');
    assert.deepEqual(app.editor().request(), { path: '/api/admin/settings/reset', body: { ...scope, key } });
  }
});
