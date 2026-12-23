// The whole journey of the specification through the real sites, from nothing, and
// then a second time from nothing. See readme.md of this directory.
//
//   node tests/e2e/run.mjs [--runs 2] [--keep] [--keep-images]
//
// For work on the steps:
//   --keep           leave the stack of the last run, with its state
//   --continue       use that stack; steps that passed in it are not repeated
//   --only a,b       of the steps still to do, only these
//   --until a        stop after this step
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import { parseArgs } from 'node:util';
import { browser } from './browser.mjs';
import { Stack, PROJECT, SITE, ADMIN_SITE } from './stack.mjs';
import { World } from './world.mjs';
import { STEPS } from './steps/index.mjs';

const { values: options } = parseArgs({ options: {
  runs: { type: 'string', default: '2' }, keep: { type: 'boolean' }, 'keep-images': { type: 'boolean' },
  continue: { type: 'boolean' }, only: { type: 'string' }, until: { type: 'string' }
} });
const started = Date.now();
const seconds = (since) => Math.round((Date.now() - since) / 1000);
const note = (text) => console.log(`${new Date().toISOString().slice(11, 19)} ${text}`);
const work = path.resolve(process.env.E2E_WORK || path.join(os.tmpdir(), PROJECT));
const stateFile = path.join(work, 'state.json');
const results = path.join(work, 'results');

let interrupted = false;
for (const signal of ['SIGINT', 'SIGTERM']) process.on(signal, () => { interrupted = true; note('stopping after this step'); });

async function journey(number, stack, saved) {
  const world = new World(stack, saved);
  const table = [];
  const wanted = options.only?.split(',');
  let ended = false;
  world.browser = await browser(`${stack.work}/certificates/server.crt`);
  try {
    for (const step of STEPS) {
      if (world.saved.passed.includes(step.id)) continue;
      if (interrupted || ended || (wanted && !wanted.includes(step.id))) {
        if (!wanted && !options.until) table.push({ ...step, seconds: 0, result: 'not run', problems: ['the run was stopped'] });
        continue;
      }
      const missing = (step.needs || []).filter((id) => !world.saved.passed.includes(id));
      if (missing.length) {
        table.push({ ...step, seconds: 0, result: 'not run', problems: [`needs ${missing.join(', ')}`] });
        note(`${step.id}: not run, needs ${missing.join(', ')}`);
        continue;
      }
      const since = Date.now();
      note(`${step.id}: ${step.name}`);
      world.begin();
      try { await step.run(world); } catch (error) { world.problem(`it stops: ${error.stack.split('\n').slice(0, 4).join(' ')}`); }
      const { problems, checks, notes } = world;
      const failed = problems.length > 0;
      if (failed) await world.pictures(path.join(results, `run-${number}-${step.id}`));
      // What others build on is there even if one proof of the step failed.
      if (!failed || world.usable) world.saved.passed.push(step.id);
      table.push({ id: step.id, name: step.name, requirements: step.requirements, seconds: seconds(since), result: failed ? 'FAILED' : 'passed', checks, problems, notes });
      note(`${step.id}: ${failed ? 'FAILED' : 'passed'}, ${checks} proofs, ${seconds(since)} s`);
      fs.writeFileSync(stateFile, JSON.stringify(world.save()));
      ended = step.id === options.until;
    }
  } finally {
    await world.close();
  }
  return table;
}

function print(number, table, setup) {
  const width = Math.max(...table.map((row) => row.name.length), 4);
  console.log(`\nRun ${number}: the stack took ${setup} s, the steps ${table.reduce((sum, row) => sum + row.seconds, 0)} s\n`);
  console.log(`${'Step'.padEnd(width)}  ${'Time'.padStart(5)}  Result   Requirements`);
  for (const row of table) {
    console.log(`${row.name.padEnd(width)}  ${`${row.seconds} s`.padStart(5)}  ${row.result.padEnd(7)}  ${row.requirements.join(' ')}`);
    for (const problem of row.problems) console.log(`${' '.repeat(4)}! ${problem}`);
  }
  const uncovered = table.flatMap((row) => (row.notes || []).map((text) => `${row.name}: ${text}`));
  if (uncovered.length) console.log(`\nNot reached, and why:\n${uncovered.map((text) => `  - ${text}`).join('\n')}`);
}

const environmentFile = path.join(work, 'environment.json');
let failed = false;
if (options.continue) {
  const stack = Stack.from(JSON.parse(fs.readFileSync(environmentFile, 'utf8')));
  await stack.remember();
  const table = await journey(1, stack, fs.existsSync(stateFile) ? JSON.parse(fs.readFileSync(stateFile, 'utf8')) : undefined);
  print(1, table, 0);
  failed = table.some((row) => row.result !== 'passed');
} else {
  if (await Stack.isThere()) {
    console.error(`A stack ${PROJECT} is there already. Somebody else may use it: take another name with E2E_PROJECT, or remove it.`);
    process.exit(2);
  }
  fs.rmSync(work, { recursive: true, force: true });
  fs.mkdirSync(results, { recursive: true });
  const runs = Number(options.runs);
  let stack;
  for (let number = 1; number <= runs && !interrupted; number += 1) {
    const since = Date.now();
    const directory = path.join(work, `run-${number}`);
    fs.mkdirSync(directory);
    stack = new Stack(directory);
    let setup = 0;
    let table = [];
    try {
      note(`run ${number}: images, keys and certificates`);
      await stack.prepare();
      fs.writeFileSync(environmentFile, JSON.stringify(stack.settings()));
      note(`run ${number}: the stack starts from empty volumes`);
      await stack.up();
      setup = seconds(since);
      note(`run ${number}: everything is healthy after ${setup} s; the game is at ${SITE}, the admin site at ${ADMIN_SITE}`);
      fs.rmSync(stateFile, { force: true });
      table = await journey(number, stack);
    } catch (error) {
      table.push({ name: 'The stack', seconds: seconds(since), result: 'FAILED', requirements: ['REL-004'], problems: [error.message] });
    }
    const bad = table.some((row) => row.result !== 'passed');
    failed ||= bad;
    if (bad) await stack.saveLogs(path.join(results, `run-${number}-logs`)).catch((error) => note(String(error)));
    fs.writeFileSync(path.join(results, `run-${number}.json`), JSON.stringify({ setup, total: seconds(since), table }, null, 2));
    print(number, table, setup);
    if (!(options.keep && number === runs)) {
      await stack.down();
      fs.rmSync(directory, { recursive: true, force: true });
      note(`run ${number}: removed; it took ${Math.round((Date.now() - since) / 6000) / 10} minutes`);
    }
  }
  if (!options.keep) {
    if (!options['keep-images']) await stack.removeImages().catch((error) => note(String(error)));
    fs.rmSync(environmentFile, { force: true });
    fs.rmSync(stateFile, { force: true });
    if (await Stack.isThere()) { note('something of the stack is still there'); failed = true; }
  }
}
note(`${failed ? 'FAILED' : 'Everything passed'} after ${Math.round((Date.now() - started) / 6000) / 10} minutes. Details: ${results}`);
process.exit(failed ? 1 : 0);
