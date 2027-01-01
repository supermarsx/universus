// Fails when a document names something that is not there: a file, a heading, a
// Compose service or profile, a crate, a test, a setting or a route. Also when a
// requirement has no line in specification/requirement-tests.md, or that line names
// a test that does not exist. And when the tables of docs/server-admin/settings.md
// differ from the settings that the Compose files and the programs read.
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

/** They look like settings. */
const CARGO_SETTINGS = new Set(['CARGO_PROFILE_DEV_DEBUG', 'CARGO_PROFILE_TEST_DEBUG']);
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
  const historical = /^> \*\*Historical/.test(text);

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
    for (const part of code.split(/[\n;&|]/)) {
      if (/\bcargo\s/.test(part)) continue;
      for (const [, name] of part.matchAll(/--profile[ =]([\w-]+)/g)) {
        if (!known.profiles.has(name)) say(line, `Compose has no profile ${name}`);
      }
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
      if (!known.settings.has(name) && !SQL_WORDS.has(name) && !CARGO_SETTINGS.has(name)) say(line, `nothing reads the setting ${name}`);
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

/** The document that explains every setting, and the heading that begins its last part. */
const SETTINGS = 'docs/server-admin/settings.md';
const NOT_PASSED_ON = 'Not passed on by Compose';

/** What the tables of the settings chapter say: name -> { line, value, passed }. `value` is
 *  the default as Compose writes it, or `undefined` for "required". */
export function settingsTable(text) {
  const table = new Map();
  let passed = true;
  text.split(/\r?\n/).forEach((content, index) => {
    if (content === `## ${NOT_PASSED_ON}`) passed = false;
    const [, names, value] = content.match(/^\| (`[A-Z].*?`) \| (.*?) \| .+ \|$/) ?? [];
    if (!names) return;
    const codes = [...value.matchAll(/`([^`]*)`/g)].map((code) => code[1]);
    [...names.matchAll(/`([A-Z][A-Z0-9_]*)`/g)].forEach(([, name], at) => {
      const own = value === 'required' ? undefined : (codes[at] ?? codes[0] ?? '');
      table.set(name, { line: index + 1, value: own, passed, twice: table.has(name) });
    });
  });
  return table;
}

/** What Compose files take from .env: name -> set of defaults, `undefined` for "required".
 *  A plain `${NAME}` says nothing about the default. */
export function composeSettings(texts) {
  const found = new Map();
  const variable = /(?<!\$)\$\{([A-Z][A-Z0-9_]*)(?::?([-?])((?:[^{}]|\$\{[^{}]*\})*))?\}/g;
  const take = (text) => {
    for (const [, name, kind, rest] of text.matchAll(variable)) {
      if (!found.has(name)) found.set(name, new Set());
      if (kind === '?') found.get(name).add(undefined);
      if (kind === '-') {
        take(rest);
        // An older name that is required in its place makes this one required.
        if (/^\$\{[A-Z0-9_]+:?\?[^{}]*\}$/.test(rest)) found.get(name).add(undefined);
        else found.get(name).add(rest.replace(variable, (_, __, ___, inner) => inner ?? ''));
      }
    }
  };
  texts.forEach(take);
  return found;
}

/** Names that a program asks its environment for. These calls take other words. */
const NO_SETTINGS = new Set(['refused', 'Some', 'Ok', 'Err', 'format', 'env']);
export function programSettings(source) {
  const body = source.replaceAll('\r', '').replace(/\n#\[cfg\(test\)\]\n(?:pub(?:\([\w:]+\))? )?mod \w+ \{[\s\S]*$/, '');
  const word = '"([A-Z][A-Z0-9]*(?:_[A-Z0-9]+)+)"';
  const names = new Set();
  for (const [, call, name] of body.matchAll(new RegExp(`(\\w+)!?\\(\\s*(?:&?\\w+,\\s*)?${word}`, 'g'))) {
    // The provider reader builds keys from the prefix and literal suffixes.
    if (call === 'read_for' && name.endsWith('_LLM') && body.includes('format!("{prefix}_{name}")')) {
      for (const [, suffix] of body.matchAll(/\b(?:text|needed|number)\("([A-Z][A-Z_0-9]*)"/g)) {
        names.add(`${name}_${suffix}`);
      }
    } else if (!NO_SETTINGS.has(call)) names.add(name);
  }
  for (const [, name] of body.matchAll(new RegExp(`(?:const \\w+: &(?:'static )?str =|interval_env:)\\s*${word}`, 'g'))) {
    names.add(name);
  }
  return names;
}

/** Compares the settings chapter with what is really read, in both directions.
 *  `asked` are names that programs ask for, `written` all names in their code. */
export function judgeSettings(text, { compose, asked, written, example }) {
  const table = settingsTable(text);
  const wrong = [];
  const show = (value) => (value === undefined ? 'required' : value === '' ? 'empty' : value);
  for (const [name, { line, value, passed, twice }] of table) {
    const say = (what) => wrong.push(`${SETTINGS}:${line}: ${name} ${what}`);
    if (twice) say('is there twice');
    if (passed && !compose.has(name)) say('is not read by any Compose file');
    if (!passed && compose.has(name)) say(`is read by Compose and belongs above "${NOT_PASSED_ON}"`);
    if (!passed && !written.has(name)) say('is not read by any program');
    const real = passed && compose.has(name) ? [...compose.get(name)] : [];
    if (real.length && !real.includes(value)) say(`has the default ${show(real[0])}, not ${show(value)}`);
  }
  // Some programs put a name together: OAUTH_GOOGLE_ and CLIENT_ID.
  const covered = (name) => table.has(name) || [...table.keys()].some((one) => one.endsWith(`_${name}`));
  for (const name of compose.keys()) if (!table.has(name)) wrong.push(`${SETTINGS}: ${name} of the Compose files is missing`);
  for (const name of asked) if (!covered(name)) wrong.push(`${SETTINGS}: ${name}, which a program reads, is missing`);
  for (const name of example) if (!table.has(name)) wrong.push(`${SETTINGS}: ${name} of .env.example is missing`);
  return wrong;
}

function settingsOf(known) {
  const compose = known.files.filter((name) => /^docker-compose.*\.yml$/.test(name)).map(known.textOf);
  const asked = new Set();
  const written = new Set();
  for (const file of known.files) {
    // The two servers that are not programs of ours start with a script of ours.
    if (/^(cache|message-broker)\/entrypoint\.sh$/.test(file)) {
      for (const [, name] of known.textOf(file).matchAll(/\$\{([A-Z][A-Z0-9_]+)/g)) written.add(name);
    }
    if (!/^crates\/(?!platform-testkit\/)[\w-]+\/src\/.*\.rs$/.test(file)) continue;
    const text = known.textOf(file);
    for (const [, name] of text.matchAll(/\b([A-Z][A-Z0-9]*(?:_[A-Z0-9]+)+)\b/g)) written.add(name);
    if (!/(^|\/)(tests?|fake)(\/|\.rs$)|_tests?\.rs$/.test(file)) for (const name of programSettings(text)) {
      asked.add(name);
      written.add(name);
    }
  }
  const example = new Set([...known.textOf('.env.example').matchAll(/^#? ?([A-Z][A-Z0-9_]+)=/gm)].map((one) => one[1]));
  return { compose: composeSettings(compose), asked, written, example };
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
  if (documents.includes(SETTINGS)) wrong.push(...judgeSettings(known.textOf(SETTINGS), settingsOf(known)));
  for (const line of wrong) console.error(line);
  console.log(`${documents.length} documents, ${wrong.length} problems`);
  process.exitCode = wrong.length ? 1 : 0;
}

if (process.argv[1] && path.resolve(process.argv[1]) === fileURLToPath(import.meta.url)) {
  main(process.argv.slice(2).map((name) => name.replaceAll('\\', '/')));
}
