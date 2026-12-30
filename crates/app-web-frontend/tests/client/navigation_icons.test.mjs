import assert from 'node:assert/strict';
import {readFileSync} from 'node:fs';
import test from 'node:test';

const read = file => readFileSync(new URL('../../' + file, import.meta.url), 'utf8');

test('every player destination has a distinct line drawing, including account and alliance tabs', () => {
  const sprite = read('static/icons.svg');
  const symbols = [...sprite.matchAll(/<symbol id="([^"]+)"[^>]*>(.*?)<\/symbol>/gs)];
  const artwork = new Map(symbols.map(([,id,body]) => [id,body.replace(/\s/g,'')]));
  assert.equal(artwork.size, symbols.length, 'duplicate sprite ID');
  const entries = read('src/nav.rs').split('fn nav_icon(')[1].split('\n}')[0];
  const routes = new Map([...entries.matchAll(/"(\/[^"]+)" => "([^"]+)"/g)].map(([,path,id]) => [path,id]));
  const seen = new Set();
  const check = id => {
    const shape = artwork.get(id);
    assert.ok(shape, 'missing drawing for ' + id);
    assert.ok(!seen.has(shape), 'repeated drawing for ' + id);
    assert.ok(!read('static/icons/icons.css').includes('.i-' + id + ' '), 'sprite obscured by atlas for ' + id);
    seen.add(shape);
  };
  for (const section of ['gameplay','social','commerce','account']) {
    const pages = read('src/pages/' + section + '.rs');
    const paths = [...pages.matchAll(/(?:path: |page\()"(\/[^"]+)"/g)].map(match => match[1]);
    assert.ok(paths.length, section);
    for (const path of paths.filter(path => !path.endsWith('.html'))) {
      assert.ok(routes.has(path), path);
      check(routes.get(path));
    }
  }
  check('sidebar-hide');
  check('sidebar-show');
});
