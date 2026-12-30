import assert from 'node:assert/strict';
import test from 'node:test';
import { readFileSync } from 'node:fs';

const read = file => readFileSync(new URL('../' + file, import.meta.url), 'utf8');
const script = ['common', 'keyboard', 'game'].map(file => read('src/client/configuration/' + file + '.js')).join('\n');
const defaults = { overview: 'o', buildings: 'b', research: 'r', shipyard: 's', fleet: 'f', galaxy: 'g', messages: 'm', alliance: 'a', chat: 'c', leaderboard: 'l',
  defences: 'd', missiles: 'i', moons: 'u', reports: 'p', simulator: 't', notifications: 'n', marketplace: 'k', achievements: 'h', players: 'y', shop: 'w', 'matrix-shop': 'x', vacation: 'v' };
const defaultValue = JSON.stringify(defaults);
const key = 'navigation.keyboard_keys';
const setting = { category: 'navigation', key, name: 'Keys', dataType: 'string', editable: true, minValue: null, maxValue: null, value: defaultValue, defaultValue };
const popupKeys = ['notification_popup_enabled', 'notification_popup_default'];
const switches = ['keyboard_enabled', 'sidebar_enabled', 'quick_start_enabled', 'quick_start_automatic', ...popupKeys].map(id => ({
  ...setting, key: 'navigation.' + id, name: '', dataType: 'boolean', value: 'true', defaultValue: 'true'
}));
const category = { category: 'navigation', settings: switches.length + 1 };

function load(language = 'en-US', permissions = ['game:config', 'game:config:write']) {
  const texts = JSON.parse(read('locales/' + language + '/configuration.json'));
  const env = {
    texts, can: right => permissions.includes(right), registerView() {}, escapeHtml: String,
    t: (key, values = {}) => (texts[key] || key).replace(/\{(\w+)\}/g, (_, name) => values[name]),
    staffApi: async (path, { headers }) => {
      const universeId = Number(headers['X-Universus-Universe']) || undefined;
      const expected = universeId ? 'universeId=' + universeId + '&category=navigation' : 'category=navigation';
      assert.equal(path, '/api/admin/settings?' + expected);
      return { categories: [{ ...category }], settings: [setting, ...switches].map(row => ({ ...row, universeId, inherited: Boolean(universeId) })) };
    },
    $: (selector, node) => ({ value: node[/name="([\w-]+)"/.exec(selector)[1]] })
  };
  return new Function(...Object.keys(env), script + '\nreturn { settingGroups, mayChangeSetting, readSettings, settingField, settingValue, fieldHtml, keys: FIELD_TYPES.keyboard };')(...Object.values(env));
}

test('global and scoped keyboard policy follows normal settings permissions and inheritance', async () => {
  const app = load();
  assert.equal(app.settingGroups([category])[0].name, 'people');
  assert.equal(app.mayChangeSetting(setting), true);
  assert.equal(load('en-US', ['game:config']).mayChangeSetting(setting), false);
  assert.equal(app.mayChangeSetting({ ...setting, editable: false }), false);
  const policy = { ...setting, key: 'navigation.keyboard_enabled', dataType: 'boolean', defaultValue: 'true' };
  assert.deepEqual(app.settingField(policy).options.map(([value]) => value), ['true', 'false']);
  for (const scope of [{}, { universeId: 7 }]) {
    const { categories, settings } = await app.readSettings(scope, 'navigation');
    assert.equal(categories[0].displayName, 'Navigation and quick start');
    assert.equal(settings[0].name, 'Default shortcut keys');
    assert.equal(settings[0].universeId, scope.universeId);
    assert.equal(settings[0].inherited, Boolean(scope.universeId));
    assert.match(app.settingField(settings[0]).hint, /Overview \(O\)/);
  }
});

test('sidebar, quick start and notification bell controls are translated, editable with permission and inherit per universe', async () => {
  for (const language of ['en-US', 'de-DE', 'es-ES', 'fr-FR', 'it-IT', 'pt-PT']) {
    const texts = JSON.parse(read('locales/' + language + '/configuration.json'));
    const app = load(language);
    const viewer = load(language, ['game:config']);
    for (const scope of [{}, { universeId: 7 }]) {
      const { categories, settings } = await app.readSettings(scope, 'navigation');
      assert.equal(categories[0].displayName, texts['configuration.settings.navigation']);
      assert.equal(categories[0].description, texts['configuration.settings.navigation_hint']);
      for (const key of ['sidebar_enabled', 'quick_start_enabled', 'quick_start_automatic', ...popupKeys]) {
        const row = settings.find(item => item.key === 'navigation.' + key);
        assert.equal(row.universeId, scope.universeId);
        assert.equal(row.inherited, Boolean(scope.universeId));
        assert.ok(row.name && row.description);
        assert.equal(row.name, texts['configuration.settings.' + key]);
        assert.equal(row.description, texts['configuration.settings.' + key + '_hint']);
        assert.equal(app.mayChangeSetting(row), true);
        assert.equal(viewer.mayChangeSetting(row), false);
        const field = app.settingField(row);
        assert.deepEqual(field.options, [['true', texts['configuration.on']], ['false', texts['configuration.off']]]);
        const hint = scope.universeId ? 'global_is' : 'default_is';
        assert.equal(field.hint, texts['configuration.settings.' + hint].replace('{value}', texts['configuration.on']));
      }
    }
  }
});

test('one atomic edit swaps keys, accepts digits, and rejects duplicate or malformed bindings', () => {
  const { keys, settingField, settingValue } = load();
  const field = settingField(setting);
  assert.equal(field.type, 'keyboard');
  const moved = { ...defaults, fleet: 'g', galaxy: 'f', overview: '0' };
  const encoded = keys.read(field, moved);
  assert.deepEqual(JSON.parse(encoded), moved);
  assert.equal(keys.problem(field, null, encoded), '');
  assert.match(settingValue(setting, encoded), /Overview \(0\)/);
  const partial = { ...defaults, 'matrix-shop': '', chat: '', notifications: '' };
  const sharedBlank = keys.read(field, partial);
  assert.deepEqual(JSON.parse(sharedBlank), partial);
  assert.equal(keys.problem(field, null, sharedBlank), '');
  assert.match(settingValue(setting, sharedBlank), /Chat \(Unassigned\)/);
  assert.ok(keys.problem(field, null, JSON.stringify({ ...partial, 'matrix-shop': 'f' })));
  const duplicate = JSON.stringify({ ...defaults, fleet: 'g' });
  assert.match(keys.problem(field, null, duplicate), /Fleet and Galaxy both use G/);
  for (const bad of [null, '{}', 'invalid', ...['B', '!', 'aa', ' ', 3].map(overview => JSON.stringify({ ...defaults, overview }))]) {
    assert.ok(keys.problem(field, null, bad));
  }
  const original = JSON.stringify(Object.fromEntries(Object.entries(defaults).reverse()));
  assert.equal(keys.read({ ...field, original }, defaults), original);
});

test('each language labels 22 keyboard selectors with the current player page names', () => {
  for (const language of ['en-US', 'de-DE', 'es-ES', 'fr-FR', 'it-IT', 'pt-PT']) {
    const app = load(language);
    const html = app.fieldHtml(app.settingField(setting), defaultValue, 'edit');
    assert.equal(html.match(/<select /g).length, 22);
    assert.equal(html.match(/ selected/g).length, 22);
    assert.equal(html.match(/<option value=""/g).length, 22);
    const player = Object.assign({}, ...['social', 'gameplay', 'commerce'].map(file => JSON.parse(read('../app-web-frontend/locales/' + language + '/' + file + '.json'))));
    for (const page of Object.keys(defaults)) {
      assert.ok(html.includes(`<label for="edit-value-${page}">${player['page.' + page]}</label>`));
      assert.ok(html.includes(`<select id="edit-value-${page}"`));
    }
  }
});
