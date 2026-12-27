import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { test } from 'node:test';
import { browser } from './driver.mjs';

const read = path => readFileSync(new URL('../../crates/' + path, import.meta.url), 'utf8');
test('admin uses decoded game photographs with the staff asset prefix and a line fallback', async t => {
  const chrome = await browser();
  t.after(() => chrome.close());
  const tab = await chrome.tab();
  const names = ['metal','crystal','deuterium','energy','darkMatter'];
  const files = names.map(name => (name === 'darkMatter' ? 'dark_matter' : name) + '-128.webp');
  const bytes = files.map(file => {
    assert.ok(read('app-admin-web/src/assets.rs').includes('shared!("objects/' + file + '")'));
    return 'data:image/webp;base64,' + readFileSync(new URL('../../crates/app-web-frontend/static/objects/' + file, import.meta.url)).toString('base64');
  });
  const css = ['tokens','base','shell','components','resource_pictures'].map(name => read('app-web-frontend/src/styles/' + name + '.css')).join('\n');
  const paths = await tab.js(`(() => {
    document.head.appendChild(document.createElement('style')).textContent = ${JSON.stringify(css)};
    const meta = () => '/staff/assets/icons.svg', escapeHtml = String;
    ${read('app-admin-web/src/client/resources.js')}
    ${read('app-web-frontend/src/client/components.js').split('/**')[0]}
    ${read('app-web-frontend/src/client/image_effects.js')}
    const node = document.createElement('div');
    node.innerHTML = ${JSON.stringify(names)}.map(icon).join('') + icon('account');
    const images = [...node.querySelectorAll('img')];
    const urls = images.map(i => i.getAttribute('src'));
    images.forEach((image,index) => image.src = ${JSON.stringify(bytes)}[index]);
    document.body.append(node);
    return urls;
  })()`);
  assert.deepEqual(paths, files.map(file => '/staff/assets/' + file));
  assert(await tab.until('document.querySelectorAll(".resource-picture[data-effects-ready]").length===5'));
  assert(await tab.js('[...document.images].every(i => i.naturalWidth===128 && getComputedStyle(i).visibility==="visible" && i.width===i.height)'));
  await tab.js('document.images[0].src="data:,"');
  assert(await tab.until('getComputedStyle(document.images[0]).visibility==="hidden" && getComputedStyle(document.querySelector(".resource-picture svg")).visibility==="visible"'));
});
