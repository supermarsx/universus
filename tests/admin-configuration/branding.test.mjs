import test from 'node:test';
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { browser } from './driver.mjs';

const read = file => readFileSync(new URL('../../crates/app-admin-web/' + file, import.meta.url), 'utf8');
const code = read('src/client/configuration/branding.js');
const game = read('src/client/configuration/game.js').split('  function showSettings(')[0];

test('branding is global and scripts require explicit permission even on restore', async () => {
  const values = ['name','theme','logo','accent','css','js'].map(key => ({
    category:'branding', key:'branding.' + key, value:'', defaultValue:'', editable:true, minValue:null,maxValue:null
  }));
  for (const language of ['en-US','de-DE','es-ES','it-IT','fr-FR','pt-PT']) {
    const texts = JSON.parse(read('locales/' + language + '/configuration.json'));
    let superadmin = false;
    const t = key => { if (key.startsWith('configuration.')) assert.ok(texts[key],key); return texts[key] || key; };
    const env = {
      FIELD_TYPES:{}, registerView(){}, can: permission => superadmin || permission!=='*', t, texts,
      universeOf:()=>({}), escapeHtml:String,
      staffApi: async()=>({settings:structuredClone(values),categories:[{category:'branding'}],brandingJsAllowed:false})
    };
    const api = new Function(...Object.keys(env),code + game + ';return {mayChangeSetting,settingField,readSettings,brandReview}')(...Object.values(env));
    const {settings} = await api.readSettings({});
    const [name,theme,logo,accent,css,js] = settings.map(api.settingField);
    assert.ok(settings.every(row => row.name && row.description && !api.mayChangeSetting(row)));
    superadmin = true;
    assert.ok(settings.every(api.mayChangeSetting));
    assert.equal(theme.options.length,8);
    assert.ok(name.check('<script>'));
    assert.equal(logo.check('/img/site.png'),'');
    assert.ok(logo.check('//attacker.test/img.jpg'));
    assert.ok(logo.check('/img/../img/file.png'));
    assert.ok(logo.check('data:image/svg+xml;base64,YQ=='));
    assert.equal(accent.check('#FED123'),'');
    assert.ok(accent.check('red'));
    for (const invalid of ['/*abc*/','a{background:url(a)}','@import','body{background:image-set(foo)}','é'.repeat(8193)]) assert.ok(css.check(invalid));
    assert.equal(css.check('main {color: red}'),'');
    assert.ok(js.check('window.example=1'));
    assert.equal(js.check(''),'');
    const allowed = api.settingField({...settings[5],jsAllowed:true});
    assert.equal(allowed.check('window.example=1'),'');
    assert.ok(allowed.check('</script>'));
    assert.match(api.brandReview('ok'),/type="checkbox" required/);
    assert.equal(api.brandReview(''),'');
  }
});

test('Chrome previews uploaded pixels and escaped identity without executing brand code',async t=>{
  const b=await browser();
  t.after(()=>b.close());
  const tab=await b.tab();
  const result=await tab.js(`(async()=>{
    const FIELD_TYPES={}, $=(key,r)=>r.querySelector(key), t=key=>key;
    ${code}
    const canvas=document.createElement('canvas');
    canvas.width=1024;
    canvas.height=256;
    const file=await new Promise(resolve=>canvas.toBlob(resolve));
    const logo=await brandUpload(file);
    const settings=Object.entries({name:'<img onerror=alert()>',accent:'#db2459',theme:'polar',logo,css:'body{display:none}',js:'window.executed=1'})
      .map(([k,value])=>({key:'branding.'+k,value}));
    await brandSample(document.body,settings);
    return [logo.length<=65536, document.querySelector('canvas').hidden, document.querySelector('strong').textContent,
      document.querySelector('.brand-sample').style.borderInlineStartColor, !!document.querySelector('img,style,script'), !!window.executed];
  })()`);
  assert.deepEqual(result,[true,false,'<img onerror=alert()>','rgb(219, 36, 89)',false,false]);
});
