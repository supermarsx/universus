import test from 'node:test';
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';

const source = readFileSync(new URL('../src/client/configuration/game.js', import.meta.url), 'utf8');
const script = source.slice(source.indexOf('  function planBots('), source.indexOf('  const botNameText'));

function open(create, random) {
  const fields = { difficulty: 4, actionsPerHour: 11, activeFromHour: 19, activeHours: 9 };
  if (create) Object.assign(fields, { count: 3, staggerHours: 2 });
  const inputs = Object.fromEntries(Object.entries(fields).map(([name, value]) => [name, {
    value, get valueAsNumber() { return Number(this.value); }, insertAdjacentHTML() {}
  }]));
  const summary = {}, presets = ['casual', 'regular', 'veteran'].map(preset => ({
    dataset: { preset }, setAttribute(key, value) { this[key] = value; }
  }));
  const form = {
    classList: { add() {} }, elements: { namedItem: k => inputs[k] }, querySelectorAll: () => [],
    addEventListener(name, fn) { this[name] = fn; }, insertAdjacentHTML() {},
    dispatchEvent(event) { this[event.type](); }
  };
  const env = {
    $: key => key === '.bot-summary' ? summary : key === '[data-bot-pairs]' ? null : form,
    $$: key => key === '[data-preset]' ? presets : [],
    botDie: '', wireBotNames() {}, escapeHtml: String, t: String, formatNumber: String,
    Math: Object.assign(Object.create(Math), { random })
  };
  new Function(...Object.keys(env), script + '\nplanBots({});')(...Object.values(env));
  const read = () => Object.fromEntries(Object.entries(inputs).map(([name, input]) => [name, input.valueAsNumber]));
  const click = dataset => form.click({ target: { dataset, closest: selector => dataset.roll && selector === '[data-roll-window]' } });
  return { read, click, summary, presets };
}

test('opening a bot, changing count and unrelated clicks leave the custom UTC window intact', () => {
  const { click, read, summary } = open(true, () => { throw Error('unexpected reroll'); });
  click({ size: '10' });
  click({ unrelated: true });
  assert.deepEqual(read(), { difficulty: 4, actionsPerHour: 11, activeFromHour: 19, activeHours: 9, count: 10, staggerHours: 2 });
  assert.match(summary.textContent, /varied/);
});

test('the dice reroll only the hours, including windows across midnight', () => {
  const { click, read, summary } = open(false, () => 0.999);
  assert.match(summary.textContent, /19:00 – 04:00 UTC/);
  click({ roll: true });
  assert.deepEqual(read(), { difficulty: 4, actionsPerHour: 11, activeFromHour: 23, activeHours: 14 });
  assert.match(summary.textContent, /23:00 – 13:00 UTC/);
});

test('repeating any profile changes both endpoints and the duration even with identical random draws', () => {
  for (const create of [false, true]) {
    const { click, read, presets } = open(create, () => 0);
    for (const [preset, min, max] of [['casual', 5, 9], ['regular', 10, 14], ['veteran', 15, 19]]) {
      for (let n = 0; n < 3; n++) {
        const before = read();
        click({ preset });
        const { activeFromHour: from, activeHours: hours } = read();
        assert.ok(hours >= min && hours <= max);
        assert.notEqual(from, before.activeFromHour);
        assert.notEqual(hours, before.activeHours);
        assert.notEqual((from + hours) % 24, (before.activeFromHour + before.activeHours) % 24);
        assert.deepEqual(presets.filter(button => button['aria-pressed'] === 'true').map(button => button.dataset.preset), [preset]);
      }
    }
  }
});
