// Fails when a crate has an advisory that .cargo/audit.toml does not explain,
// when an explanation is outdated, or when an image or GitHub Action is not
// pinned to its content.
//
//   node scripts/check-dependencies.mjs              fetches the newest advisories
//   node scripts/check-dependencies.mjs --no-fetch   uses those already on disk
//
// Needs cargo-audit: cargo install cargo-audit --version 0.22.1 --locked
//
// CI should call it in a job of its own in .github/workflows/ci.yml, on every
// push and once a day (`on: schedule`), because new advisories appear without
// any change here. Do not make other jobs depend on it.

import { execFileSync, spawnSync } from 'node:child_process';
import { readFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import path from 'node:path';
import { fileURLToPath } from 'node:url';

const root = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '..');
const problems = [];

/** The entries of audit.toml: id, and what the comment above it says. */
export function readExceptions(text) {
  const entries = [];
  let comment = '';
  for (const line of text.split(/\r?\n/).map((part) => part.trim())) {
    const id = line.match(/^"(RUSTSEC-\d{4}-\d{4})",?$/)?.[1];
    if (id) {
      const [, name, version, review, reason] =
        comment.match(/^# (\S+) (\S+) \| review (\d{4}-\d{2}-\d{2}) \| (.{20,})$/) ?? [];
      entries.push({ id, name, version, review, reason });
    }
    comment = line;
  }
  return entries;
}

/** Compares what cargo-audit found with the exceptions. */
export function judge(found, exceptions, today) {
  const wrong = [];
  const key = (entry) => `${entry.id} ${entry.name} ${entry.version}`;
  const known = new Set(exceptions.map(key));
  const present = new Set(found.map(key));
  for (const entry of found) {
    if (!known.has(key(entry))) {
      wrong.push(`${entry.kind}: ${entry.name} ${entry.version} ${entry.id}: ${entry.title}`);
    }
  }
  for (const entry of exceptions) {
    if (!entry.name) {
      wrong.push(`audit.toml: ${entry.id} has no line "# crate version | review date | reason"`);
    } else if (!present.has(key(entry))) {
      wrong.push(`audit.toml: ${key(entry)} fits nothing any more; delete it`);
    } else if (entry.review < today) {
      wrong.push(`audit.toml: ${key(entry)} was to be looked at again by ${entry.review}`);
    }
  }
  return wrong;
}

/** Images and actions in one file that can change without a change here. */
export function unpinned(file, text) {
  const wrong = [];
  const stages = new Set(['scratch']);
  const isDockerfile = path.basename(file).startsWith('Dockerfile');
  for (const [index, line] of text.split(/\r?\n/).entries()) {
    const at = `${file}:${index + 1}`;
    if (isDockerfile) {
      const from = line.match(/^FROM\s+(?:--\S+\s+)*(\S+)(?:\s+AS\s+(\S+))?/i);
      if (!from) continue;
      if (!stages.has(from[1]) && !/@sha256:[0-9a-f]{64}$/.test(from[1])) {
        wrong.push(`${at}: ${from[1]} has no digest`);
      }
      if (from[2]) stages.add(from[2]);
      continue;
    }
    const image = line.match(/^\s*(?:- )?image:\s*["']?([^\s"'#]+)/)?.[1];
    // Images with the tag `local` are built here.
    if (image && !image.endsWith(':local') && !/@sha256:[0-9a-f]{64}$/.test(image)) {
      wrong.push(`${at}: ${image} has no digest`);
    }
    const action = line.match(/^\s*(?:- )?uses:\s*["']?([^\s"'#]+)/)?.[1];
    if (action && !action.startsWith('./') && !/@[0-9a-f]{40}$/.test(action)) {
      wrong.push(`${at}: ${action} is not pinned to a commit`);
    }
  }
  return wrong;
}

function audit() {
  // From another directory, so that cargo-audit shows the exceptions as well.
  const args = ['audit', '--json', '--file', path.join(root, 'Cargo.lock')];
  if (process.argv.includes('--no-fetch')) args.push('--no-fetch');
  const run = spawnSync('cargo', args, {
    cwd: tmpdir(),
    encoding: 'utf8',
    maxBuffer: 64 * 1024 * 1024,
  });
  let report;
  try {
    report = JSON.parse(run.stdout);
  } catch {
    throw new Error(`cargo audit gave no report: ${run.error ?? run.stderr}`);
  }
  if (!(report.database?.['advisory-count'] > 0) || !(report.lockfile?.['dependency-count'] > 0)) {
    throw new Error('cargo audit checked nothing');
  }
  const kinds = { vulnerability: report.vulnerabilities.list, ...report.warnings };
  return Object.entries(kinds).flatMap(([kind, list]) =>
    list.map((entry) => ({
      kind,
      id: entry.advisory?.id ?? 'withdrawn from crates.io',
      title: entry.advisory?.title ?? '',
      name: entry.package.name,
      version: entry.package.version,
    })),
  );
}

function main() {
  const exceptions = readExceptions(readFileSync(path.join(root, '.cargo/audit.toml'), 'utf8'));
  const found = audit();
  problems.push(...judge(found, exceptions, new Date().toISOString().slice(0, 10)));

  const files = execFileSync('git', ['ls-files', '-co', '--exclude-standard'], {
    cwd: root,
    encoding: 'utf8',
  })
    .split('\n')
    .filter((file) => /(^|\/)Dockerfile[^/]*$|\.ya?ml$/.test(file));
  for (const file of files) {
    let text;
    try {
      text = readFileSync(path.join(root, file), 'utf8');
    } catch (error) {
      if (error.code === 'ENOENT') continue; // deleted, but not yet committed
      throw error;
    }
    problems.push(...unpinned(file, text));
  }

  if (problems.length > 0) {
    console.error(problems.join('\n'));
    console.error(`\n${problems.length} problem(s). See the head of .cargo/audit.toml.`);
    process.exit(1);
  }
  console.log(`dependencies: ok (${found.length} explained, ${files.length} files with pins)`);
}

if (process.argv[1] && path.resolve(process.argv[1]) === fileURLToPath(import.meta.url)) main();
