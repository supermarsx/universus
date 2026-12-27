import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { test } from 'node:test';

const read = path => readFileSync(new URL('../../' + path, import.meta.url), 'utf8');
const texts = Object.assign({}, ...['gameplay', 'tooltips', 'refusals', 'forecast'].map(area => JSON.parse(read('locales/en-US/' + area + '.json'))));
const t = (key, values = {}) => texts[key].replace(/\{(\w+)\}/g, (_, name) => values[name]);
const ship = { shipType: 'smallCargo', maxPerOrder: 3, maxWaitingOrders: 1, metal: 10 };

function controls() {
  const element = () => ({
    dataset: {}, classList: { toggle() {} }, closest: () => ({}),
    setAttribute(key, value) { this[key] = value; }, getAttribute(key) { return this[key]; },
    hasAttribute(key) { return key in this; }, removeAttribute(key) { delete this[key]; },
    toggleAttribute(key, on) { if (on) this[key] = ''; else delete this[key]; }
  });
  const button = element(), input = element(), line = element(), most = element(), note = element();
  const form = element();
  form.dataset.unit = ship.shipType;
  const status = element(), shortage = element();
  const parts = { '[data-deficit]': { ...element(), parentElement: {} }, '[data-order-block]': status, '[data-order-short]': shortage,
    '[data-wait]': line, '.unit-form input': input, '.unit-form': form, '[data-most]': most,
    '[data-shortfall]': note, '[data-mark]': element(), '[data-text]': element(), '[data-ways]': element(), '.cost': null };
  const deaf = { addEventListener() {} };
  const known = {
    texts, t, language: 'en-US', numeric: value => Number(value) || 0, serverNow: () => 0,
    MutationObserver: class {}, window: deaf, document: { ...deaf, documentElement: deaf }, signedOutHandlers: new Set(),
    costList: JSON.stringify, formatNumber: String, formatCompact: String, icon: String, escapeHtml: String, amountsText: JSON.stringify,
    $: selector => selector.startsWith('.order-action') ? button : parts[selector], $$: () => []
  };
  const src = ['tooltip', 'gameplay/shared', 'gameplay/forecast', 'gameplay/energy'].map(file => read('src/client/' + file + '.js')).join('\n');
  const { unitLimits, unitBlock, mostUnits, readyToOrder, drawWait } = new Function(...Object.keys(known),
    src + '\nreturn { unitLimits, unitBlock, mostUnits, readyToOrder, drawWait };')(...Object.values(known));
  const tick = (units, value, metal = 100) => {
    input.value = value;
    line.dataset.wait = JSON.stringify({ units, stock: { moon: {}, metal }, cost: { metal: 10 } });
    drawWait(line);
    shortage.amounts = parts['[data-deficit]'].innerHTML;
    return readyToOrder(button, Number(value));
  };
  return { tick, button, most, note, status, shortage, unitLimits, unitBlock, mostUnits };
}

test('empty, invalid and oversized orders remain blocked on every forecast and submit check', () => {
  const { unitLimits, tick, button, most, note, status, shortage } = controls();
  const limits = unitLimits(ship, 0);
  tick(limits, '');
  assert.equal(status.textContent, 'Enter quantity');
  for (const value of ['', '0', '-1', '1.5', '4', '999999999999999999']) {
    assert.equal(tick(limits, value), false);
    assert.equal(button.dataset.tip, note.textContent);
    assert.ok(button.hasAttribute('data-tip-refused'));
    assert.equal(Number(most.dataset.most), 3);
  }
  assert.equal(button.dataset.tip, t('gameplay.whole_number'));
  assert.equal(tick(limits, '4'), false);
  assert.equal(button.dataset.tip, t('refusals.quantity_out_of_range', { max: 3 }));
  assert.equal(tick(limits, '3', 29), false);
  assert.equal(shortage.textContent, 'Missing resources');
  assert.deepEqual(JSON.parse(shortage.amounts), {metal: 1});
  assert.match(button.dataset.tip, /metal/);
  assert.equal(tick(limits, '3', 30), true);
  assert.ok(shortage.hidden && status.hidden);
  button.dataset.pending = 'true';
  button.setAttribute('aria-disabled', 'true');
  assert.equal(tick(limits, '3'), false);
});

test('queued domes on either site, vacation, shipyard work and queue limits block both controls', () => {
  const { unitLimits, tick, button, most } = controls();
  const dome = { shipType: 'smallShieldDome', maxPerPlanet: 1 };
  for (const limits of [
    unitLimits(dome, 1),
    unitLimits(dome, 0, { queue: [{ shipType: dome.shipType, count: 1, delivered: 0 }] }),
    unitLimits({ shipType: dome.shipType, maxPerMoon: 1 }, 0, { queue: [{ itemType: 'small_shield_dome', quantity: 1 }] }),
    unitLimits({ ...ship, available: false }, 0), unitLimits({ ...ship, onVacation: true }, 0),
    unitLimits(ship, 0, { builds: [{ itemType: 'shipyard' }] }),
    unitLimits(ship, 0, { builds: [{ isDemolition: true }] }),
    unitLimits(ship, 0, { queue: [{ status: 'waiting' }] }),
    unitLimits({ ...ship, maxWaitingOrders: 0 }, 0, { queue: [{ status: 'queued' }] })
  ]) {
    assert.equal(tick(limits, '1'), false);
    assert.equal(button.dataset.tip, limits.reason);
    assert.equal(most['aria-disabled'], 'true');
    assert.equal(most.dataset.tip, limits.reason);
  }
  assert.equal(tick(unitLimits(dome, 0, { queue: [{ shipType: dome.shipType, count: 1, delivered: 1 }] }), '1'), true);
  assert.equal(tick(unitLimits({ ...ship, maxWaitingOrders: 0 }, 0), '1'), true);
});

test('missile slots restrict orders even when all resources are present', () => {
  const { tick, unitLimits, button, most } = controls();
  const limits = unitLimits({ shipType: 'interplanetaryMissile' }, 0, { silo: { free: 3, capacity: 40, perUnit: 2 } });
  assert.equal(tick(limits, '2'), false);
  assert.equal(button.dataset.tip, t('refusals.silo_full', { free: 3, capacity: 40, needed: 4 }));
  assert.equal(Number(most.dataset.most), 1);
  assert.equal(tick(limits, '1'), true);
});
