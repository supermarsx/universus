// What the accessibility tests ask of a page. The functions named `in...` run
// inside the page.
import fs from 'node:fs';
import path from 'node:path';
import { GAME, check, sleep, sql } from '../admin-configuration/driver.mjs';

const { AXE, SHOTS } = process.env;

/** Every size that has to work. 200 % is a laptop screen of 1440 by 900 at that zoom. */
export const SIZES = {
  desktop: [1440, 900, false], tablet: [820, 1180, true], phone: [390, 844, true], narrow: [320, 640, true], 'zoom-200': [720, 450, false]
};

/** The colours of every theme, from the site's own style sheet, and those for high contrast. */
export async function themesOf(page, userId) {
  // The signed-in play bundle owns the swatches. Read the loaded rules so
  // personal CSS and branding cannot introduce extra palettes into this audit.
  const themes = await page.js(`(() => {
    const sheet = document.querySelector('link[rel="stylesheet"][href*="/play."]')?.sheet;
    if (!sheet) throw Error('missing signed-in play stylesheet');
    return [...sheet.cssRules].flatMap(rule => {
      const match = /^\\.swatch-([\\w-]+)$/.exec(rule.selectorText);
      return match ? [[match[1], rule.style.cssText]] : [];
    });
  })()`);
  if (themes.length < 6) throw Error(`only ${themes.length} themes found`);
  await sql(`INSERT INTO theme_preferences (user_id, high_contrast) VALUES (${userId}, TRUE) ON CONFLICT (user_id) DO UPDATE SET high_contrast = TRUE`);
  const own = await page.js("fetch('/look/page.css').then(r=>r.text())");
  const [, high] = own.match(/\{([^}]*--void:\s*#000000[^}]*)\}/) || [];
  await sql(`UPDATE theme_preferences SET high_contrast = FALSE WHERE user_id = ${userId}`);
  await page.go(`${GAME}/overview`);
  if (!high) throw Error('no colours for high contrast');
  return [...themes, ...themes.map(([name, tokens]) => [`${name} high contrast`, `${tokens};${high}`])];
}

export async function useAxe(page) {
  if (!AXE) throw Error('AXE has to name axe.min.js');
  // The policy of the site allows no scripts but its own; the debugger may.
  if (!await page.js('typeof axe==="object"')) await page.cdp('Runtime.evaluate', { expression: fs.readFileSync(AXE, 'utf8') });
}

const NAMES = "r=>r.violations.map(v=>v.id+': '+v.nodes.slice(0,4).map(n=>n.target.join(' ')+' '+(n.any[0]?.message||n.failureSummary||'').slice(0,200)+(n.any[0]?.relatedNodes||[]).slice(0,2).map(o=>' <- '+o.target.join(' ')).join('')).join(' | '))";
/**
 * All rules, and the one for the size of targets that axe leaves out unless
 * asked. The window is as high as the page meanwhile: what a fixed bar covers
 * at one place of scrolling is no small target. A long rail grows with the
 * window, so the page can still scroll then and starts from its top.
 */
export async function axe(page, [width, height, mobile]) {
  await useAxe(page);
  const tall = await page.js("document.querySelector('dialog[open]')?0:Math.min(12000,document.documentElement.scrollHeight)");
  if (tall > height) { await page.size(width, tall, mobile); await page.js("(scrollTo({top:0,behavior:'instant'}),1)"); await sleep(80); }
  const found = await page.js(`axe.run(document,{resultTypes:['violations'],rules:{'target-size':{enabled:true}}}).then(${NAMES})`);
  if (tall > height) await page.size(width, height, mobile);
  return found;
}

/**
 * Contrast in a theme. axe does not judge text over a gradient, and most
 * surfaces of the design have a faint one, so it would find nothing without
 * looking. Here each surface has the lightest colour of its gradient instead.
 */
const FLAT = `*,*::before,*::after{background-image:none!important;transition:none!important}
  :root{--surface:color-mix(in srgb,var(--flat-surface),white 3.5%)!important}`;
/** The light behind the admin site where it is brightest, everywhere: the 30 % of `body.app` in admin.css. */
export const ADMIN_LIGHT = 'body.app.admin{background-color:color-mix(in srgb,var(--line) 30%,var(--void))!important}';
export async function contrast(page, tokens, more = '') {
  await useAxe(page);
  const surface = tokens.match(/--surface:\s*(#[0-9a-f]+)/gi).at(-1).split(':')[1].trim();
  await page.js(`(()=>{const s=globalThis.__theme||=new CSSStyleSheet();s.replaceSync(${JSON.stringify(`html:root:root{${tokens};--flat-surface:${surface}}${FLAT}${more}`)});document.adoptedStyleSheets=[s];return 1})()`);
  const found = await page.js("axe.run(document,{runOnly:['color-contrast','link-in-text-block'],resultTypes:['violations','incomplete']}).then(r=>({bad:r.violations.flatMap(v=>v.nodes.slice(0,5).map(n=>n.target.join(' ')+' '+(n.any[0]?.message||n.failureSummary).slice(0,190))),unsure:r.incomplete.flatMap(v=>v.nodes.map(n=>n.target.join(' ')+' '+(n.any[0]?.data?.messageKey||''))),judged:r.passes.length}))");
  await page.js('(document.adoptedStyleSheets=[],1)');
  return found;
}

/** Drawn icons with different names that show the same place of a sheet, as the browser places them. */
export const sameIcons = (page) => page.js(`(()=>{
  const names = new Map();
  for (const icon of document.querySelectorAll('.icon')) {
    const { backgroundImage, backgroundPosition } = getComputedStyle(icon);
    const name = [...icon.classList].find((one) => one.startsWith('i-'));
    if (!name || !backgroundImage.includes('icons-')) continue;
    const sheet = backgroundImage.match(/icons-[a-z]+/)[0];
    const place = sheet + ' ' + backgroundPosition;
    names.set(place, (names.get(place) || new Set()).add(name));
  }
  return [...names].filter(([, all]) => all.size > 1).map(([place, all]) => place + ': ' + [...all].join(', '));
})()`);

/** Drawn icons that are stretched on this screen: more pixels to fill than their sheet has. */
export const blurredIcons = (page) => page.js(`(()=>{
  const sides = { 1: 28, 2: 56, 3: 128 };
  const found = new Set();
  for (const icon of document.querySelectorAll('.icon')) {
    const files = [...getComputedStyle(icon).backgroundImage.matchAll(/icons-[a-z]+-([123])\\.[^)]*\\)(?: ([\\d.]+)dppx)?/g)];
    const { width } = icon.getBoundingClientRect();
    if (!files.length || !width) continue;
    const [, sheet] = files.find(([, , density]) => Number(density || 1) >= devicePixelRatio) || files.at(-1);
    const wanted = width * devicePixelRatio;
    if (wanted > sides[sheet] + 1) found.add([...icon.classList].join('.') + ' wants ' + Math.round(wanted) + ' of ' + sides[sheet]);
  }
  return [...found];
})()`);

/** Things that leave the window, and pictures without room of their own. */
function inLayout() {
  const found = [];
  const name = (n) => `${n.tagName.toLowerCase()}.${String(n.className?.baseVal ?? n.className).trim().split(/\s+/).join('.')} "${n.textContent.trim().slice(0, 40)}"`;
  // Not innerWidth: a phone zooms out until everything fits, and that grows with it.
  const { clientWidth, scrollWidth } = document.documentElement;
  const wide = scrollWidth - clientWidth;
  // Past the end of the line, which is on the left where text runs that way.
  const mirrored = document.documentElement.dir === 'rtl';
  const beyond = (n, left, right) => { const at = n.getBoundingClientRect(); return mirrored ? at.left < left - 1.5 : at.right > right + 1.5; };
  if (wide > 0) {
    found.push(`the page scrolls sideways by ${wide}`);
    found.push(...[...document.querySelectorAll('body *')].filter((n) => beyond(n, 0, clientWidth) && !n.closest('.table-scroll,.sr-only,.tabs') && getComputedStyle(n).position !== 'fixed').slice(0, 4).map(name));
  }
  // What a closed `details` holds has a place too, but is not seen.
  const shown = (n) => n.checkVisibility({ visibilityProperty: true }) && !n.closest('.sr-only, table.stack thead') && n.getClientRects().length > 0;
  for (const box of document.querySelectorAll('.panel, .order-card, .callout, dialog[open], .report-row, .toolbar')) {
    if (!shown(box) || box.closest('.table-scroll')) continue;
    const edge = box.getBoundingClientRect();
    const out = [...box.querySelectorAll('*')].find((n) => shown(n) && n.offsetWidth > 1 && !n.closest('.table-scroll,.tabs,svg') && getComputedStyle(n).position !== 'absolute' && beyond(n, edge.left, edge.right));
    if (out) found.push(`leaves its box: ${name(out)}`);
  }
  for (const n of document.querySelectorAll('button, .button, .tab, .status-chip, h1, h2, h3, .resource strong')) {
    if (!shown(n) || n.closest('.tabs, .table-scroll')) continue;
    if (n.scrollWidth > n.clientWidth + 2 && n.clientWidth > 2 && getComputedStyle(n).textOverflow !== 'ellipsis') found.push(`too wide for its place: ${name(n)}`);
  }
  // A number that a field cuts off reads as another number.
  for (const n of document.querySelectorAll('input[type=number], input[inputmode=numeric]')) {
    if (shown(n) && n.value && n.scrollWidth > n.clientWidth + 1) found.push(`number cut off: ${n.name || n.id} ${n.value}`);
  }
  for (const n of document.querySelectorAll('img')) {
    if (shown(n) && !n.closest('.map-frame') && !(n.getAttribute('width') && n.getAttribute('height'))) found.push(`picture without a size: ${n.src.slice(-50)}`);
  }
  return [...new Set(found)].slice(0, 8);
}
export const layout = (page) => page.js(`(${inLayout})()`);

/**
 * Words broken with fewer than three letters on one side. Names with digits or
 * signs in them, and addresses, may break anywhere.
 */
function inBadBreaks() {
  const found = new Set();
  const isSqueezed = (node) => node && node !== document.body && ((node.offsetWidth <= 1 && getComputedStyle(node).overflow === 'hidden') || isSqueezed(node.parentElement));
  const texts = document.createTreeWalker(document.body, NodeFilter.SHOW_TEXT);
  const range = document.createRange();
  while (texts.nextNode()) {
    const node = texts.currentNode;
    const holder = node.parentElement;
    if (holder.closest('script,style,template,noscript,.sr-only,svg') || !holder.checkVisibility({ visibilityProperty: true })) continue;
    // Squeezed to a point on small windows: only a screen reader has it.
    if (isSqueezed(holder)) continue;
    for (const { 0: word, index } of node.data.matchAll(/(?<![\p{L}\p{N}@_./\u00ad])\p{L}[\p{L}\u00ad]{3,}(?![\p{N}@_/])/gu)) {
      // The line each letter is on. A soft hyphen is no letter.
      const lines = [...word].flatMap((letter, at) => {
        if (letter === '\u00ad') return [];
        range.setStart(node, index + at);
        range.setEnd(node, index + at + 1);
        // The first letter after a hyphen has two boxes, and the last one is its own.
        const box = [...range.getClientRects()].at(-1);
        return box?.height ? [Math.round(box.top + box.height / 2)] : [];
      });
      const breaks = lines.flatMap((line, at) => (at && Math.abs(line - lines[at - 1]) > 4 ? [at] : []));
      const parts = [0, ...breaks, lines.length];
      if (breaks.length && parts.slice(1).some((end, at) => end - parts[at] < 3)) found.add(`${word} (${parts.slice(1).map((end, at) => end - parts[at]).join('+')} letters) in ${[holder.parentElement, holder].map((n) => [n.tagName.toLowerCase(), ...n.classList].join('.')).join(' > ')}`);
    }
  }
  return [...found].slice(0, 12);
}
export const badBreaks = (page) => page.js(`(${inBadBreaks})()`);

/** Text of the game that stands on space without a dark ground of its own (UIX-028). A title has one that fades out. */
function onSpace() {
  // The admin site has no space, only a faint light from one corner. `walk.mjs`
  // has axe judge the contrast of every admin page with that light where it is
  // brightest (ADMIN_LIGHT), and on the plain ground of "more contrast".
  if (!document.body.classList.contains('app') || document.body.classList.contains('admin')) return [];
  const alpha = (colour) => { const share = colour.match(/\/\s*([\d.]+)\)$|^rgba\(.*,\s*([\d.]+)\)$/); return share ? Number(share[1] ?? share[2]) : 1; };
  const found = new Set();
  const texts = document.createTreeWalker(document.body, NodeFilter.SHOW_TEXT);
  while (texts.nextNode()) {
    const holder = texts.currentNode.parentElement;
    if (!texts.currentNode.data.trim() || holder.closest('script,style,template,noscript,.sr-only,h1') || !holder.checkVisibility({ visibilityProperty: true }) || !holder.getClientRects().length) continue;
    let at = holder;
    while (at !== document.body && alpha(getComputedStyle(at).backgroundColor) < 0.7) at = at.parentElement;
    if (at === document.body) found.add(`${[holder.parentElement, holder].map((n) => [n.tagName.toLowerCase(), ...n.classList].join('.')).join(' > ')} "${texts.currentNode.data.trim().slice(0, 30)}"`);
  }
  // The other way round: on something solid the ground would be a dark patch.
  for (const node of document.querySelectorAll('main *')) {
    const { backgroundColor, boxShadow } = getComputedStyle(node);
    if (boxShadow === 'none' || Math.abs(alpha(backgroundColor) - 0.75) > 0.01 || !node.checkVisibility({ visibilityProperty: true })) continue;
    let under = node.parentElement;
    while (under !== document.body && alpha(getComputedStyle(under).backgroundColor) < 0.9) under = under.parentElement;
    if (under !== document.body) found.add(`a dark patch in ${[under, node].map((n) => [n.tagName.toLowerCase(), ...n.classList].join('.')).join(' > ')}`);
  }
  return [...found].slice(0, 12);
}
export const bare = (page) => page.js(`(${onSpace})()`);
/** Turns the page for languages that run from right to left, or back. */
export const mirror = (page, on) => page.js(`(document.documentElement.toggleAttribute('dir',false),${on}&&(document.documentElement.dir='rtl'),1)`);

/** How far things jumped while the page loaded, what jumped most, and what was fetched. */
export const loading = (page) => page.js(`new Promise((done) => {
  new PerformanceObserver((list) => {
    const shifts = list.getEntries().filter((e) => !e.hadRecentInput);
    const most = shifts.toSorted((a, b) => b.value - a.value)[0];
    done({ jump: shifts.reduce((sum, e) => sum + e.value, 0), most: (most?.sources || []).map((s) => (s.node?.outerHTML || '').slice(0, 90)) });
  }).observe({ type: 'layout-shift', buffered: true });
  setTimeout(() => done({ jump: 0, most: [] }), 300);
}).then((found) => ({ ...found, bytes: performance.getEntriesByType('resource').concat(performance.getEntriesByType('navigation')).reduce((sum, e) => sum + e.encodedBodySize, 0) }))`);

/** The focused control: whether it is in sight, uncovered, and looks different from before. */
function inFocus() {
  const node = document.activeElement;
  if (!node || node === document.body) return null;
  const style = (n) => { const s = getComputedStyle(n); return s.outlineStyle !== 'none' && parseFloat(s.outlineWidth) >= 1; };
  const box = node.getBoundingClientRect();
  const about = `${node.tagName.toLowerCase()}${node.id ? `#${node.id}` : ''}.${String(node.className?.baseVal ?? node.className).trim().split(/\s+/).join('.')} "${(node.innerText || node.getAttribute('aria-label') || node.name || '').trim().slice(0, 30)}"`;
  const wrap = node.closest('label, .mission-choice, .theme-card') || node;
  const marked = style(node) || (matches(node) && style(wrap)) || (node.nextElementSibling && matches(node) && style(node.nextElementSibling));
  function matches(n) { return getComputedStyle(n).opacity === '0'; }
  const inside = box.bottom > 0 && box.top < innerHeight && box.right > 0 && box.left < innerWidth;
  // In the part that is within the window: something high goes on under the bars.
  const [left, right] = [Math.max(0, box.left), Math.min(innerWidth - 1, box.right)];
  const [top, bottom] = [Math.max(0, box.top), Math.min(innerHeight - 1, box.bottom)];
  const points = [.5, .15, .85].flatMap((x) => (box.height > 60 ? [.5, .3, .7] : [.5]).map((y) => [left + (right - left) * x, top + (bottom - top) * y]));
  const seen = points.some(([x, y]) => { const top = document.elementFromPoint(x, y); return top && (node.contains(top) || top.contains(node) || wrap.contains(top)); });
  const again = globalThis.__reached.has(node);
  globalThis.__reached.add(node);
  return { about, marked, inside, seen, again, frame: node.tagName === 'IFRAME' };
}
export const startTour = (page) => page.js('(globalThis.__reached=new WeakSet(),1)');
export const atFocus = (page) => page.js(`(globalThis.__reached||=new WeakSet(),(${inFocus})())`);
/** Goes through the page with Tab. Returns what is wrong on the way. */
export async function tabThrough(page, limit = 260) {
  const found = [];
  await page.js("(globalThis.__reached=new WeakSet(),document.activeElement?.blur(),scrollTo(0,0),1)");
  let stops = 0;
  for (; stops < limit; stops += 1) {
    await page.key('Tab');
    let at = await page.js(`(${inFocus})()`);
    // Tab goes on from the last focus. Behind the only stop of a window it
    // first leaves the page, and comes back with the next one.
    if (!at && !stops) { await page.key('Tab'); at = await page.js(`(${inFocus})()`); }
    if (!at || at.again) break;
    // Scrolling to it may still be going on.
    if (!at.seen || !at.inside) { await sleep(120); at = { ...await page.js(`(${inFocus})()`), again: false }; }
    if (!at.marked && !at.frame) found.push(`no visible focus: ${at.about}`);
    if (!at.inside) found.push(`focus out of sight: ${at.about}`);
    else if (!at.seen) found.push(`focus is covered: ${at.about}`);
  }
  if (!stops) found.push('Tab reaches nothing');
  return { stops, found: [...new Set(found)].slice(0, 8) };
}

export async function shot(page, name, { whole = true, size } = {}) {
  if (!SHOTS) return;
  const [width, height, mobile] = size;
  const tall = whole ? await page.js('document.querySelector("dialog[open]")?0:Math.min(5200,document.documentElement.scrollHeight)') : 0;
  if (tall > height) await page.size(width, tall, mobile);
  await sleep(180);
  const { data } = await page.cdp('Page.captureScreenshot', { format: 'png' });
  await page.size(width, height, mobile);
  fs.writeFileSync(path.join(SHOTS, `${name}.png`), Buffer.from(data, 'base64'));
}

/** A page without anything found is one check, so that a full run stays readable. */
export const none = (name, found) => check(name, found.length === 0, found);
export const gameUrl = (address) => `${GAME}${address}`;
