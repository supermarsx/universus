// Fails when a document names something that is not there: a file, a heading, a
// Compose service or profile, a crate, a test, a setting or a route. Also when a
// requirement has no line in specification/requirement-tests.md, or that line names
// a test that does not exist.
//
//   node scripts/check-documents.mjs             every document
//   node scripts/check-documents.mjs docs a.md   only those below these paths
//
// A document whose first line begins with "> **Historical" is a record of the past.
// Only its links are checked. It needs git and Node, nothing else, and takes seconds.
//
// CI should call it in the job `checks` of .github/workflows/ci.yml, together with
// its test, before the toolchain is installed:
//
//   - name: Documents name only what exists
//     run: |
//       node --test scripts/test/check-documents.test.mjs
//       node scripts/check-documents.mjs

import { execFileSync } from 'node:child_process';
import { existsSync, readFileSync } from 'node:fs';
import path from 'node:path';
import { fileURLToPath } from 'node:url';

/** Notes of the owner about earlier plans. Like historical documents, until the owner
 *  decides what becomes of them. Do not add documents that describe the program. */
const NOTES = new Set([
  'TODO.md',
  'crates/platform-consensus/TODO.md',
  'crates/platform-tenancy/TODO.md',
  'docs/consensus-tests.md',
  'docs/spec-gap-analysis.md',
  'docs/tenant-routing.md',
  'docs/worker-runtime-tests.md',
]);

/** They look like settings. */
const SQL_WORDS = new Set(['CURRENT_USER', 'SESSION_USER', 'CURRENT_TIMESTAMP']);

const root = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '..');

/** The id GitHub gives a heading. */
export function anchor(heading) {
  return heading
    .replace(/\[([^\]]*)\]\([^)]*\)/g, '$1')
    .toLowerCase()
    .replace(/[^\p{L}\p{N}\s_-]/gu, '')
    .trim()
    .replace(/\s/g, '-');
}

/** Every heading id of a document, also of repeated headings. */
export function anchors(text) {
  const ids = new Set();
  let fenced = false;
  for (const line of text.split(/\r?\n/)) {
    if (/^\s*(```|~~~)/.test(line)) fenced = !fenced;
    const heading = !fenced && line.match(/^#{1,6}\s+(.*?)\s*#*$/)?.[1];
    if (heading) {
      const id = anchor(heading);
      let name = id;
      for (let n = 1; ids.has(name); n += 1) name = `${id}-${n}`;
      ids.add(name);
    }
  }
  return ids;
}

/** `/api/a/:id/b`, `/api/a/{x}/b` and `/api/a/<x>/b?c=1` are the same route. */
export function routeShape(route) {
  return route
    .replace(/[?#].*$/, '')
    .replace(/(<[^>]*>|\{[^}]*\}|:[A-Za-z_]+|\*[A-Za-z_]+)/g, ':')
    .replace(/[.,;:]+$/, (end) => (end[0] === ':' ? ':' : ''))
    .replace(/\/$/, '');
}

/** Whether a route from a document is served; `*` at its end stands for the rest. */
export function served(route, shapes) {
  const shape = routeShape(route.replace(/^\/game-api/, ''));
  if (shape.endsWith('*')) {
    const start = shape.slice(0, -1);
    return [...shapes].some((known) => known.startsWith(start));
  }
  if (shapes.has(shape)) return true;
  // An example may give a number or name where the route has a parameter.
  const parts = shape.split('/');
  return [...shapes].some((known) => {
    const other = known.split('/');
    return (
      other.length === parts.length &&
      other.every((part, index) => part === parts[index] || (part === ':' && parts[index] !== ''))
    );
  });
}

/** The pieces of a document that name things: code spans and code blocks, by line. */
export function codeOf(text) {
  const pieces = [];
  let fenced = false;
  text.split(/\r?\n/).forEach((line, index) => {
    if (/^\s*(```|~~~)/.test(line)) {
      fenced = !fenced;
    } else if (fenced) {
      pieces.push({ line: index + 1, code: line, block: true });
    } else {
      for (const [, , code] of line.matchAll(/(`+)(.+?)\1(?!`)/g)) {
        pieces.push({ line: index + 1, code: code.trim(), block: false });
      }
    }
  });
  return pieces;
}

/** Turns `a/{b,c}/*.sql` into a pattern for file names. */
function pattern(glob) {
  const source = glob
    .replace(/[.+^$()|[\]\\]/g, '\\$&')
    .replace(/<[^>]*>/g, '[^/]+')
    .replace(/\{([^}]*)\}/g, (_, list) => `(${list.split(',').join('|')})`)
    .replace(/\*\*/g, '\u0000')
    .replace(/\*/g, '[^/]*')
    .replace(/\u0000/g, '.*');
  return new RegExp(`^${source}(/.*)?$`);
}

/** Finds what a document gets wrong. `known` says what the repository has. */
export function judge(file, text, known) {
  const wrong = [];
  const say = (line, what) => wrong.push(`${file}:${line}: ${what}`);
  const folder = path.posix.dirname(file);
  const historical = /^> \*\*Historical/.test(text) || NOTES.has(file);

  text.split(/\r?\n/).forEach((content, index) => {
    const plain = content.replace(/(`+)(.+?)\1(?!`)/g, '');
    for (const [, link] of plain.matchAll(/\]\(<?([^)\s>]+)>?(?:\s+"[^"]*")?\)/g)) {
      if (/^[a-z][a-z+.-]*:/i.test(link)) continue;
      const [target, id] = link.split('#');
      const wanted = target ? path.posix.normalize(path.posix.join(folder, target)) : file;
      if (target && !known.hasPath(wanted)) say(index + 1, `the link ${link} leads nowhere`);
      else if (id && wanted.endsWith('.md') && !known.anchorsOf(wanted).has(id)) {
        say(index + 1, `${wanted} has no heading #${id}`);
      }
    }
  });
  if (historical) return wrong;

  for (const { line, code, block } of codeOf(text)) {
    // Files: whatever begins with a folder of this repository. A README may also
    // name them as seen from its own folder.
    for (const [, found] of code.matchAll(/(?:^|[\s"'=(:]|\.\/)((?:[\w.-]+\/)+[\w.*{},<>-]+)/g)) {
      const name = found.replace(/[.,;:]+$/, '').replace(/::.*$/, '');
      if (!known.folders.has(name.split('/')[0])) continue;
      const exists = (one) => (/[*{<]/.test(one) ? known.matches(pattern(one)) : known.hasPath(one));
      if (!exists(name) && !exists(path.posix.join(folder, name))) say(line, `there is no ${name}`);
    }
    // Compose.
    if (/\bdocker-compose\s+(up|down|build|exec|logs|restart|ps)\b/.test(code)) {
      say(line, 'the command is "docker compose", without a hyphen');
    }
    for (const [name] of code.matchAll(/(?<![\w/-])rust-[a-z]+(-[a-z]+)*\b(?![\w./])/g)) {
      if (!known.services.has(name)) say(line, `Compose has no service ${name}`);
    }
    const command = code.match(
      /docker compose\s+(?:-{1,2}[\w-]+(?:[ =](?!up|exec|logs|restart)[\w./:-]+)?\s+)*(exec|logs|restart)\s+([^|;&]*)/,
    );
    if (command) {
      const name = command[2].split(/\s+/).find((word) => /^[a-z]/.test(word));
      if (name && !known.services.has(name)) say(line, `Compose has no service ${name}`);
    }
    for (const [, name] of code.matchAll(/--profile[ =]([\w-]+)/g)) {
      if (!known.profiles.has(name)) say(line, `Compose has no profile ${name}`);
    }
    if (/^\s*(npm|pnpm|yarn)\s/.test(code)) say(line, 'nothing here is built with npm');
    // Cargo.
    for (const [, name] of code.matchAll(/cargo [^|;&]*?-p ([\w-]+)/g)) {
      if (!known.crates.has(name)) say(line, `there is no crate ${name}`);
    }
    if (!block && /^(app|platform|game|adapter)-[a-z]+(-[a-z]+)*$/.test(code) && !known.crates.has(code)) {
      say(line, `there is no crate ${code}`);
    }
    // Tests written as file::name.
    for (const [, source, name] of code.matchAll(/([\w./-]+\.(?:rs|mjs))::(\w+)/g)) {
      if (known.hasPath(source) && !known.textOf(source).includes(name)) {
        say(line, `${source} has no ${name}`);
      }
    }
    // Settings.
    for (const [name] of code.matchAll(
      /(?<![\w$%{<-])[A-Z][A-Z0-9]*(?:_[A-Z0-9]+)+(?![\w*(<]|\.md\b)/g,
    )) {
      if (!known.settings.has(name) && !SQL_WORDS.has(name)) say(line, `nothing reads the setting ${name}`);
    }
    // Routes.
    for (const [name] of code.matchAll(/(?<![\w.}>-])(?:\/game-api)?\/api\/[\w/:{}<>*.-]+/g)) {
      if (!served(name, known.routes)) say(line, `no service has the route ${name}`);
    }
  }
  return wrong;
}

/** Requirements without a test in the table, and lines of the table without a requirement. */
export function untested(requirements, table) {
  const lines = new Map();
  for (const line of table.split(/\r?\n/)) {
    const [, id, proof] = line.match(/^\| ([A-Z][A-Z0-9]{2}-\d{3}) \| (.*?) \|$/) ?? [];
    if (id) lines.set(id, proof);
  }
  const wrong = [];
  for (const id of requirements) {
    if (!lines.has(id)) wrong.push(`${id} is not in requirement-tests.md`);
    else if (!/`[^`]+`|^(Withdrawn|By hand|Open): .{10,}/.test(lines.get(id))) {
      wrong.push(`${id} names no test, and does not say "By hand:", "Open:" or "Withdrawn:" with a reason`);
    }
  }
  for (const id of lines.keys()) {
    if (!requirements.has(id)) wrong.push(`requirement-tests.md: ${id} is no requirement`);
  }
  return wrong;
}

/** Tests that requirement-tests.md names and nobody wrote. Its first table explains the
 *  short names: `db/` stands for `crates/platform-db/tests/*_postgres.rs`. */
export function missingTests(table, known) {
  const shorts = new Map();
  for (const [, short, file] of table.matchAll(/^\| `(\w+)\/` \| `([^`*]*\*[^`]*)` \|/gm)) shorts.set(short, file);
  const wrong = [];
  table.split(/\r?\n/).forEach((line, index) => {
    for (const [, test] of line.matchAll(/`([^`]*::[^`]*)`/g)) {
      const [, short, rest, name] = test.match(/^(\w+)\/([\w/-]+)::(\w+)$/) ?? [];
      const file = shorts.has(short) ? shorts.get(short).replace(/\*+/, rest) : test.split('::')[0];
      const fn = name ?? test.split('::')[1];
      if (!known.hasPath(file) || !new RegExp(`\\bfn ${fn}\\(`).test(known.textOf(file))) {
        wrong.push(`requirement-tests.md:${index + 1}: there is no test ${test}`);
      }
    }
  });
  return wrong;
}

function repository() {
  const files = execFileSync('git', ['ls-files', '-co', '--exclude-standard'], {
    cwd: root,
    encoding: 'utf8',
    maxBuffer: 1 << 26,
  })
    .split('\n')
    .filter((name) => name && existsSync(path.join(root, name)));
  const all = new Set(files);
  const folders = new Set();
  for (const file of files) {
    for (let at = path.posix.dirname(file); at !== '.'; at = path.posix.dirname(at)) folders.add(at);
  }
  const texts = new Map();
  const textOf = (name) => {
    if (!texts.has(name)) texts.set(name, readFileSync(path.join(root, name), 'utf8'));
    return texts.get(name);
  };

  const services = new Set();
  const profiles = new Set();
  for (const file of files.filter((name) => /^docker-compose.*\.yml$/.test(name))) {
    let inside = false;
    for (const line of textOf(file).split(/\r?\n/)) {
      if (/^\S/.test(line)) inside = /^services:/.test(line);
      const name = inside && line.match(/^ {2}([a-z][\w-]*):/)?.[1];
      if (name) services.add(name);
      for (const word of line.match(/^\s+profiles: \[(.*)\]/)?.[1].split(',') ?? []) {
        profiles.add(word.trim());
      }
    }
  }

  const settings = new Set();
  const routes = new Set();
  for (const file of files) {
    const isCode = /\.(rs|mjs|js|sh|ps1|ya?ml|sql|toml|conf)$|Dockerfile|\.env\.example$/.test(file);
    // The checker and its test name things that do not exist.
    if (!isCode || /check-documents/.test(file)) continue;
    const text = textOf(file);
    for (const [name] of text.matchAll(/\b[A-Z][A-Z0-9]*(?:_[A-Z0-9]+)+\b/g)) settings.add(name);
    // The settings of a sign-in provider are put together from its name.
    if (/^crates\/[\w-]+\/src\/.*\.rs$/.test(file)) {
      for (const [, name] of text.matchAll(/"(\/[\w:/{}*.-]+)"/g)) routes.add(routeShape(name));
    }
  }
  return {
    files,
    folders: new Set([...folders].filter((name) => !name.includes('/'))),
    hasPath: (name) => all.has(name) || folders.has(name.replace(/\/$/, '')),
    matches: (glob) => files.some((name) => glob.test(name)) || [...folders].some((name) => glob.test(name)),
    anchorsOf: (name) => anchors(textOf(name)),
    textOf,
    services,
    profiles,
    crates: new Set(files.map((name) => name.match(/^crates\/([\w-]+)\/Cargo\.toml$/)?.[1]).filter(Boolean)),
    settings,
    routes,
  };
}

function main(only) {
  const known = repository();
  const documents = known.files.filter(
    (name) => name.endsWith('.md') && (!only.length || only.some((start) => name.startsWith(start))),
  );
  const wrong = documents.flatMap((file) => judge(file, known.textOf(file), known));
  const table = 'specification/requirement-tests.md';
  if (!only.length && known.hasPath(table)) {
    const requirements = new Set();
    for (const file of known.files.filter((name) => /^specification\/[\w-]+\.md$/.test(name))) {
      for (const [, id] of known.textOf(file).matchAll(/^- \*\*([A-Z][A-Z0-9]{2}-\d{3})\*\*/gm)) {
        requirements.add(id);
      }
    }
    wrong.push(...untested(requirements, known.textOf(table)), ...missingTests(known.textOf(table), known));
  }
  for (const line of wrong) console.error(line);
  console.log(`${documents.length} documents, ${wrong.length} problems`);
  process.exitCode = wrong.length ? 1 : 0;
}

if (process.argv[1] && path.resolve(process.argv[1]) === fileURLToPath(import.meta.url)) {
  main(process.argv.slice(2).map((name) => name.replaceAll('\\', '/')));
}
