import test from 'node:test';
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';

const read = file => readFileSync(new URL('../../crates/app-admin-web/' + file, import.meta.url), 'utf8');
const code = read('src/client/configuration/game.js').split('  async function showSettingHistory(')[0];

for (const language of ['en-US','de-DE','es-ES','it-IT','fr-FR','pt-PT']) {
  test(language + ' AI settings separate HelpBot and staff opinions and enforce model inputs', async () => {
    const texts = JSON.parse(read('locales/' + language + '/configuration.json'));
    const t = key => { assert.ok(texts[key],key); return texts[key]; };
    const settings = ['ai.help_model','ai.help_timeout','ai.review_enabled','ai.review_model','ai.review_limit','ai.review_tokens','ai.review_timeout',
      'gameplay.helpbot_enabled','gameplay.helpbot_questions_per_hour','gameplay.helpbot_max_chars']
      .map(key => ({ key, category:'ai', defaultValue:'', value:'', minValue:null, maxValue:null, editable:true }));
    let security = false;
    const tables = [];
    const env = {
      FIELD_TYPES:{}, registerView(){}, can: permission => permission !== 'security:manage' || security, t, texts,
      universeOf:()=>({}), escapeHtml:String, section:(_,html)=>html,wireActions(){},
      loadPanel:async (target,read,show)=>show(await read()),
      dataTable:({rows}) => {tables.push(rows.map(row=>row.key));return '';},
      staffApi: async()=>({settings:structuredClone(settings),categories:[{category:'ai'}]})
    };
    const api=new Function(...Object.keys(env),code+';return {mayChangeSetting,settingField,readSettings,showSettings}')(...Object.values(env));
    const data=await api.readSettings({});
    const panel={};
    await api.showSettings(panel,data.categories[0],null,{});
    assert.equal(tables.length,2);
    assert.equal(tables[0].length,5);
    assert.equal(tables[1].length,5);
    assert.ok(tables[1].every(key=>key.startsWith('ai.review_')));
    assert.ok(data.settings.every(row=>row.name && row.description && !api.mayChangeSetting(row)));
    security=true;
    assert.ok(data.settings.every(api.mayChangeSetting));
    for (const setting of data.settings.filter(row=>row.key.endsWith('_model'))) {
      const field=api.settingField(setting);
      assert.equal(field.max,120);
      assert.equal(field.optional,true);
      for(const value of ['','host/Model-4.1:test_alias','a'.repeat(120)]) assert.equal(field.check(value),'');
      for(const value of ['bad model','a'.repeat(121),'bad?','a\nb']) assert.ok(field.check(value));
    }
  });
}
