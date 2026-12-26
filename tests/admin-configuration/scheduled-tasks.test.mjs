import assert from 'node:assert/strict';
import { readFileSync, readdirSync } from 'node:fs';
import { test } from 'node:test';

const crates = new URL('../../crates/', import.meta.url);
const read = file => readFileSync(new URL(file, crates), 'utf8');
const worker = 'app-scheduler-worker/src/';
const sources = ['shards.rs', ...readdirSync(new URL(worker + 'jobs/', crates))
  .filter(file => file.endsWith('.rs')).map(file => 'jobs/' + file)];
const jobs = sources.flatMap(file =>
  Array.from(read(worker + file).matchAll(/task_type:\s*"([^"]+)"/g), match => match[1]));
const client = read('app-admin-web/src/client/configuration/watch.js');
const render = new Function('registerView', 'texts', 't', 'escapeHtml', 'loadPanel', 'section', 'dataTable',
  'wireActions', 'when', client);

for (const language of ['en-US', 'pt-PT', 'de-DE', 'fr-FR', 'es-ES', 'it-IT']) {
  test(`${language} monitoring names every worker task and escapes unknown job types`, () => {
    const texts = JSON.parse(read(`app-admin-web/locales/${language}/watch.json`));
    const t = key => texts[key] || key;
    const tasks = [...jobs, '<next.worker>'].map(task => ({ task, shardId: 'two' }));
    const root = {};
    render((name, view) => { if (name === 'monitoring') view(root); }, texts, t,
      value => String(value).replaceAll('<', '&lt;').replaceAll('>', '&gt;'),
      (target, load, show) => show({ shards: [], tasks }),
      (title, body) => body, ({ columns, rows }) => rows.map(columns[0].html).join('\n'),
      () => {}, String);
    assert.ok(jobs.includes('scheduler.shard_health') && jobs.includes('scheduler.vacations'));
    for (const job of jobs) {
      const label = texts[`watch.monitoring.job.${job}`];
      assert.ok(label && !label.includes('scheduler.'), job);
      assert.ok(root.innerHTML.includes(`${label}<code class="row-note long-text" dir="ltr">${job}</code>`), job);
    }
    assert.ok(root.innerHTML.includes(texts['watch.monitoring.other_task']));
    assert.ok(root.innerHTML.includes('&lt;next.worker&gt;'));
    assert.ok(!root.innerHTML.includes('<next.worker>'));
  });
}
