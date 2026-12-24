// Fails when a crate has an advisory that .cargo/audit.toml does not explain,
// when an explanation is outdated, when an image or GitHub Action is not pinned to
// its content, or when a crate or image is not free software (scripts/licences.json).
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

/** Whether an SPDX expression leaves a choice of approved licences only. */
export function isOpen(expression, approved) {
  const words = expression.replaceAll('/', ' OR ').match(/[()]|[^\s()]+/g) ?? [];
  let at = 0;
  // Reads to the end even when the answer is known.
  const one = () => {
    if (words[at] === '(') {
      at += 1;
      const inner = any();
      at += 1;
      return inner;
    }
    const name = words[at];
    at += 1;
    // An exception only permits more.
    if (words[at] === 'WITH') at += 2;
    return approved.has(name);
  };
  const all = () => {
    let good = one();
    while (words[at] === 'AND') {
      at += 1;
      good = one() && good;
    }
    return good;
  };
  const any = () => {
    let good = all();
    while (words[at] === 'OR') {
      at += 1;
      good = all() || good;
    }
    return good;
  };
  return any() && at === words.length;
}

/** Crates that are neither under an approved licence nor explained. */
export function closedCrates(packages, { approved, crates }) {
  const open = new Set(approved);
  const wrong = [];
  const used = new Set();
  for (const { name, version, license } of packages) {
    if (license && isOpen(license, open)) continue;
    used.add(name);
    const known = crates[name];
    if (known?.licence === license && known.reason?.length > 20) continue;
    wrong.push(`crate ${name} ${version} has the licence ${license ?? '(none given)'}, which is not in scripts/licences.json`);
  }
  for (const name of Object.keys(crates)) {
    if (!used.has(name)) wrong.push(`scripts/licences.json: the crate ${name} needs no exception`);
  }
  return wrong;
}

/** Images of others that a file names: without tag and digest, and by line. */
export function imagesIn(file, text) {
  const found = [];
  for (const [index, line] of text.split(/\r?\n/).entries()) {
    const names = [...line.matchAll(/(?<![\w./-])([a-z0-9][\w./-]*):[\w.-]+@sha256:[0-9a-f]{64}/g)].map((one) => one[1]);
    // What the public knows by a short name and is not free, however it is written.
    const short = line.match(/(?<![\w./@-])((?:redis|mongo|elasticsearch|redis\/[\w-]+|mongodb\/[\w-]+|elastic\/[\w-]+)):(?:\d|latest\b|alpine\b)/)?.[1];
    if (short) names.push(short);
    for (const name of names) found.push({ name: name.replace(/^(?:docker\.io\/)?(?:library\/)?/, ''), at: `${file}:${index + 1}` });
  }
  return found;
}

/** Images whose licence nobody has looked at, or that are not free and not explained. */
export function closedImages(found, { approved, images }) {
  const open = new Set(approved);
  const wrong = [];
  for (const { name, at } of found) {
    const known = images[name];
    if (!known) wrong.push(`${at}: the licence of the image ${name} is not in scripts/licences.json`);
    else if (!isOpen(known.licence, open) && !(known.reason?.length > 20)) {
      wrong.push(`${at}: the image ${name} is not free software (${known.licence})`);
    }
  }
  const names = new Set(found.map((one) => one.name));
  for (const name of Object.keys(images)) {
    if (!names.has(name)) wrong.push(`scripts/licences.json: nothing uses the image ${name}`);
  }
  return wrong;
}

function crates() {
  const text = execFileSync('cargo', ['metadata', '--format-version', '1', '--locked'], {
    cwd: root,
    encoding: 'utf8',
    maxBuffer: 256 * 1024 * 1024,
  });
  // Our own have no source.
  return JSON.parse(text).packages.filter((one) => one.source);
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
    .filter((file) => /(^|\/)Dockerfile[^/]*$|\.(ya?ml|rs|mjs|js|sh|ps1)$/.test(file));
  const licences = JSON.parse(readFileSync(path.join(root, 'scripts/licences.json'), 'utf8'));
  const images = [];
  let pinned = 0;
  for (const file of files) {
    let text;
    try {
      text = readFileSync(path.join(root, file), 'utf8');
    } catch (error) {
      if (error.code === 'ENOENT') continue; // deleted, but not yet committed
      throw error;
    }
    // Its own examples are no images that anybody starts.
    if (!file.endsWith('check-dependencies.test.mjs')) images.push(...imagesIn(file, text));
    if (!/Dockerfile[^/]*$|\.ya?ml$/.test(file)) continue;
    pinned += 1;
    problems.push(...unpinned(file, text));
  }
  const packages = crates();
  problems.push(...closedCrates(packages, licences), ...closedImages(images, licences));

  if (problems.length > 0) {
    console.error(problems.join('\n'));
    console.error(`\n${problems.length} problem(s). See the heads of .cargo/audit.toml and scripts/licences.json.`);
    process.exit(1);
  }
  console.log(
    `dependencies: ok (${found.length} explained, ${pinned} files with pins, licences of ${packages.length} crates and ${Object.keys(licences.images).length} images)`,
  );
}

if (process.argv[1] && path.resolve(process.argv[1]) === fileURLToPath(import.meta.url)) main();
