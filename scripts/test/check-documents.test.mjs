// node --test scripts/test/check-documents.test.mjs
import assert from 'node:assert/strict';
import test from 'node:test';

import { anchors, judge, missingTests, routeShape, served, untested } from '../check-documents.mjs';

const files = {
  'docs/a.md': '# One: two (three)\n\n## Again\n\n## Again\n',
  'scripts/run.sh': '',
  'database/sql/steps/01_base.sql': '',
  'crates/app-one/tests/it.rs': 'fn it_works() {}',
};
const known = {
  folders: new Set(['docs', 'scripts', 'database', 'crates']),
  hasPath: (name) => Object.keys(files).some((file) => file === name || file.startsWith(`${name}/`)),
  matches: (glob) => Object.keys(files).some((file) => glob.test(file)),
  anchorsOf: (name) => anchors(files[name]),
  textOf: (name) => files[name],
  services: new Set(['rust-web', 'backup']),
  profiles: new Set(['monitoring']),
  crates: new Set(['app-one']),
  settings: new Set(['WEB_PORT']),
  routes: new Set(['/api/planets/:id/build', '/api/health'].map(routeShape)),
};
const problems = (text) => judge('docs/b.md', text, known).map((line) => line.replace(/^docs\/b\.md:/, ''));

test('what exists passes', () => {
  assert.deepEqual(
    problems(
      [
        'See [one](a.md#one-two-three), [two](a.md#again-1), [web](https://example.com/x).',
        'Run `scripts/run.sh`, `crates/app-one/tests/it.rs::it_works` or `cargo test -p app-one`.',
        'Steps are in `database/sql/steps/*.sql`; set `WEB_PORT`. Crate `app-one`.',
        '`POST /api/planets/:id/build`, `/game-api/api/health`, `/api/planets/*`, `/api/planets/7/build?x=1`',
        '```sh',
        'docker compose -f a.yml --profile monitoring logs -f rust-web',
        'docker compose exec backup scripts/run.sh',
        '```',
      ].join('\n'),
    ),
    [],
  );
});

test('each kind of mistake is found, with its line', () => {
  const wrong = [
    ['[x](gone.md)', /leads nowhere/],
    ['[x](a.md#nothing)', /no heading #nothing/],
    ['`scripts/gone.sh`', /no scripts\/gone\.sh/],
    ['`database/sql/steps/*.txt`', /there is no database/],
    ['`rust-core-engine`', /no service rust-core-engine/],
    ['`docker compose logs -f postgres`', /no service postgres/],
    ['`docker compose --profile gone up`', /no profile gone/],
    ['`docker-compose up -d`', /without a hyphen/],
    ['`cargo test -p app-two`', /no crate app-two/],
    ['`platform-gone`', /no crate platform-gone/],
    ['`crates/app-one/tests/it.rs::it_fails`', /has no it_fails/],
    ['`OLD_SETTING`', /setting OLD_SETTING/],
    ['`GET /api/gone`', /route \/api\/gone/],
  ];
  for (const [text, expected] of wrong) {
    const found = problems(`first line\n${text}`);
    assert.equal(found.length, 1, `${text}: ${found}`);
    assert.match(found[0], /^2: /);
    assert.match(found[0], expected);
  }
});

test('a historical document may name what is gone, but its links must work', () => {
  const text = '> **Historical document.** Old.\n\n`scripts/gone.sh` `rust-gone` [x](gone.md)';
  assert.deepEqual(problems(text), ['3: the link gone.md leads nowhere']);
});

test('routes are compared by their shape', () => {
  assert.equal(routeShape('/api/a/{id}/b/'), '/api/a/:/b');
  assert.ok(served('/api/planets/<id>/build', known.routes));
  assert.ok(!served('/api/planets', known.routes));
});

test('every requirement needs a test or a reason', () => {
  const table = [
    '| ABC-001 | `crates/app-one/tests/it.rs::it_works` |',
    '| ABC-002 |  |',
    '| ABC-003 | By hand: a person has to look at the pictures |',
    '| ABC-009 | `x` |',
  ].join('\n');
  const wrong = untested(new Set(['ABC-001', 'ABC-002', 'ABC-003', 'ABC-004']), table);
  assert.equal(wrong.length, 3);
  assert.match(wrong[0], /ABC-002 names no test/);
  assert.match(wrong[1], /ABC-004 is not in/);
  assert.match(wrong[2], /ABC-009 is no requirement/);
});

test('a test in the table of requirements must exist, also under a short name', () => {
  const table = [
    '| `one/` | `crates/app-one/tests/*.rs` |',
    '| ABC-001 | `one/it::it_works`, `crates/app-one/tests/it.rs::it_works` |',
    '| ABC-002 | `one/it::it_work` |',
    '| ABC-003 | `one/gone::it_works` |',
    '| ABC-004 | `two/it::it_works` |',
  ].join('\n');
  const wrong = missingTests(table, known);
  assert.equal(wrong.length, 3, String(wrong));
  assert.match(wrong[0], /:3: there is no test one\/it::it_work$/);
});
