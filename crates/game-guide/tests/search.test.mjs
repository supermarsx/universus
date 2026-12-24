// The search of the reading site (UIX-032), with the indexes that the build of
// the guides wrote. `static_site.rs` runs this and gives the directory.
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import test from 'node:test';
import vm from 'node:vm';

const script = readFileSync(new URL('../assets/search.js', import.meta.url), 'utf8');
const { searchIn, marked } = vm.runInNewContext(`(() => { ${script}\nreturn { searchIn, marked }; })()`);

function rowsOf(name) {
  const self = {};
  vm.runInNewContext(readFileSync(`${process.env.GUIDES}/search/${name}.js`, 'utf8'), { self });
  return self.guideIndex.flatMap((book) => book.rows);
}
const player = (tag) => searchIn(rowsOf(`player-${tag}`));
const first = (hits) => hits[0] && `${hits[0].address}`.replace(/^player\/[^/]+\//, '');

// How many of 20 questions show a right chapter among the first three. The
// blind ones were written by somebody who had not seen the guide.
for (const [name, least] of [['questions', 19], ['questions-blind', 17]]) {
  test(`players find their chapter: ${name}`, (t) => {
    for (const [tag, questions] of Object.entries(JSON.parse(readFileSync(new URL(`${name}.json`, import.meta.url), 'utf8')))) {
      assert.equal(questions.length, 20, tag);
      const search = player(tag);
      const missed = questions.filter(([asked, wanted]) => {
        const chapters = [...new Set(search(asked).map((hit) => hit.address.split('/').pop().split('.html')[0]))];
        return !chapters.slice(0, 3).some((chapter) => wanted.includes(chapter));
      });
      t.diagnostic(`${tag}: ${questions.length - missed.length} of 20`);
      assert.ok(questions.length - missed.length >= least, `${tag} misses ${JSON.stringify(missed)}`);
    }
  });
}

test('all words in one section come first, then on one page, then most of them', () => {
  const search = searchIn([
    ['a#one', 'Alpha', 'One', 'red'], ['a#two', 'Alpha', 'Two', 'green'],
    ['b#one', 'Beta', 'One', 'red green'], ['c#one', 'Gamma', 'One', 'red'], ['d#one', 'Delta', 'One', 'nothing of it'],
  ]);
  assert.equal(search('red green').map((hit) => hit.address.split('#')[0]).join(), 'b,a,c');
});

test('a heading comes before a text that only mentions the word', () => {
  const search = player('en-US');
  assert.match(first(search('expeditions')), /^expeditions/);
  assert.match(first(search('vacation mode')), /^vacation/);
  assert.match(first(search('two-step login')), /^account/);
});

test('parts of words are enough, and an unknown word hides nothing', () => {
  const search = player('en-US');
  assert.match(first(search('expedi')), /^expeditions/);
  assert.match(first(search('deuterium phalanx')), /^moons/);
  assert.equal(first(search('expeditions zzzzzz')), first(search('expeditions')));
});

test('accents and capitals do not matter', () => {
  for (const [tag, one, other] of [
    ['es-ES', 'energia', 'ENERGÍA'], ['fr-FR', 'deuterium', 'Deutérium'],
    ['pt-PT', 'expedicoes', 'expedições'], ['de-DE', 'flotten', 'FLOTTEN'],
    ['it-IT', 'velocita', 'velocità'], ['pt-PT', 'nave ja perdida', 'nave já perdida'],
  ]) {
    const search = player(tag);
    const found = search(one).map((hit) => hit.address);
    assert.ok(found.length, `${tag} ${one}`);
    assert.deepEqual(search(other).map((hit) => hit.address), found, tag);
  }
});

test('small typing errors are forgiven, in short words none', () => {
  const search = player('en-US');
  for (const typed of ['expeditoin', 'vaccation', 'aliance', 'espionnage', 'deuterum']) assert.ok(search(typed).length, typed);
  assert.match(first(search('expeditoin')), /^expeditions/);
  assert.equal(search('xqz').length, 0);
});

test('if nothing is found, the nearest chapters are offered', () => {
  const search = player('en-US');
  for (const asked of ['', '   ', '!?', 'xqzzy qqwx']) {
    assert.equal(search(asked).length, 0, asked);
    assert.equal(search.nearest(asked).length, 3, asked);
  }
  assert.match(first(search.nearest('hxpxditions')), /^expeditions/);
});

test('hostile words are only words', () => {
  const search = player('en-US');
  const long = 'a'.repeat(100000);
  for (const asked of ['<script>alert(1)</script>', '.*', '(((((', '\\', '__proto__', 'constructor', '%00', '\u0000\u202e', long, `${long} `.repeat(3), '𝕏'.repeat(500), 'a b c d e f g h i j k l']) {
    const began = performance.now();
    assert.ok(search(asked).length <= 20);
    assert.ok(performance.now() - began < 1000, `${asked.slice(0, 20)} takes too long`);
  }
  const hostile = searchIn([['x.html', '<b>Title</b>', '', 'An <img src=x onerror=alert(1)> text']]);
  const [hit] = hostile('img');
  assert.equal(hit.excerpt, 'An <img src=x onerror=alert(1)> text', 'the text stays as it is, and the page writes it as text');
});

test('what was looked for is marked, and nothing gets lost', () => {
  const pieces = marked('Énergie et énergies', ['energie']);
  assert.equal(pieces.map(([text]) => text).join(''), 'Énergie et énergies');
  assert.deepEqual([...pieces].filter(([, found]) => found).map(([text]) => text), ['Énergie', 'énergie']);
});

test('all guides together answer while somebody types', () => {
  const search = searchIn(['player-en-US', 'moderator', 'staff', 'server', 'developer'].flatMap(rowsOf));
  search('warm');
  for (const asked of ['b', 'backup', 'appeal', 'databsae', 'restore backup']) {
    const began = performance.now();
    assert.ok(search(asked).length, asked);
    assert.ok(performance.now() - began < 500, `${asked}: ${performance.now() - began} ms`);
  }
});
