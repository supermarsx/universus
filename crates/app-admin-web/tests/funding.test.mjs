import assert from 'node:assert/strict';
import test from 'node:test';
import { readFileSync } from 'node:fs';

const read = file => readFileSync(new URL('../' + file, import.meta.url), 'utf8');
const script = ['common','game'].map(file => read('src/client/configuration/' + file + '.js')).join('\n');
const keys = ['profile','donation_enabled','suggested_cents','allow_custom','monthly_enabled','links','title','message',
  'starts_at','ends_at','top','bottom','overview','membership_mode','membership_cents','currencies','price_rates'];

function load(language, admin) {
  const texts = JSON.parse(read('locales/' + language + '/configuration.json'));
  const env = {
    language, texts, can: right => right === 'game:config' || right === 'config:write' || admin && right === 'admin:manage',
    t: key => texts[key], registerView() {}, escapeHtml: String,
    staffApi: async path => {
      assert.equal(path, '/api/admin/settings?category=funding');
      return { categories: [{ category:'funding' }], settings: keys.map(key => ({
        category:'funding', key:'funding.' + key, editable:true, value:'', defaultValue:'', dataType:'string', minValue:null, maxValue:null
      })) };
    }
  };
  return new Function(...Object.keys(env), script + '\nreturn { settingGroups, mayChangeSetting, readSettings, settingField, settingValue, fieldHtml, utc: FIELD_TYPES.fundingUtc };')(...Object.values(env));
}

test('global funding controls are localized, require admin authority and restrict enumerated choices', async () => {
  for (const language of ['en-US','de-DE','es-ES','fr-FR','it-IT','pt-PT']) {
    const app = load(language, true), denied = load(language, false);
    const { categories, settings } = await app.readSettings({}, 'funding');
    assert.ok(categories[0].displayName && categories[0].description);
    assert.equal(app.settingGroups(categories)[0].name, 'people');
    for (const item of settings) {
      assert.ok(item.name && item.description, item.key);
      assert.equal(app.mayChangeSetting(item), true);
      assert.equal(denied.mayChangeSetting(item), false);
    }
    const field = key => app.settingField(settings[keys.indexOf(key)]);
    for (const [key, choices] of [['profile',['standard','personal','nonprofit']],['membership_mode',['off','optional','required']]]) {
      const options = field(key).options;
      assert.deepEqual(options.map(row => row[0]), choices);
      assert.ok(options.every(row => row[1]));
    }
    assert.equal(field('suggested_cents').check('100, 100000'), '');
    for (const bad of ['100,100', '99', '1e3', '100001', '100,']) assert.ok(field('suggested_cents').check(bad));
  }
});

test('both banner dates use UTC throughout the edit and can be cleared', async () => {
  const app = load('en-US', true);
  const { settings } = await app.readSettings({}, 'funding');
  for (const item of settings.filter(s => s.key.endsWith('_at'))) {
    const field = app.settingField(item);
    assert.equal(field.type,'fundingUtc');
    assert.match(app.fieldHtml(field, '1735689600', 'time'), /value="2025-01-01T00:00:00"/);
    assert.equal(app.utc.read(field,{value:'2025-01-01T00:00'}),'1735689600');
    assert.equal(app.utc.read(field,{value:''}),'');
    assert.equal(app.settingValue(item,'1735689600'),'2025-01-01 00:00:00 UTC');
  }
});
