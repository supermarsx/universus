// The header of the pages, space behind them, the choices for both, and what a
// page says about missing energy (UIX-024 to UIX-028, ECO-013 to ECO-017),
// against the real server. `run.mjs` tells how to start it. SHOTS names a
// directory for pictures of every theme.
import fs from 'node:fs';
import path from 'node:path';
import { browser, check, one, register, sleep, sql, GAME } from '../admin-configuration/driver.mjs';
import { SIZES, axe, badBreaks, bare, layout, loading, none } from './checks.mjs';
import { RUN, comeIn } from './world.mjs';

const { SHOTS } = process.env;
const PICTURED = ['/buildings', '/research', '/shipyard', '/defences', '/missiles', '/fleet', '/galaxy', '/moons', '/reports', '/simulator', '/vacation', '/alliance', '/marketplace', '/achievements', '/notifications', '/leaderboard', '/shop', '/matrix-shop', '/account/settings'];
const QUIET = ['/overview', '/messages', '/players'];
const THEMES = ['command', 'polar', 'ember', 'verdant', 'matrix-complete', 'architect-theme'];
const LAPTOP = [1366, 768, false];

export async function looks() {
  const name = `Look${RUN}`;
  const player = await register(name);
  const planet = Number(await one(`SELECT MIN(id) FROM planets WHERE user_id = ${player}`));
  const LEVELS = 'metal_mine = 12, crystal_mine = 10, deuterium_synthesizer = 6, robotics_factory = 2, shipyard = 2, research_lab = 1, metal_storage = 4, crystal_storage = 4, metal = 9000, crystal = 6000, deuterium = 900';
  const set = (what) => sql(`UPDATE planets SET ${what}, last_resource_update = now() WHERE id = ${planet}`);
  await set(`${LEVELS}, solar_plant = 18`);
  const look = (change) => sql(`INSERT INTO theme_preferences (user_id) VALUES (${player}) ON CONFLICT DO NOTHING; UPDATE theme_preferences SET ${change} WHERE user_id = ${player}`);

  const chrome = await browser();
  const page = await chrome.tab();
  // The six-language sweep opens hundreds of pages as one player. Isolate
  // this disposable layout fixture from the gateway's per-player quota.
  const quota = "WHERE parameter_key = 'limits.requests_per_minute'";
  const original = await one(`SELECT current_value::integer FROM config_parameters ${quota}`);
  const scene = async (what, run) => {
    let problem = '';
    // A scene that has failed leaves nothing behind for the next one.
    await usual();
    page.errors.length = 0;
    try { await run(); } catch (error) { problem = error.stack; }
    check(`looks: ${what}`, !problem && !page.errors.length, problem || page.errors);
  };
  const must = (what, holds, detail = '') => { if (!holds) throw Error(`${what} ${JSON.stringify(detail)}`); };
  const shot = async (title) => {
    if (!SHOTS) return;
    const { data } = await page.cdp('Page.captureScreenshot', { format: 'png' });
    fs.writeFileSync(path.join(SHOTS, `${title}.png`), Buffer.from(data, 'base64'));
  };
  const open = async (address) => { await page.go(GAME + address); await page.until("!document.querySelector('[data-view]')||document.querySelector('[data-view]').getAttribute('aria-busy')==='false'"); await sleep(400); };
  const sectionLinks = async () => {
    await open('/alliance');
    return page.js("[...new Set([...document.querySelectorAll('.rail a[href^=\"/\"],.alliance-tabs a,#menu-dialog a[href^=\"/\"]')].map(a=>a.getAttribute('href')))]");
  };
  const box = (selector) => page.js(`(()=>{const n=document.querySelector(${JSON.stringify(selector)});if(!n)return null;const r=n.getBoundingClientRect();return r.toJSON()})()`);
  // These scenes go through both answers of a device by themselves, whatever
  // MOTION and TRANSPARENCY say.
  const device = (wishes = {}, media = '') => page.device({ 'prefers-reduced-motion': 'no-preference', 'prefers-reduced-transparency': 'no-preference', ...wishes }, media);
  const usual = async () => {
    await device();
    await page.cdp('Network.setExtraHTTPHeaders', { headers: {} });
    await page.size(...LAPTOP);
    await look("page_header = 'large', backdrop = 'auto', motion = 'auto', motion_asked = TRUE, reduce_motion = FALSE, high_contrast = FALSE");
  };
  const CLEAR = { 'prefers-reduced-transparency': 'reduce' };
  const STILL = { 'prefers-reduced-motion': 'reduce' };
  /** All of its three layers, or none of them. */
  const hasSpace = async () => {
    const there = await page.js("[[document.documentElement,'::before'],[document.body,'::before'],[document.body,'::after']].filter(([n,side])=>getComputedStyle(n,side).content==='\"\"').length");
    must('the space is whole or not there', [0, 3].includes(there), there);
    return there === 3;
  };
  const hasPicture = () => page.js("getComputedStyle(document.querySelector('.page-picture')).display!=='none'");
  const layer = (side) => page.js(`(()=>{const s=getComputedStyle(${side === 'veil' ? 'document.documentElement' : 'document.body'},'::${side === 'veil' ? 'before' : side}');return{content:s.content,opacity:Number(s.opacity),position:s.position,animation:s.animationName,transform:s.transform,pointer:s.pointerEvents,image:s.maskImage,mode:s.maskMode}})()`);
  const sky = { veil: 'space-veil', before: 'space-clouds', after: 'space-drift, space-glow' };
  const checkSky = async (moving) => {
    for (const [side, name] of Object.entries(sky)) {
      const now = await layer(side);
      must(`${side} motion`, now.animation === (moving ? name : 'none') && (now.transform !== 'none') === moving, now);
    }
  };

  try {
    await sql(`UPDATE config_parameters SET current_value = '100000' ${quota}`);
    await device();
    await comeIn(page, name);

    for (const [size, format, height] of [['laptop', LAPTOP, [200, 240]], ['phone', SIZES.phone, [120, 145]], ['narrow', SIZES.narrow, [120, 145]]]) {
      await scene(`every main page has its header, ${size}`, async () => {
        await page.size(...format);
        const views = new Map();
        for (const address of PICTURED) {
          await open(address);
          if (address === '/buildings') {
            const amount = await box('.resource-darkMatter strong');
            const icon = await box('.resource-darkMatter .icon');
            must('dark matter balance clears the image', amount.width > 0 && (amount.top >= icon.bottom || amount.left >= icon.right), { amount, icon });
          }
          const head = await box('.page-head');
          must(`${address}: height`, head.height >= height[0] && head.height <= height[1], head);
          const said = await page.js("(()=>{const n=document.querySelector('.page-head');return{h1:document.querySelectorAll('h1').length,title:n.querySelector('h1').innerText,place:n.querySelector('.page-place').innerText,facts:n.querySelectorAll('.page-facts>div').length,picture:!!n.querySelector('img')||getComputedStyle(n.querySelector('.page-picture'),'::before').backgroundImage!=='none'}})()");
          must(`${address}: contents`, said.h1 === 1 && said.title && (['/leaderboard', '/notifications', '/vacation', '/marketplace', '/alliance', '/shop', '/matrix-shop', '/account/settings'].includes(address) ? !said.place : /\[\d+:\d+:\d+\]/.test(said.place) && said.facts >= 2) && said.facts <= 4 && said.picture, said);
          const view = await page.js("(()=>{const i=document.querySelector('.page-picture img')||document.querySelector('.page-picture'),a=i.getBoundingClientRect(),h=document.querySelector('.page-head').getBoundingClientRect(),s=getComputedStyle(i);return{at:i.tagName==='IMG'?s.transform+s.transformOrigin:getComputedStyle(i,'::before').backgroundImage,right:a.right-h.right,left:(a.left-h.left)/h.width,top:a.top-h.top,bottom:a.bottom-h.bottom}})()");
          if (['/research', '/shipyard', '/defences', '/fleet', '/galaxy', '/missiles', '/moons', '/reports', '/achievements', '/simulator', '/notifications', '/leaderboard', '/vacation', '/marketplace', '/alliance', '/shop', '/matrix-shop', '/account/settings'].includes(address)) {
            must(`${address}: its own scene`, view.at.includes(address.split('/').pop() + '-'), view.at);
            await page.js("(()=>{const img=new Image();img.src=JSON.parse(getComputedStyle(document.querySelector('.page-picture'),'::before').backgroundImage.slice(4,-1));return img.decode()})()");
          }
          must(`${address}: no edge of the picture shows`, view.right >= -1.5 && view.left < .3 && view.top <= 1.5 && view.bottom >= -1.5, view);
          views.set(address, view.at);
          const cut = await page.js("[...document.querySelectorAll('.page-facts dt,.page-facts dd')].filter(n=>n.getClientRects().length&&n.scrollWidth>n.clientWidth+1).map(n=>n.innerText)");
          must(`${address}: no words are cut`, !cut.length, cut);
          const covered = await page.js(`(()=>{const head=document.querySelector('.page-head'),link=head.querySelector('#page-help a');if(!link)return[];
            const a=link.getBoundingClientRect(),h=head.getBoundingClientRect(),over=(r)=>r.left<a.right&&a.left<r.right&&r.top<a.bottom&&a.top<r.bottom;
            const words=[...head.querySelectorAll('h1,.page-place,dt,dd,.page-action a')].filter(n=>{const range=document.createRange();range.selectNodeContents(n);return[...range.getClientRects()].some(over)}).map(n=>n.innerText);
            return a.top<h.top||a.bottom>h.bottom||a.left<h.left||a.right>h.right?['it sticks out',...words]:words})()`);
          must(`${address}: the way to the guide covers nothing`, !covered.length, covered);
          const { jump, most } = await loading(page);
          must(`${address}: nothing jumps`, jump < 0.05, { jump, most });
        }
        must('every page has a view of its own', new Set(views.values()).size === views.size, [...views]);
        await open('/buildings');
        const card = await box('.order-card');
        must('the first card is in sight', card.top < format[1] - 40, card);
        for (const address of QUIET) {
          await open(address);
          must(`${address} is quiet`, await page.js("document.querySelector('.page-head').dataset.head==='quiet'&&!document.querySelector('.page-head img')"));
          // Its dark ground is painted under the title, and it begins below the words of the title.
          const words = await page.js("(()=>{const h=document.querySelector('.page-head h1'),a=document.querySelector('#page-help a')?.getBoundingClientRect(),r=document.createRange();r.selectNodeContents(h);return{free:!a||a.top>=Math.floor(r.getBoundingClientRect().bottom),above:getComputedStyle(h).position==='relative'}})()");
          must(`${address}: nothing lies over the title`, words.free && words.above, words);
        }
      });
    }

    await scene('a page that changes in place brings its header with it', async () => {
      await open('/buildings');
      await page.js('(window.sameDocument=true,1)');
      const headNow = () => page.js("(()=>{const n=document.querySelector('.page-head'),i=n.querySelector('img');return{head:n.dataset.head,title:n.querySelector('h1').innerText,facts:n.querySelectorAll('.page-facts>div').length,place:n.querySelector('.page-place').innerText,picture:i?new URL(i.currentSrc||i.src).pathname:n.dataset.head==='quiet'?null:getComputedStyle(n.querySelector('.page-picture'),'::before').backgroundImage,help:n.querySelector('#page-help a')?.getAttribute('href'),same:window.sameDocument===true}})()");
      const first = await headNow();
      const follow = async (address, head) => {
        await page.js(`(document.querySelector('.rail a[href="${address}"]').click(),1)`);
        must(`to ${address}`, await page.until(`location.pathname==='${address}'&&document.querySelector('.page-head').dataset.head==='${head}'&&document.querySelector('[data-view]')?.getAttribute('aria-busy')==='false'`, 15000), await headNow());
        await sleep(400);
        return headNow();
      };
      const fleet = await follow('/fleet', 'fleet');
      must('the fleet scene replaces the planet', fleet.same && fleet.picture?.includes('fleet-') && fleet.picture !== first.picture && fleet.title !== first.title && fleet.facts >= 2 && fleet.place === first.place && fleet.help !== first.help, [first, fleet]);
      const quiet = await follow('/messages', 'quiet');
      must('nothing is left on a quiet page', quiet.same && !quiet.picture && !quiet.facts && !quiet.place, quiet);
      const back = await follow('/buildings', 'buildings');
      must('and it comes again', back.same && back.picture === first.picture && back.facts === first.facts, [first, back]);
    });

    const speak = async (tag) => {
      await page.js(`(document.querySelector('.languages button[lang="${tag}"]').click(),1)`);
      must(`in ${tag}`, await page.until(`document.documentElement.lang==='${tag}'&&document.readyState==='complete'`, 20000));
      await page.ready();
    };

    await scene('a phone cuts no word of the header and breaks none badly, in any language', async () => {
      const wrong = [];
      try {
        await open('/buildings');
        // Room for five letters of seven.
        await page.js(`(()=>{const n=document.createElement('div');n.textContent='Planted';Object.assign(n.style,{width:'20rem',overflowWrap:'anywhere'});document.querySelector('main').append(n);
          const five=document.createRange();five.setStart(n.firstChild,0);five.setEnd(n.firstChild,5);n.style.width=five.getBoundingClientRect().width+2+'px';return 1})()`);
        const planted = await badBreaks(page);
        must('a planted bad break is found', planted.some((said) => said.startsWith('Planted (5+2')), planted);
        const all = await sectionLinks();
        must('many pages', all.length > 25 && PICTURED.every((address) => all.includes(address)), all);
        for (const tag of ['en-US', 'de-DE', 'es-ES', 'fr-FR', 'it-IT', 'pt-PT']) {
          await open('/buildings');
          if (tag !== 'en-US') await speak(tag);
          for (const address of all) {
            await open(address);
            for (const [size, format] of [['phone', SIZES.phone], ['narrow', SIZES.narrow]]) {
              await page.size(...format);
              const said = await page.js(`(()=>{const head=document.querySelector('.page-head').getBoundingClientRect(),words=document.querySelector('.page-words');
                return{height:head.height,out:words.getBoundingClientRect().top<head.top-.5,cut:[...words.querySelectorAll('h1,dt,dd')].filter(n=>n.getClientRects().length&&(n.scrollWidth>n.clientWidth+1||n.getBoundingClientRect().right>head.right-8)).map(n=>n.innerText)}})()`);
              if (PICTURED.includes(address) && (said.out || said.cut.length || said.height < 120 || said.height > 145)) wrong.push([tag, size, address, said]);
              const broken = await badBreaks(page);
              if (broken.length) wrong.push([tag, size, address, broken]);
            }
          }
          await page.size(...LAPTOP);
        }
      } finally {
        await page.size(...LAPTOP);
        await open('/buildings');
        if (await page.js("document.documentElement.lang!=='en-US'")) await speak('en-US');
      }
      wrong.forEach((one) => console.log(`     ${JSON.stringify(one)}`));
      must('all whole', !wrong.length, wrong.length);
    });

    await scene('double-sized text leaves phone titles whole and notification choices in their panel', async () => {
      try {
        for (const address of ['/buildings', '/achievements', '/overview']) {
          await open(address);
          if (address === '/overview') await speak('fr-FR');
          await page.js("document.documentElement.style.fontSize='200%'");
          for (const format of [SIZES.phone, SIZES.narrow]) {
            await page.size(...format);
            const title = await page.js(`(async()=>{
              await document.fonts.ready;
              const h=document.querySelector('.page-head h1'),words=h.innerText.split(/\\s+/);
              const r=document.createRange(),node=h.firstChild;
              return {text:h.innerText,wide:h.scrollWidth-h.clientWidth,broken:words.filter(word=>{
                const start=node.data.indexOf(word);
                r.setStart(node,start); r.setEnd(node,start+word.length);
                return r.getClientRects().length>1;
              })};
            })()`);
            must(`${address} at ${format[0]}`, title.wide <= 1 && !title.broken.length, title);
          }
        }
        await page.size(...SIZES.desktop);
        await open('/account/notifications');
        await page.js("document.documentElement.style.fontSize='200%'");
        for (const format of [SIZES.desktop, SIZES['zoom-200'], SIZES.narrow]) {
          await page.size(...format);
          const overflow = await page.js(`[...document.querySelectorAll('.channel-table')].map(table=>{
            const panel=table.closest('.panel');
            return panel.scrollWidth-panel.clientWidth;
          })`);
          must(`notification channels at ${format[0]}`, overflow.length && overflow.every(px => px <= 1), overflow);
        }
      } finally {
        await page.size(...LAPTOP);
        await open('/buildings');
        if (await page.js("document.documentElement.lang!=='en-US'")) await speak('en-US');
      }
    });

    await scene('an order with a long name is in the header, with its level and its end', async () => {
      await sql(`INSERT INTO construction_queue (planet_id, location_type, building_type, level, start_time, end_time, metal_cost, crystal_cost, deuterium_cost, status, paid)
        VALUES (${planet}, 'planet', 'deuterium_synthesizer', 7, now(), now() + INTERVAL '27 hours', 2562, 854, 0, 'queued', TRUE)`);
      try {
        for (const [tag, words] of [['en-US', 'Deuterium synthesizer to level 7'], ['pt-PT', 'Sintetizador de deutério para o nível 7']]) {
          await open('/buildings');
          if (tag !== 'en-US') await speak(tag);
          for (const [size, format, highest] of [['laptop', LAPTOP, 240], ['phone', SIZES.phone, 145]]) {
            await page.size(...format);
            await open('/buildings');
            const said = await page.js(`(()=>{const w=document.querySelector('.page-facts .is-running'),h=document.querySelector('.page-head').getBoundingClientRect(),d=w?.querySelector('dt'),r=w?.getBoundingClientRect();
              return w&&{words:d.innerText,ends:w.querySelector('time').innerText,cut:d.scrollWidth>d.clientWidth+1,inside:r.bottom<=h.bottom&&w.closest('.page-words').getBoundingClientRect().top>=h.top,height:h.height}})()`);
            must(`${tag} ${size}`, said && said.words === words && /^1\D+2\D/.test(said.ends) &&!said.cut && said.inside && said.height <= highest, said);
            await shot(`order-buildings-${tag}-${size}`);
          }
          none(`looks: layout with an order, ${tag}`, await layout(page));
          await page.size(...LAPTOP);
        }
      } finally {
        await sql(`DELETE FROM construction_queue WHERE planet_id = ${planet}`);
        await open('/buildings');
        if (await page.js("document.documentElement.lang!=='en-US'")) await speak('en-US');
      }
    });

    await scene('the galaxy counts one planet as one', async () => {
      await open('/galaxy');
      const said = await page.js("document.querySelector('#galaxy-status').innerText");
      must('no "1 planets"', /planet/.test(said) && !/\b1 (?:planets|players)\b/.test(said), said);
    });

    await scene('small and no picture', async () => {
      await page.size(...LAPTOP);
      await look("page_header = 'small'");
      await open('/buildings');
      must('small', Math.abs((await box('.page-head')).height - 112) < 30, await box('.page-head'));
      await look("page_header = 'off'");
      await open('/buildings');
      must('without', await page.js("getComputedStyle(document.querySelector('.page-picture')).display==='none'"));
      none('looks: layout without a picture', await layout(page));
      await look("page_header = 'large'");
    });

    await scene('a device that asks for less transparency, and what the player has chosen', async () => {
      for (const [header, backdrop, wishes, picture, space] of [
        ['large', 'auto', {}, true, true],
        ['large', 'normal', CLEAR, true, true], ['small', 'weak', CLEAR, true, true],
        ['off', 'normal', CLEAR, false, true], ['large', 'off', {}, true, false], ['large', 'auto', CLEAR, true, false]
      ]) {
        const what = [header, backdrop, wishes];
        await device({ ...wishes, ...STILL });
        await look(`page_header = '${header}', backdrop = '${backdrop}'`);
        await open('/buildings');
        must('the picture of the header', await hasPicture() === picture, what);
        must('the space', await hasSpace() === space, what);
        await checkSky(false);
      }
      for (const [size, format] of [['laptop', LAPTOP], ['phone', SIZES.phone]]) {
        await page.size(...format);
        await look("page_header = 'large', backdrop = 'auto'");
        await device(CLEAR);
        await open('/buildings');
        none(`looks: layout of a plain page, ${size}`, await layout(page));
        await shot(`plain-buildings-command-${size}`);
        await device();
        await open('/buildings');
        await shot(`space-buildings-command-${size}`);
      }
      await page.size(...LAPTOP);
      await open('/account/appearance');
      must('nothing is said without a reason', await page.js("document.querySelector('#look-backdrop-text').hidden"));
      await device(CLEAR);
      must('said at once', await page.until("!document.querySelector('#look-backdrop-text').hidden", 3000));
      must('in words', /Your device asks for less transparency, so the background is plain\./.test(await page.text()));
      await page.js("(document.querySelector('#look-backdrop').scrollIntoView({block:'center'}),1)");
      await shot('choices-plain-laptop');
      none('looks: axe on the reason', await axe(page, LAPTOP));
      await page.js("(()=>{const s=document.querySelector('#look-backdrop');s.value='normal';s.dispatchEvent(new Event('change',{bubbles:true}));return 1})()");
      must('gone with a choice', await page.until("document.querySelector('#look-backdrop-text').hidden", 5000));
      must('the space is there at once', await page.until("getComputedStyle(document.body,'::before').content==='\"\"'", 5000));
      await look("backdrop = 'auto'");
      await device();
    });

    await scene('words of a header can be read at the brightest place behind them', async () => {
      for (const [size, format] of [['laptop', LAPTOP], ['phone', SIZES.phone]]) {
        await page.size(...format);
        for (const wishes of [{}, CLEAR]) {
          await device(wishes);
          for (const address of ['/buildings', '/fleet']) {
            await open(address);
            must('the picture is there', await page.until("(()=>{const i=document.querySelector('.page-picture img');return i?.complete&&i.naturalWidth>0})()", 20000), [address, wishes, await page.js("(()=>{const i=document.querySelector('.page-picture img');return[i&&[i.currentSrc,i.complete,i.naturalWidth],document.querySelector('.page-place')?.textContent,document.querySelector('[data-view]')?.getAttribute('aria-busy'),[...document.querySelectorAll('[role=alert],.notice')].map(n=>n.textContent.slice(0,90))]})()")]);
            const { clip, colours } = await page.js(`(()=>{const n=document.querySelector('.page-words'),r=n.getBoundingClientRect();
              const colours=[...new Set([...n.querySelectorAll('h1,.page-place,.page-place a,dt,dd')].filter(e=>e.getClientRects().length).map(e=>getComputedStyle(e).color))];
              n.style.visibility='hidden';return{clip:{x:r.x,y:r.y,width:r.width,height:r.height,scale:1},colours}})()`);
            const { data } = await page.cdp('Page.captureScreenshot', { format: 'png', clip });
            const { worst, grounds, most } = await page.js(`(async()=>{
              const image=await createImageBitmap(new Blob([Uint8Array.from(atob('${data}'),c=>c.charCodeAt(0))],{type:'image/png'}));
              const canvas=new OffscreenCanvas(image.width,image.height),pen=canvas.getContext('2d');pen.drawImage(image,0,0);
              const {data}=pen.getImageData(0,0,image.width,image.height);
              const light=(rgb)=>rgb.map(v=>v/255).map(v=>v<=.04045?v/12.92:((v+.055)/1.055)**2.4).reduce((sum,v,i)=>sum+v*[.2126,.7152,.0722][i],0);
              let brightest=0;const seen=new Map();
              for(let i=0;i<data.length;i+=4){const key=data[i]<<16|data[i+1]<<8|data[i+2];seen.set(key,(seen.get(key)||0)+1);if(seen.get(key)>1)continue;brightest=Math.max(brightest,light([data[i],data[i+1],data[i+2]]))}
              const contrasts=${JSON.stringify(colours)}.map(c=>(light(c.match(/[\\d.]+/g).slice(0,3).map(Number))+.05)/(brightest+.05));
              return{worst:Math.min(...contrasts),grounds:seen.size,most:Math.max(...seen.values())*4/data.length}})()`);
            console.log(`     ${address} ${size} ${wishes === CLEAR ? 'solid' : 'usual'}: ${worst.toFixed(1)} to 1, ${grounds} colours behind the words`);
            must('at least 4.5 to 1', worst >= 4.5, { address, size, wishes, worst });
            // The rounded corner of the header has a few points of its own.
            if (wishes === CLEAR) must('one solid colour', most > 0.999, { address, size, grounds, most });
          }
        }
      }
      await page.size(...LAPTOP);
      await device();
    });

    await scene('a browser that saves data gets no pictures for show', async () => {
      await open('/buildings');
      must('there is a picture otherwise', await page.until("!!document.querySelector('.page-picture img')?.currentSrc", 20000));
      const usual = await page.js("(()=>{const i=document.querySelector('.page-picture img');return[i.src,...i.srcset.split(',').map(s=>new URL(s.trim().split(' ')[0],location.href).href)]})()");
      await page.cdp('Network.setExtraHTTPHeaders', { headers: { 'Save-Data': 'on' } });
      page.requests.length = 0;
      await open('/buildings');
      const asked = page.requests.map(({ url }) => url).filter((url) => /space-/.test(url) || usual.includes(url));
      must('nothing is fetched', !asked.length, asked);
      must('and nothing is shown', !await hasPicture() && !await hasSpace());
      await page.cdp('Network.setExtraHTTPHeaders', { headers: {} });
    });

    await scene('text on space has a dark ground', async () => {
      const all = await sectionLinks();
      must('many pages', all.length > 25, all);
      const found = {};
      for (const address of [...all, '/marketplace?tab=sell', '/messages?to=OdoKray']) {
        await open(address);
        const some = await bare(page);
        if (some.length) found[address] = some;
      }
      // A notice comes and goes, so it may not be there on any of these pages.
      await page.js(`(document.querySelector('#notices').insertAdjacentHTML('beforeend','<div class="notice warn"><span></span><div><strong>Test</strong><p>Test</p></div></div>'),1)`);
      const noticed = await bare(page);
      if (noticed.length) found['a notice'] = noticed;
      if (Object.keys(found).length) console.log(JSON.stringify(found, null, 1));
      must('none without', !Object.keys(found).length, found);
    });

    await scene('the sky drifts in fixed layers that never take a click', async () => {
      page.requests.length = 0;
      await open('/buildings');
      await checkSky(true);
      const initial = {};
      for (const side of Object.keys(sky)) {
        const now = await layer(side);
        must(side, now.content === '""' && now.position === 'fixed' && now.pointer === 'none' && now.mode.startsWith('luminance'), now);
        initial[side] = now.transform;
      }
      await sleep(400);
      for (const side of Object.keys(sky)) must(`${side} moves`, (await layer(side)).transform !== initial[side]);
      const asked = page.requests.map(({ url }) => url).filter((url) => /space-/.test(url));
      must('few pictures, once each', asked.length <= 4 && new Set(asked).size === asked.length, asked);
      // `look.rs` works out the contrast of text with this brightness.
      const brightest = await page.js(`(async()=>{const rules=[...document.styleSheets].map(s=>s.href);const css=(await Promise.all(rules.map(u=>fetch(u).then(r=>r.text())))).join('');
        const names=[...new Set(css.match(/[^("']*space-(?:nebula|veil)-[^)"']*/g))],found=[];
        for(const name of names){const image=await createImageBitmap(await (await fetch(name)).blob());const pen=new OffscreenCanvas(image.width,image.height).getContext('2d');pen.drawImage(image,0,0);
          const {data}=pen.getImageData(0,0,image.width,image.height);let most=0;for(let i=0;i<data.length;i+=4)most=Math.max(most,.2126*data[i]+.7152*data[i+1]+.0722*data[i+2]);found.push(most/255)}
        return found})()`);
      must('the clouds are no brighter than was reckoned with', brightest.length >= 4 && brightest.every((most) => most > 0.1 && most <= 0.803), brightest);
      const clouds = (await layer('before')).opacity;
      await look("backdrop = 'weak'");
      await open('/buildings');
      must('weaker', Math.abs((await layer('before')).opacity - clouds / 2) < 0.01, clouds);
      const stars = (await layer('after')).opacity;
      must('stars stay faint while moving', stars >= 0.43 && stars <= 0.5, stars);
      page.requests.length = 0;
      await look("backdrop = 'off'");
      await open('/buildings');
      // Before `layer` asks for the style, which alone makes Chrome fetch what is in it.
      const fetched = page.requests.map(({ url }) => url).filter((url) => /space-/.test(url));
      must('nothing is fetched for it', !fetched.length, fetched);
      must('off', (await layer('before')).content === 'none' && (await layer('after')).content === 'none');
      await look("backdrop = 'normal'");
      for (const [what, wanted] of [
        ['more contrast', [{ 'prefers-contrast': 'more' }]], ['forced colours', [{ 'forced-colors': 'active' }]], ['print', [{}, 'print']]
      ]) {
        // Whatever the player has chosen.
        await look("page_header = 'large'");
        await device(...wanted);
        await open('/buildings');
        must(what, (await layer('before')).content === 'none' && !await hasPicture(), await layer('before'));
      }
      await device();
      await look('high_contrast = TRUE');
      await open('/buildings');
      must('high contrast of the player', (await layer('before')).content === 'none' && !await hasPicture());
      await look("high_contrast = FALSE, page_header = 'large', backdrop = 'auto'");
    });

    const kept = () => one(`SELECT motion || ' ' || motion_asked || ' ' || COALESCE(reduce_motion, FALSE) FROM theme_preferences WHERE user_id = ${player}`);
    const motionNow = () => page.js("document.documentElement.dataset.motion");
    const remembered = () => page.js("(/(?:^|; )universus_motion=(\\w*)/.exec(document.cookie)||[])[1]||''");
    const choose = (key, value) => page.js(`(()=>{const s=document.querySelector('#look-${key}');s.value='${value}';s.dispatchEvent(new Event('change',{bubbles:true}));return 1})()`);
    const HINT = "document.querySelector('[data-motion-hint]')";

    await scene('research lights fit the photograph and stop with reduced motion', async () => {
      await open('/research');
      const portraits = () => page.js(`(async () => {
        const frames = [...document.querySelectorAll('#panel-list .facility > .art[data-art]')];
        return Promise.all(frames.map(async frame => {
          const image = frame.querySelector('img');
          image.loading = 'eager';
          await image.decode();
          const light = getComputedStyle(frame, '::before');
          const picture = getComputedStyle(image);
          const height = Math.max(frame.clientHeight, frame.clientWidth * image.naturalHeight / image.naturalWidth);
          return { key: frame.dataset.art, animation: light.animationName, content: light.content,
            clipped: light.clipPath.startsWith('polygon('),
            trace: light.backgroundImage !== 'none' && !!light.getPropertyValue('--trace'),
            aligned: Math.abs(parseFloat(light.height) - height) < 4 && getComputedStyle(frame).overflow === 'hidden',
            stable: picture.animationName === 'none' && picture.transform === 'none' };
        }));
      })()`);
      const moving = await portraits();
      for (const [key, effect] of [['combustion_drive', 'exhaust-flow'], ['armour_technology', 'bevel-glint']]) {
        const card = moving.find((item) => item.key === key);
        must(key + ' animates only its exposed surface', card?.animation === effect && card.clipped, card);
      }
      must('all technologies illustrated', moving.length === 16, moving);
      for (const card of moving) {
        must('light confined to the instrument', card.stable && card.aligned && card.trace
          && !['none', 'instrument-light'].includes(card.animation), card);
      }
      await device(STILL);
      must('motion preference applied', await page.until("document.documentElement.dataset.motion==='reduced'", 2000));
      for (const card of await portraits()) {
        must('no moving layer', card.stable && card.animation === 'none' && card.content === 'none', card);
      }
    });

    await scene('one choice for everything that moves goes before the device', async () => {
      await look("motion = 'auto', motion_asked = TRUE, reduce_motion = FALSE");
      await open('/buildings');
      must('as the device: it moves', await motionNow() === 'full');
      await checkSky(true);
      await device(STILL);
      must('the device changes its mind', await page.until("document.documentElement.dataset.motion==='reduced'", 2000), await motionNow());
      await checkSky(false);
      await open('/account/appearance');
      await choose('motion', 'always');
      must('always, at once', await page.until("document.documentElement.dataset.motion==='full'", 5000), await motionNow());
      must('kept', await kept() === 'always true false' && await remembered() === 'always', [await kept(), await remembered()]);
      await open('/buildings');
      must('it moves on a device without animations', await motionNow() === 'full');
      await checkSky(true);
      await device();
      await open('/account/appearance');
      await choose('motion', 'reduced');
      must('reduced, at once', await page.until("document.documentElement.dataset.motion==='reduced'", 5000), await motionNow());
      await checkSky(false);
      must('kept as well', await kept() === 'reduced true true' && await remembered() === 'still', [await kept(), await remembered()]);
      await choose('motion', 'auto');
      must('the device again', await page.until("document.documentElement.dataset.motion==='full'", 5000) && await remembered() === '', [await motionNow(), await remembered()]);
      await choose('header', 'small');
      await sleep(800);
      must('both kept', await one(`SELECT motion || page_header FROM theme_preferences WHERE user_id = ${player}`) === 'autosmall');
      none('looks: axe on the choices', await axe(page, LAPTOP));
    });

    await scene('day and night are browser choices beside motion', async () => {
      await open('/account/appearance');
      must('planet time and fixed views', await page.js("[...document.querySelector('#look-daytime').options].map(option=>option.value).join(',')==='auto,day,night'"));
      for (const light of ['night', 'day']) {
        await choose('daytime', light);
        await open('/buildings');
        must(`pictures follow ${light}`, await page.until(`document.documentElement.dataset.catalogueLight==='${light}'`));
        await open('/account/appearance');
        must(`remembers ${light}`, await page.js(`document.querySelector('#look-daytime').value==='${light}'`));
      }
    });

    await scene('a device without animations is asked about them once', async () => {
      const unasked = () => look("motion = 'auto', motion_asked = FALSE, reduce_motion = FALSE");
      await unasked();
      for (const address of ['/overview', '/account/appearance']) {
        await device();
        await open(address);
        must(`${address}: no question where animations are on`, !await page.js(`!!${HINT}`));
        await device(STILL);
        await open(address);
        must(`${address}: only Appearance asks`, await page.js(`!!${HINT}`) === (address === '/account/appearance'));
      }
      none('looks: axe on the question', await axe(page, LAPTOP));
      await page.size(...SIZES.phone);
      await open('/account/appearance');
      none('looks: layout with the question', await layout(page));
      await shot('motion-question-phone');
      await page.size(...LAPTOP);
      await open('/account/appearance');
      await shot('motion-question');
      await page.js("(document.querySelector('[data-motion-answer=\"auto\"]').click(),1)");
      must('the question goes', await page.until(`!${HINT}`, 5000));
      must('no: the device decides', await kept() === 'auto true false' && await motionNow() === 'reduced' && await remembered() === '', [await kept(), await motionNow()]);
      must('the keyboard is not lost', await page.js("document.activeElement!==document.body"));
      for (const address of ['/overview', '/account/appearance']) {
        await open(address);
        must(`${address}: not asked again`, !await page.js(`!!${HINT}`));
      }
      await unasked();
      await open('/account/appearance');
      await page.js("(document.querySelector('[data-motion-answer=\"always\"]').click(),1)");
      must('yes: it moves', await page.until(`!${HINT}&&document.documentElement.dataset.motion==='full'`, 5000), await motionNow());
      must('kept as always', await kept() === 'always true false' && await remembered() === 'always', [await kept(), await remembered()]);
    });

    await scene('missing energy is said, with ways out that lead there', async () => {
      await set(`${LEVELS}, solar_plant = 9`);
      await open('/overview');
      const strip = await page.js("document.querySelector('#energy')?.innerText||''");
      must('the strip', /You are [\d,]+ energy short\.\s+Your mines work at \d+%/.test(strip) && /You lose [\d,]+ metal/.test(strip), strip);
      must('the bar', /−\d+% production/.test(await page.js("document.querySelector('[data-resource=energy]').innerText")));
      must('the list of planets', /Too little energy/.test(await page.js("document.querySelector('.colony-list').innerText")));
      await shot('energy-overview-laptop');
      await page.click('.energy-way');
      must('the bar leads to the ways', await page.until("document.activeElement?.id==='energy'&&document.querySelectorAll('.energy-ways>li').length>0", 15000), await page.js("[location.href,document.activeElement?.outerHTML.slice(0,200),document.querySelector('#energy')?.innerText]"));
      await shot('energy-buildings-laptop');
      const MARK = '[data-card=metal_mine] .cost > .energy-mark:last-child > button';
      const mark = () => page.js(`(()=>{const n=document.querySelector('${MARK}'),s=getComputedStyle(n),f=getComputedStyle(n,'::after'),o=document.querySelector('[data-card=metal_mine] .cost>li:first-child').getBoundingClientRect(),e=document.createElement('i');e.style.color='var(--danger)';document.body.append(e);const red=getComputedStyle(e).color;e.remove();const r=n.getBoundingClientRect();return{words:n.getAttribute('aria-label'),figure:n.innerText.trim(),signs:n.querySelectorAll('.icon').length,height:r.height,beside:o.height,reach:[parseFloat(f.width),parseFloat(f.height)],plain:s.borderTopWidth==='0px'&&s.backgroundColor==='rgba(0, 0, 0, 0)',red:s.color===red}})()`);
      const seen = await mark();
      must('the price of the mine ends with one small mark', /energy short|less an hour/.test(seen.words) && /^−[\d,]+$/.test(seen.figure) && seen.signs === 2, seen);
      none('looks: axe with a shortage', await axe(page, LAPTOP));
      const told = "[...(document.querySelector('#tip')?.querySelectorAll('p:not(.tip-title)')||[])].map(n=>n.innerText)";
      for (const [size, format] of [['desktop', SIZES.desktop], ['phone', SIZES.phone], ['narrow', SIZES.narrow]]) {
        await page.size(...format);
        await open('/buildings');
        await page.js(`(document.querySelector('${MARK}').scrollIntoView({block:'center'}),1)`);
        const closed = await mark();
        must(`a finger hits the mark, ${size}`, closed.reach.every((each) => each >= 44), closed);
        must(`it looks like a missing resource, ${size}`, closed.plain && closed.red && closed.height <= closed.beside + 1, closed);
        await page.click(MARK);
        must(`its tooltip has a line for each thought, ${size}`, await page.until(`(${told}).length>=4`, 3000), await page.js(told));
        const opened = await mark();
        must(`and it is the same when open, ${size}`, opened.plain && opened.red, opened);
        await shot(`energy-mark-${size}`);
        none(`looks: layout with the tooltip of the mark, ${size}`, await layout(page));
        await page.key('Escape');
        must(`Escape closes it, ${size}`, await page.until("!document.querySelector('#tip')", 2000));
        const SHIFT = 8;
        await page.key('Tab', SHIFT);
        must(`the keyboard opens it, ${size}`, await page.tabTo(MARK, 3) && await page.until(`(${told}).length>=4`, 2000), await page.js("document.activeElement?.outerHTML.slice(0,200)"));
        await page.key('Escape');
      }
      await page.size(...SIZES.phone);
      await open('/buildings');
      must('the bar of a phone has the figure in full', await page.js("(()=>{const n=document.querySelector('.way-short'),r=n.getBoundingClientRect(),c=n.closest('small').getBoundingClientRect();return /^−\\d+%$/.test(n.innerText)&&r.width>0&&r.right<=c.right+.5})()"));
      await shot('energy-buildings-phone');
      await open('/overview');
      await shot('energy-overview-phone');
      await page.size(...LAPTOP);
      await set(`${LEVELS}, solar_plant = 18`);
      await open('/overview');
      must('and nothing without a shortage', await page.js("!document.querySelector('#energy,.energy-way,.colony-short')"));
    });

    if (SHOTS) {
      await usual();
      for (const [size, format] of [['desktop', SIZES.desktop], ['phone', SIZES.phone]]) {
        await page.size(...format);
        await sql(`INSERT INTO player_cosmetics (user_id, cosmetic_code, kind, source) VALUES (${player}, 'matrix-complete', 'theme', 'purchase'), (${player}, 'architect-theme', 'theme', 'matrix') ON CONFLICT DO NOTHING`);
        for (const theme of THEMES) {
          // Two steps: never two worn at once.
          await sql(`UPDATE player_cosmetics SET worn = FALSE WHERE user_id = ${player}; UPDATE player_cosmetics SET worn = TRUE WHERE user_id = ${player} AND cosmetic_code = '${theme}'`);
          await look(`theme_key = '${THEMES.indexOf(theme) < 4 ? theme : 'command'}'`);
          for (const address of theme === 'command' ? ['/overview', ...PICTURED] : ['/overview', '/buildings', '/galaxy']) {
            await open(address);
            await sleep(600);
            await shot(`${address.slice(1)}-${theme}-${size}`);
          }
        }
      }
    }
  } finally {
    try { await sql(`UPDATE config_parameters SET current_value = '${Number(original)}' ${quota}`); }
    finally { await chrome.close(); }
  }
}
