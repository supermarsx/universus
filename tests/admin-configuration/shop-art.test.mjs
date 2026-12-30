import test from 'node:test';
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { browser } from './driver.mjs';

const read = path => readFileSync(new URL('../../crates/' + path, import.meta.url), 'utf8');
test('staff shop rows share player product photographs and never interpret product codes as markup', async t => {
  const shared = read('app-web-frontend/src/client/commerce/shared.js').split('  const shopLine =')[0];
  const admin = read('app-admin-web/src/client/configuration/commerce.js');
  const render = new Function(shared + admin.slice(admin.indexOf('function productCell('), admin.indexOf("registerView('shop'")) + 'return productCell;')();
  const assets = read('app-admin-web/src/assets.rs');
  const sheet = read('app-web-frontend/src/styles/shop_art.css').replace(/url\(static:([\w-]+\.webp)\)/g, (_, file) => {
    assert.ok(assets.includes('shared!("art/' + file + '")'), file);
    const raw = readFileSync(new URL('../../crates/app-web-frontend/static/art/' + file, import.meta.url));
    return 'url(data:image/webp;base64,' + raw.toString('base64') + ')';
  });
  const portraits = {
    uwu:'uwu', boss:'office-outlaw', 'space-mate':'space-mate', blackhole:'event-horizon',
    'programmer-socks':'programmer-socks', voidwhale:'void-whale', archivist:'archivist',
    spore:'spore', solaris:'solaris', eclipse:'eclipse'
  };
  const photos = Object.keys(portraits).map(key => render(key+'-avatar','cosmetic',key)).join('');
  const html = ['officer-admiral','pack-advanced','matrix-cruiser','comet-avatar','fleet-green','spring-light','im-rich-badge','<bad>'].map(code => render(code,'cosmetic','Name')).join('');
  assert.doesNotMatch(html, /<bad>/);
  assert.match(html, /shop-legends shop-x0 shop-y3/);
  const chrome = await browser();
  t.after(() => chrome.close());
  const tab = await chrome.tab();
  const styles = read('app-web-frontend/src/styles/tokens.css') + sheet + read('app-admin-web/src/styles/admin.css');
  await tab.js(`(() => {document.head.appendChild(document.createElement('style')).textContent = ${JSON.stringify(styles)};document.body.className='admin';document.body.innerHTML=${JSON.stringify(html)};return true;})()`);
  assert.equal(await tab.js(`[...document.querySelectorAll('.product-cell .shop-art')].filter(el=>el.offsetWidth>0 && el.offsetWidth===el.offsetHeight && getComputedStyle(el).backgroundImage.startsWith('url(')).length`),8);
  await tab.js(`document.body.innerHTML = ${JSON.stringify(photos)}`);
  const actual = await tab.js(`Promise.all([...document.querySelectorAll('.product-cell .shop-art')].map(async el => {
    const css = getComputedStyle(el);
    const img = new Image();
    img.src = css.backgroundImage.split('"')[1];
    await img.decode();
    return [css.backgroundSize,img.naturalWidth,img.naturalHeight,img.src.split(',')[1]];
  }))`);
  assert.equal(actual.length,Object.keys(portraits).length);
  Object.values(portraits).forEach((name,index) => {
    const bytes = readFileSync(new URL('../../crates/app-web-frontend/static/art/' + name + '.webp', import.meta.url));
    assert.deepEqual(actual[index].slice(0,3),['cover',384,384]);
    assert.ok(bytes.equals(Buffer.from(actual[index][3],'base64')),name);
  });
});
