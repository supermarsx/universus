import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { test } from 'node:test';

const read = file => readFileSync(new URL('../../' + file, import.meta.url), 'utf8');
const scripts = ['shared', 'reports', 'simulator_spy'].map(name => read('src/client/gameplay/' + name + '.js')).join('\n');

function app(api, language = 'en-US') {
  const texts = JSON.parse(read('locales/' + language + '/gameplay.json'));
  const helpers = {
    api, language, texts, t: key => texts[key]?.other || texts[key] || key,
    numeric: value => Number(value) || 0, formatDateTime: String, formatNumber: String,
    placeKind: kind => texts['gameplay.kind.' + kind], escapeHtml: String, icon: String, markBots: String,
    tipLive: () => '', emptyState: String, costList: () => '', thingLink: String
  };
  return new Function(...Object.keys(helpers), scripts + '\nreturn { simulatorSpySources, simulatorSpySource, showSpying, texts };')(...Object.values(helpers));
}

const report = {
  reportId: 31, createdAt: 12345, probesSent: 10,
  target: { username: 'Cleo', galaxy: 1, system: 2, position: 3, kind: 'moon' },
  ships: { lightFighter: 4, salvager: 2, cruiser: 0 }, defenses: { rocket_launcher: 6 },
  resources: { metal: 0, crystal: 90, deuterium: 34 },
  research: { weaponsTechnology: 7, shielding_technology: 0, armor_technology: 4 },
  unknown: ['buildings']
};

test('a report in the latest list needs no additional read and preserves known zeroes', async () => {
  const paths = [];
  const { simulatorSpySources } = app(async path => { paths.push(path); return [report]; });
  const [snapshot] = await simulatorSpySources('31');
  assert.deepEqual(paths, ['/api/reports/espionage?limit=20']);
  assert.equal(snapshot.id, '31');
  assert.match(snapshot.label, /Cleo.*\[1:2:3\].*Moon.*12345000/);
  assert.deepEqual(snapshot.units, { light_fighter: 4, salvager: 2, rocket_launcher: 6 });
  assert.deepEqual(snapshot.levels, { weapons_technology: 7, shielding_technology: 0, armour_technology: 4 });
  assert.deepEqual(snapshot.stock, report.resources);
  assert.deepEqual(snapshot.missing, []);
});

test('older links request only the named report, with no fallback to another player', async () => {
  const paths = [];
  const { simulatorSpySources } = app(async path => {
    paths.push(path);
    if (path.endsWith('/7')) return { ...report, reportId: 7 };
    if (path.endsWith('/8')) throw { status: 404 };
    if (path.endsWith('/9')) throw { status: 503 };
    return [report];
  });
  assert.deepEqual((await simulatorSpySources(7)).map(row => row.id), ['7', '31']);
  assert.equal(paths[1], '/api/reports/espionage/7');
  assert.deepEqual((await simulatorSpySources('8')).map(row => row.id), ['31']);
  await assert.rejects(simulatorSpySources('9'), { status: 503 });
  paths.length = 0;
  await simulatorSpySources('../combat/2');
  assert.deepEqual(paths, ['/api/reports/espionage?limit=20']);
});

for (const language of ['en-US', 'pt-PT', 'de-DE', 'fr-FR', 'es-ES', 'it-IT']) {
  test(language + ' distinguishes unseen categories and links to the simulator by ID alone', () => {
    const { simulatorSpySource, showSpying, texts } = app(null, language);
    const partial = { ...report, unknown: ['ships', 'research'], defenses: {}, resources: null, research: null };
    const source = simulatorSpySource(partial);
    assert.deepEqual(source.units, {});
    assert.deepEqual(source.levels, {});
    assert.deepEqual(source.missing, [texts['gameplay.fleet.ships_label'], texts['page.research'], texts['gameplay.reports.resources']]);
    assert.equal(source.stock, null);
    const target = {};
    showSpying(target, report);
    assert.ok(target.innerHTML.includes('href="/simulator?spy=31">' + texts['page.simulator'] + '</a>'));
  });
}
