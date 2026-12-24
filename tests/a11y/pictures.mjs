// Compares pictures of pages in English, German and Portuguese (A11-018) with
// those in `pictures/`, so that a text that no longer fits, or a style that
// went missing, is noticed. They are kept small and compared small: the font
// comes with the site, and what a system draws differently at its edges is gone
// at a third of the size. A picture that is missing fails.
//
// After a change that is meant: UPDATE=1 PART=pictures, then look at the new
// pictures before they are committed.
import fs from 'node:fs';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import { RUN, browser, check, register, sleep, GAME } from '../admin-configuration/driver.mjs';
import { SIZES } from './checks.mjs';
import { comeIn } from './world.mjs';

const PLACE = path.join(path.dirname(fileURLToPath(import.meta.url)), 'pictures');
const { UPDATE, SHOTS } = process.env;
const LANGUAGES = ['en-US', 'de-DE', 'pt-PT'];
const OUTSIDE = ['/', '/login', '/register', '/forgot-password'];
// Pages that show nothing of other players: their offers would come and go.
const INSIDE = ['/buildings', '/research', '/shipyard', '/fleet', '/simulator', '/missiles', '/marketplace?tab=sell','/shop', '/account/appearance', '/account/notifications'];
/** What differs from run to run: stocks, places, times and drawn planets. A
 *  waiting time ends at a time of the day, which may need a line more or less. */
const STILL = `.deck,.site-footer,.notices,canvas,img,time{visibility:hidden!important}
  .order-wait [data-text]{font-size:0!important}
  /* Shown when the browser offers to install the site, which it does when it likes. */
  .site-footer .install{display:none!important}
  input:not([type=radio],[type=checkbox]),select{color:transparent!important}
  *,*::before,*::after{animation:none!important;transition:none!important;caret-color:transparent!important}`;
/** Of the points of a small picture, so many may differ by so much of 255. */
const DIFFERENT = 40;
const SHARE = 0.004;

/** Runs in an empty page: makes a picture small, and compares it with the kept one. */
const small = async (data, kept, different) => {
  const load = (text, type) => createImageBitmap(new Blob([Uint8Array.from(atob(text), (letter) => letter.charCodeAt(0))], { type }));
  const pixels = (bitmap, width, height) => {
    const canvas = new OffscreenCanvas(width, height);
    const context = canvas.getContext('2d', { willReadFrequently: true });
    context.imageSmoothingQuality = 'high';
    context.drawImage(bitmap, 0, 0, width, height);
    return [canvas, context.getImageData(0, 0, width, height).data];
  };
  const whole = await load(data, 'image/png');
  const [width, height] = [whole.width, whole.height].map((length) => Math.round(length / 3));
  const [canvas, now] = pixels(whole, width, height);
  const bytes = new Uint8Array(await (await canvas.convertToBlob({ type: 'image/webp', quality: 0.9 })).arrayBuffer());
  const answer = { webp: btoa(Array.from(bytes, (byte) => String.fromCharCode(byte)).join('')), size: [width, height] };
  if (!kept) return answer;
  const old = await load(kept, 'image/webp');
  answer.kept = [old.width, old.height];
  if (Math.abs(old.width - width) + Math.abs(old.height - height) > 3) return { ...answer, share: 1 };
  const [, before] = pixels(old, width, height);
  let count = 0;
  for (let at = 0; at < now.length; at += 4) {
    if (Math.max(...[0, 1, 2].map((part) => Math.abs(now[at + part] - before[at + part]))) > different) count += 1;
  }
  return { ...answer, share: count / (width * height) };
};

export async function pictures() {
  const chrome = await browser();
  const page = await chrome.tab();
  const desk = await chrome.tab();
  const name = `Pictures${RUN}`;
  await register(name);
  // The one of a phone fades away while the picture is taken.
  await page.cdp('Emulation.setScrollbarsHidden', { hidden: true });
  if (UPDATE) fs.mkdirSync(PLACE, { recursive: true });

  const take = async (address, language, size) => {
    const [width, height, mobile] = SIZES[size];
    await page.size(width, height, mobile);
    await page.cdp('Network.setCookie', { name: 'universus_lang', value: language, url: GAME });
    // Signed in, the site would go back to the language of the account.
    await page.js(`(()=>{try{sessionStorage.setItem('universus.language-synced',${JSON.stringify(language)})}catch{}return 1})()`);
    await page.go(GAME + address);
    // The gateway limits requests, and this walk is faster than any player.
    for (let turn = 0; await page.js("!!document.querySelector('.error-page,.error-state')"); turn += 1) {
      if (turn === 5) throw Error(`the page does not open: ${await page.text()}`);
      await sleep(15000);
      await page.go(GAME + address);
    }
    if (await page.js('document.documentElement.lang') !== language) throw Error(`the page is not in ${language}`);
    await page.js(`(()=>{const s=new CSSStyleSheet();s.replaceSync(${JSON.stringify(STILL)});document.adoptedStyleSheets=[s];document.activeElement?.blur();return 1})()`);
    await page.js('document.fonts.ready.then(()=>1)');
    await page.size(width, Math.max(height, await page.js('Math.min(2400,document.documentElement.scrollHeight)')), mobile);
    await sleep(200);
    return (await page.cdp('Page.captureScreenshot', { format: 'png' })).data;
  };

  const compare = async (address) => {
    for (const language of LANGUAGES) {
      for (const size of ['desktop', 'narrow']) {
        const label = `${language}-${address === '/' ? 'home' : address.slice(1).replace(/\W+/g, '-')}-${size}`;
        const file = path.join(PLACE, `${label}.webp`);
        try {
          const kept = !UPDATE && fs.existsSync(file) ? fs.readFileSync(file).toString('base64') : null;
          const { webp, share, size: is, kept: was } = await desk.js(`(${small})(${JSON.stringify(await take(address, language, size))},${JSON.stringify(kept)},${DIFFERENT})`);
          if (UPDATE) { fs.writeFileSync(file, Buffer.from(webp, 'base64')); continue; }
          const same = kept !== null && share <= SHARE;
          check(`picture ${label} is as before`, same, kept === null ? 'there is no kept picture' : { share, is, was });
          if (!same && SHOTS) fs.writeFileSync(path.join(SHOTS, `${label}.webp`), Buffer.from(webp, 'base64'));
        } catch (error) { check(`picture ${label} can be taken`, false, error.stack); }
      }
    }
  };
  for (const address of OUTSIDE) await compare(address);
  await comeIn(page, name);
  for (const address of INSIDE) await compare(address);
  await chrome.close();
}
