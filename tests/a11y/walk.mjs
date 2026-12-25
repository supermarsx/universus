// Every page of both sites and every tab in them, for somebody with everything
// and for somebody new, in every theme and size: axe, contrast, layout, and Tab
// from end to end. `run.mjs` tells how to start it. Settings, besides those of
// driver.mjs:
//   PAGES   only pages whose name starts with one of these, by commas
//   WHO     public, rich, empty, admin, view (staff in a game), by commas; all without it
//   SHOTS   a directory for pictures; none are made without it
//   QUICK   leaves out themes and Tab, to look at pictures
//   DENSITY pixels of the screen for one of the page: 1, or 2 for a sharp screen
// MOTION and TRANSPARENCY, as in `support/device.mjs`: run it both ways.
import { browser, check, sql, totp, GAME, PASSWORD, sleep } from '../admin-configuration/driver.mjs';
import { ADMIN_LIGHT, SIZES, axe, bare, blurredIcons, contrast, layout, loading, mirror, none, sameIcons, shot, tabThrough, themesOf } from './checks.mjs';
import { EMPTY, RICH, STAFF, comeIn, makeStaff } from './world.mjs';

const { PAGES, WHO, QUICK } = process.env;
const who = (name) => !WHO || WHO.split(',').includes(name);

const PUBLIC = ['/', '/login', '/register', '/forgot-password', '/reset-password?token=x', '/verify-email?token=x', '/confirm-email?token=x', '/terms', '/privacy-policy', '/status', '/appeal','/nothing-here'];
/** Pages that the navigation does not name. */
const MORE = ['/messages?to=OdoKray'];
/** What the gateway keeps from staff: texts of others, purchases, and what has no route for them. */
const HIDDEN = ['/reports', '/messages', '/notifications', '/chat', '/shop', '/matrix-shop', '/achievements', '/alliance/', '/alliance-', '/leaderboard', '/players'];
/** Buttons that show something else or fill in a form nobody can send, by their data and id. */
const HARMLESS = /^(details|pick|node|load|moon|page|filter|open|channel|fill|add|play|step|show|more|section|mine|own|dismiss|thing) |^#(fleet-(all|none)|galaxy-(prev|next)) |^ $/;
const nameOf =(address) => address === '/' ? 'home' : address.slice(1).replace(/[/?=]+/g, '-');

export async function walk(world) {
  let themes;

  async function inspect(page, person, name) {
    const label = `${person} ${name}`;
    for (const [size, format] of Object.entries(SIZES)) {
      await page.size(...format);
      await sleep(120);
      none(`${label} ${size}: layout`, await layout(page));
      if (['desktop', 'phone'].includes(size)) none(`${label} ${size}: text on space has a ground`, await bare(page));
      none(`${label} ${size}: every icon has its own picture`, await sameIcons(page));
      none(`${label} ${size}: no icon is stretched`, await blurredIcons(page));
      none(`${label} ${size}: axe`, await axe(page, format));
      await shot(page, `${person}-${name}-${size}`, { size: format });
      if (QUICK || !['desktop', 'narrow', 'zoom-200'].includes(size)) continue;
      const { found } = await tabThrough(page);
      none(`${label} ${size}: Tab`, found);
      if (size === 'zoom-200') continue;
      await mirror(page, true);
      none(`${label} ${size}: layout from right to left`, await layout(page));
      await shot(page, `${person}-${name}-${size}-rtl`, { size: format });
      await mirror(page, false);
      // The admin site has the colours of one theme, on a plain ground and with a faint light.
      const chosen = person === 'admin' ? [themes[0], [`${themes[0][0]} with its light`, themes[0][1], ADMIN_LIGHT]] : size === 'narrow' ? themes.filter(([theme]) => theme.startsWith('command')) : themes;
      for (const [theme, tokens, more] of chosen) {
        const { bad, unsure, judged } = await contrast(page, tokens, more);
        none(`${label} ${size}: contrast in ${theme}`, bad);
        if (!judged && !bad.length) check(`${label} ${size}: contrast in ${theme} was judged`, false, unsure.slice(0, 5));
      }
    }
    await page.size(...SIZES.desktop);
  }

  async function look(page, person, name, url, more = null) {
    if (PAGES && !PAGES.split(',').some((part) => name.startsWith(part))) return;
    const label = `${person} ${name}`;
    try {
      page.errors.length = 0;
      await page.size(...SIZES.desktop);
      await page.go(url);
      // The gateway limits requests, and this walk is faster than any player.
      for (let turn = 0; turn < 4 && await page.js("!!document.querySelector('.error-state')"); turn += 1) {
        await sleep(15000);
        await page.go(url);
      }
      none(`${label}: loads`, await page.js("[...document.querySelectorAll('.error-state')].map(n=>n.innerText)"));
      for (const size of ['narrow', 'desktop']) {
        await page.size(...SIZES[size]);
        await page.go(url);
        const { jump, most, bytes } = await loading(page);
        if (check(`${label} ${size}: nothing jumps while it loads`, jump <= 0.1, { jump, most })) console.log(`     ${label} ${size}: moved ${jump.toFixed(3)}, ${Math.round(bytes / 1024)} KiB`);
      }
      const tabs = await page.js("[...(document.querySelector('main [role=tablist]')?.querySelectorAll('[role=tab]')||[])].map(n=>n.id)");
      if (!tabs.length) await inspect(page, person, name);
      for (const tab of tabs) {
        await page.js(`(document.getElementById(${JSON.stringify(tab)}).click(),1)`);
        await sleep(250);
        await page.ready();
        await inspect(page, person, `${name}-${tab.replace(/^(tab|channel)-/, '')}`);
        await more?.(`${label} ${tab}`);
      }
      if (!tabs.length) await more?.(label);
      none(`${label}: no script errors`, page.errors);
    } catch (error) { check(`${label}: can be looked at`, false, error.stack); }
  }

  /** The pages in the navigation, so that a new one is never forgotten. */
  const named = (page) => page.js("[...document.querySelectorAll('.rail .nav-link, .settings-tabs a')].map(a=>a.getAttribute('href'))");

  const first = await browser();
  const start = await first.tab();
  await comeIn(start, RICH);
  themes = await themesOf(start, world.ids[RICH]);
  await start.go(GAME + '/account/settings');
  const player = [...new Set([...await named(start), ...MORE])];
  check('the game has its pages', player.length > 35, player);
  // A transition, however short, would leave every size as it was until the next frame.
  await start.device({ 'prefers-reduced-motion': 'reduce' });
  for (const address of ['/overview', '/fleet']) {
    await start.size(...SIZES.desktop);
    await start.go(GAME + address);
    if (address === '/overview') {
      if (check('overview stays in orbit with a local phase badge', await start.until(
        "document.querySelector('.homeworld')?.dataset.view==='orbit' && !document.querySelector('[name=scene-view]') && document.querySelector('button[data-sun-times][data-phase]')?.checkVisibility()"
      ))) {
        await start.click('button[data-sun-times]');
        check('the clock tooltip gives both twilight windows', await start.until(
          "document.querySelector('button[data-sun-times]')?.getAttribute('aria-describedby')==='tip' && document.querySelectorAll('#tip[role=tooltip] dd').length===4"
        ));
        await start.key('Escape');
        check('Escape closes the clock tooltip', await start.until("!document.querySelector('#tip')"));
      }
    }
    const wide = await start.js("getComputedStyle(document.querySelector('.resource strong')).fontSize");
    await start.size(...SIZES.tablet);
    const [small, running] = await start.js("[getComputedStyle(document.querySelector('.resource strong')).fontSize,document.getAnimations().filter(a=>a instanceof CSSTransition).length]");
    check(`${address} with less motion takes a new size at once`, small !== wide && running === 0, { wide, small, running });
  }
  await first.close();

  const people = { rich, empty, public: visitor, admin, view };
  // Side by side, each in a browser of their own.
  await Promise.all(Object.entries(people).filter(([name]) => who(name)).map(async ([, run]) => {
    const chrome = await browser();
    const page = await chrome.tab();
    try { await run(page); } finally { await chrome.close(); }
  }));

  async function rich(page) {
    await comeIn(page, RICH);
    /** The window about the first thing on the page. */
    const thing = (name) => async (label) => {
      await page.js("(document.querySelector('main button[data-thing]').click(),1)");
      if (!check(`${label}: the name opens its window`, await page.until("!!document.querySelector('dialog.thing-window[open]')"))) return;
      await inspect(page, 'rich', `${name}-thing`);
      await page.js("(document.querySelector('dialog[open]').close(),1)");
      if (name === 'overview') await facts(page, label);
    };
    for (const address of player) await look(page, 'rich', nameOf(address), GAME + address, ['/buildings', '/overview'].includes(address) ? thing(nameOf(address)) : null);
    const own = world.ids[RICH];
    for (const [name, table, address] of [['battle', `combat_reports WHERE ${own} IN (attacker_id, defender_id)`, '/reports?battle='], ['message', `messages WHERE ${own} IN (from_user_id, to_user_id)`, '/messages?id=']]) {
      const [[newest]] = await sql(`SELECT MAX(id) FROM ${table}`);
      if (check(`there is a ${name} to look at`, newest !== null)) await look(page, 'rich', name, `${GAME}${address}${newest}`);
    }
    await look(page, 'rich', 'player', `${GAME}/players?id=${world.ids[EMPTY]}`);
  }
  /** The four facts of the planet, its type first (IMG-037), each whole and on one line. */
  async function facts(page, label) {
    for (const size of ['desktop', 'narrow']) {
      await page.size(...SIZES[size]);
      await sleep(120);
      const said =await page.js("[...document.querySelectorAll('.hero-facts > div')].map(n=>{const w=n.querySelector('dd'),r=document.createRange();r.selectNodeContents(w.querySelector('.tip-word')||w);const b=n.getBoundingClientRect();return{text:n.innerText.replace(/\\s+/g,' '),fits:b.left>=0&&b.right<=document.documentElement.clientWidth&&w.scrollWidth<=w.clientWidth+1,lines:new Set([...r.getClientRects()].map(x=>Math.round(x.top/6))).size}})");
      check(`${label} ${size}: the facts of the planet fit`, said.length === 4 && /^Type /.test(said[0].text) && said.every(({ fits, lines }) => fits && lines === 1), said);
    }
    await page.size(...SIZES.desktop);
  }
  async function empty(page) {
    await comeIn(page, EMPTY);
    for (const address of player) await look(page, 'empty', nameOf(address), GAME + address);
  }
  async function visitor(page) {
    for (const address of PUBLIC) await look(page, 'public', nameOf(address), GAME + address);
  }
  /** Staff look at the game of a player: nothing that changes it is offered. */
  async function view(page) {
    const { base, secret } = await makeStaff(page, `${STAFF}v`);
    let opened = 0;
    const open = async () => {
      await page.go(`${base}/players?id=${world.ids[RICH]}`);
      if (opened) {
        await page.until("!!document.querySelector('[data-act=end-view]')");
        await page.js("(document.querySelector('[data-act=end-view]')?.click(),1)");
        if (!check('the view before is over', await page.until("!document.querySelector('[data-act=end-view]')"), await page.text())) return false;
      }
      await page.js("(document.querySelector('[data-act=view]').click(),1)");
      await page.until("!!document.querySelector('dialog[open] [name=reason]')");
      await page.js("(()=>{const f=document.querySelector('dialog[open] [name=reason]');f.value='Test';f.dispatchEvent(new Event('input',{bubbles:true}));f.form.requestSubmit();return 1})()");
      // Some minutes after the sign-in, staff prove once more who they are.
      if (await page.until("!!document.querySelector('[data-open],#step-up-title')") && await page.js("!!document.querySelector('#step-up-title')")) {
        await page.set('#step-up-password', PASSWORD);
        await page.set('#step-up-code', await totp(secret));
        await page.click('dialog:has(#step-up-title) button[type=submit]');
      }
      if (!check('a view is ready', await page.until("!!document.querySelector('[data-open]')"), await page.text())) return false;
      await page.go(await page.js("document.querySelector('[data-open]').href"));
      opened = Date.now();
      return check('the game opens with a banner', await page.until("location.pathname==='/overview'&&!!document.querySelector('.staff-view-banner')"), await page.text());
    };
    if (!await open()) return;
    for (const address of player) {
      if (address.startsWith('/account')) continue;
      // A view ends after 15 minutes, whatever staff are doing.
      if (Date.now() - opened > 9 * 60_000 && !await open()) return;
      const hidden = HIDDEN.some((start) => address.startsWith(start));
      await look(page, 'view', nameOf(address), GAME + address, async (label) => {
        const offered = await page.js("[...document.querySelectorAll('main button')].filter(n=>n.checkVisibility()&&!n.closest('#galaxy-controls,#alliance-search,#market-filter')&&!n.disabled&&!n.matches('[role=tab], [data-all], .link-button, .tip-word, .tip-sign, [aria-disabled=true], .homeworld .scene-controls > [data-pause]')).map(n=>(n.id?'#'+n.id+' ':'')+Object.keys(n.dataset).filter(k=>!k.startsWith('tip')).join(',')+' '+n.innerText.trim())");
        if (!hidden) none(`${label}: staff see it`, await page.js("[...document.querySelectorAll('main .empty-state')].map(n=>n.innerText).filter(t=>t.startsWith('Staff cannot see'))"));
        none(`${label}: offers no change`, offered.filter((button) => !HARMLESS.test(button)));
        if (/^\/(overview|moons)/.test(address)) await pause(page, label);
      });
    }
  }
  /**
   * What moves needs a pause for staff too (WCAG 2.2.2). The one of the planet
   * picture is allowed above, so it has to prove that it only stops the picture.
   */
  async function pause(page, label) {
    const button = "document.querySelector('.homeworld .scene-controls > [data-pause]')";
    if (await page.js("document.documentElement.dataset.motion!=='full'")) {
      check(`${label}: no pause where nothing moves`, await page.js(`!${button}?.checkVisibility()`));
      return;
    }
    if (!check(`${label}: the picture can be paused`, await page.until(`!!${button}?.checkVisibility()`))) return;
    // Everything else that can be used, with its state, and where the page is.
    const rest = `JSON.stringify([location.href,...[...document.querySelectorAll('main :is(a,button,input,select,textarea)')].filter(n=>n!==${button}&&!n.closest('.scene-things')).map(n=>[n.tagName,n.getAttribute('href'),n.name,n.value,n.checked,n.disabled])])`;
    const moving = "document.querySelector('.homeworld').classList.contains('is-moving')";
    await page.js(`(${button}.scrollIntoView({block:'end'}),1)`);
    check(`${label}: the picture moves`, await page.until(moving));
    // The page renews itself now and then. A request of the button would come
    // with every press, one of the page does not.
    const sent = [];
    const orders = [];
    let same = true;
    for (let press = 0; press < 4; press += 1) {
      const before = await page.js(rest);
      const asked = page.requests.length;
      await page.js(`(${button}.click(),1)`);
      await sleep(1500);
      const now = page.requests.slice(asked);
      sent.push(now.map(({ method, url }) => `${method} ${new URL(url).pathname}`));
      orders.push(...now.filter(({ method }) => method !== 'GET').map(({ method, url }) => `${method} ${new URL(url).pathname}`));
      same &&= before === await page.js(rest);
      check(`${label}: press ${press + 1} ${press % 2 ? 'starts' : 'stops'} the picture`, await page.js(moving) === (press % 2 === 1));
    }
    none(`${label}: the pause sends no order`, orders);
    check(`${label}: the pause asks nothing of the server`, sent.some((requests) => !requests.length), sent);
    check(`${label}: the pause changes nothing else`, same);
  }
  async function admin(page) {
    const { base } = await makeStaff(page);
    const { origin, pathname } = new URL(base);
    const paths = await named(page);
    check('the admin site has its pages', paths.length > 15, paths);
    for (const path of new Set([...paths, `${pathname}/security`])) {
      await look(page, 'admin', path.split('/').slice(2).join('-') || 'overview', origin + path);
    }
    await look(page, 'admin', 'player', `${base}/players?id=${world.ids[RICH]}`);
  }
}
