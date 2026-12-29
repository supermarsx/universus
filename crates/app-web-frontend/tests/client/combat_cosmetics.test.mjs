import test from 'node:test';
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';

const read = path => readFileSync(new URL('../../' + path, import.meta.url), 'utf8');
const words = locale => JSON.parse(read('locales/' + locale + '/commerce.json'));
const effects = ['fleet_beam','defense_beam','dome_shield'];
const items = effects.flatMap(kind => ['pink','green'].map(color => ({
  kind, code:kind.split('_')[0] + '-' + color, rarity:'epic', price:850, unlocked:true
})));

function shop(accept) {
  const texts = words('en-US');
  const sent = [], live = new Map(), confirmations = [], actions = {};
  const t = (key, vars = {}) => (texts[key]?.other || texts[key] || key).replace(/\{(\w+)\}/g, (_, key) => vars[key]);
  const env = {
    texts, t, named:(key, label) => texts[key] || label, escapeHtml:String, formatNumber:String, icon:String,
    numeric:Number, momentOf:String, statusChip:String, orderCard:row => row, notify:() => {},
    confirmAction:async msg => { confirmations.push(msg); return accept; },
    shell:{setCombatStyle:(kind, code) => live.set(kind, code)},
    send:async (path, body) => sent.push({path,body}),
    wireDeeds:(_,selector,fn) => { actions[selector] = fn; }
  };
  const script = ['shared','matrix-shop'].map(file => read('src/client/commerce/' + file + '.js')).join('\n');
  const result = new Function(...Object.keys(env), script + '\nreturn { cosmeticCard, categoryPicker, collectionRow, offerWear, wireWearControls };')(...Object.values(env));
  result.wireWearControls(null, items, () => {});
  return {...result,sent,live,confirmations,actions};
}

test('six combat looks have distinct artwork and localized shop and collection controls', () => {
  const ui = shop(true);
  for (const locale of ['en-US','de-DE','es-ES','fr-FR','it-IT','pt-PT']) {
    const texts = words(locale);
    for (const {kind,code} of items) {
      assert(texts['commerce.kind.' + kind],locale);
      for (const suffix of ['name','about']) assert(texts['commerce.cosmetic.' + code.replace('-', '_') + '.' + suffix], locale);
    }
    assert(texts['commerce.light.now'].includes('{kind}'));
  }
  for (const kind of effects) assert(ui.categoryPicker(items, 'mine').includes('data-kind="' + kind + '"'));
  const portraits = new Set();
  for (const item of items) {
    const card = ui.cosmeticCard(item);
    assert(card.action.includes('data-cosmetic="' + item.code + '"'));
    assert(card.portrait.includes('shop-beams'));
    portraits.add(card.portrait);
    const owned = {...item,owned:true};
    assert(ui.cosmeticCard(owned).action.includes('data-wear="' + item.code + '"'));
    const off = 'data-off="' + item.kind + '"';
    assert(ui.cosmeticCard(owned,item.code).action.includes(off));
    assert(ui.collectionRow({...owned,worn:true}).includes(off));
  }
  assert.equal(portraits.size,6);
});

test('post-purchase equip is optional, switches within the slot and can be removed independently', async () => {
  const skipped = shop(false);
  let refreshes = 0;
  await skipped.offerWear(items[0], () => refreshes++);
  assert.equal(skipped.sent.length,0);
  assert.equal(refreshes,1);
  const ui = shop(true);
  for (const item of items) {
    await ui.offerWear(item, () => refreshes++);
    assert.deepEqual(ui.sent.at(-1), {path:'/api/shop-enhanced/my-cosmetics/wear',body:{cosmetic:item.code}});
    assert.equal(ui.live.get(item.kind),item.code);
  }
  assert.equal(ui.live.size,3);
  assert.equal(refreshes,7);
  assert.equal(ui.confirmations[0].confirm, 'Equip');
  await ui.actions['[data-wear]']({dataset:{wear:'fleet-pink'}});
  await ui.actions['[data-off]']({dataset:{off:'dome_shield'}});
  assert.deepEqual(ui.sent.at(-1), {path:'/api/shop-enhanced/my-cosmetics/take-off',body:{kind:'dome_shield'}});
  assert.deepEqual([...ui.live.values()], ['fleet-pink','defense-green',null]);
});
