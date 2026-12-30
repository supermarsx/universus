import { withFonts } from '../browser-fonts.mjs';
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { test } from 'node:test';
import { browser } from '../admin-configuration/driver.mjs';

const read = file => readFileSync(new URL('../../crates/app-web-frontend/' + file, import.meta.url), 'utf8');
const css = withFonts(['tokens', 'base', 'shell', 'components'].map(name => read('src/styles/' + name + '.css')).join('\n'));
const source = read('src/client/auth.js');
const world = {
  id: 21, state: 'online', registrationOpen: true, launchPending: true, name: 'Andromeda',
  launchAt: 1900000000, createdAt: 1230000000, playerCount: 12345, speed: 5, fleetFactor: 1.5,
  rules: { 'fleet.ship_speed_multiplier': 0.75, 'research.time_multiplier': 1.2,
    'buildings.time_multiplier': 0.35, 'resources.production_multiplier': 3,
    'fleet.fuel_consumption_multiplier': 4.5, 'combat.damage_multiplier': 7, private: 'SECRET' }
};

function intro(language, captureApi) {
  const texts = JSON.parse(read('locales/' + language + '/public.json'));
  return new Function('globalThis', 't', 'language', 'escapeHtml', 'formatDateTime', 'captureApi',
    source + '\nreturn {latestUniverse,universeSpotlight,showLatestUniverse,registrationRules};')({},
    key => { assert.ok(texts[key], language + key); return texts[key]; }, language,
    s => String(s).replaceAll('<', '&lt;'), ms => new Date(ms).toISOString(), captureApi);
}

test('players see weekly windows, the clock policy and the next opening before joining', () => {
  for (const language of ['en-US','de-DE','es-ES','fr-FR','it-IT','pt-PT']) {
    const { universeSpotlight, registrationRules } = intro(language);
    const texts = JSON.parse(read('locales/' + language + '/public.json'));
    const nextOpenAt = 1900000600;
    const time = new Date(nextOpenAt * 1000).toISOString();
    const item = { ...world, launchPending:false, nextOpenAt, playHours:{
      timeZone:'Europe/Lisbon', pauseGameplay:true, windows:[
        {days:[1,3], start:'12:00', end:'13:00'}, {days:[5], start:'19:00', end:'01:00'}
      ]
    }};
    const rules = registrationRules(item);
    for (const label of [time,'Europe/Lisbon','12:00–13:00','19:00–01:00',texts['public.rules.paused']]) assert.ok(rules.includes(label), label);
    assert.ok(universeSpotlight(item).includes(time));
    item.playHours.pauseGameplay = false;
    assert.ok(registrationRules(item).includes(texts['public.rules.running']));
    assert.ok(!registrationRules(world).includes(texts['public.rules.play_hours']));
  }
});

test('the same universe description appears once as plain text in each public view', () => {
  const { universeSpotlight, registrationRules } = intro('en-US');
  for (const render of [universeSpotlight, registrationRules]) {
    const html = render({ ...world, description: 'Pacific Rim\\n<img src=x>' });
    assert.equal(html.split('Pacific Rim').length, 2);
    assert.ok(html.includes('Pacific Rim\\n&lt;img src=x>'));
    assert.doesNotMatch(render(world), /world-description/);
  }
});

test('latest launch or creation wins and closed worlds cannot hijack registration', () => {
  const { latestUniverse } = intro('en-US');
  const recent = { ...world, id: 22, launchAt: null, createdAt: 1800000000 };
  assert.equal(latestUniverse([recent, world, { ...world, id: 98, state: 'closed' }]), world);
  assert.equal(latestUniverse([recent, { ...world, launchAt: 1100000000 }]), recent);
  assert.equal(latestUniverse([{ ...world, state: 'creating' }]), undefined);
});

test('public launch notices retain the newest live universe, sort future dates, and gate signup', async () => {
  const card = {hidden:true};
  const items = [{...world, id:22, name:'Live', launchPending:false, launchAt:null},
    {...world, id:24, name:'Soon <img>', launchAt:1899000000, registrationOpen:false},
    {...world, id:25, name:'Secret', state:'creating'}, world];
  const screen = intro('en-US', async () => ({ok:true, value:items}));
  await screen.showLatestUniverse(card);
  assert.match(card.innerHTML, /Live.*Soon &lt;img>.*Andromeda/s);
  assert.match(card.innerHTML, /register\?universe=21/);
  assert.doesNotMatch(card.innerHTML, /Secret|register\?universe=24/);
  items.splice(1);
  await screen.showLatestUniverse(card);
  assert.doesNotMatch(card.innerHTML, /Andromeda|Soon/);
});

test('an unavailable universe list leaves sign-in and the generic signup link alone', async () => {
  for (const response of [{ ok: false }, { ok: true, value: [] }, { ok: true, value: null }]) {
    const card = { hidden: true };
    const screen = intro('en-US', async path => {
      assert.equal(path, '/api/universe');
      return response;
    });
    await screen.showLatestUniverse(card);
    assert.deepEqual(card, { hidden: true });
  }
});

test('each language shows published settings only, including invitation requirements and safe names', () => {
  for (const language of ['en-US', 'pt-PT', 'fr-FR', 'es-ES', 'it-IT', 'de-DE']) {
    const { universeSpotlight } = intro(language);
    const card = universeSpotlight({ ...world, name: '<img onerror=alert()>', invitationOnly: true, approvalRequired: true });
    assert.match(card, /&lt;img/);
    assert.match(card, /href="\/register\?universe=21"/);
    assert.match(card, /7×/);
    assert.match(card, /4[.,]5×/);
    assert.doesNotMatch(card, /SECRET|<img|NaN|undefined/);
    assert.doesNotMatch(universeSpotlight({ ...world, launchAt: null, registrationOpen: false }), /href=/);
  }
});

test('public card keeps login usable and rules readable on narrow and wide screens', async t => {
  const chrome = await browser();
  t.after(() => chrome.close());
  const page = await chrome.tab();
  const card = intro('de-DE').universeSpotlight({ ...world, name: 'Alpha'.repeat(10) });
  await page.js(`document.head.appendChild(document.createElement('style')).textContent = ${JSON.stringify(css)}`);
  for (const width of [320, 390, 870, 1024, 1440]) {
    await page.size(width, 800);
    for (const layout of ['login-pair', 'landing']) {
      const result = await page.js(`(() => {
        document.body.innerHTML = '<div class="${layout}"><main class="public-page"><form id="login-form"><input type="email"></form></main><section class="newest-universe"></section></div>';
        const card = document.querySelector('.newest-universe');
        card.innerHTML = ${JSON.stringify(card)};
        const input = document.querySelector('input').getBoundingClientRect();
        const box = card.getBoundingClientRect();
        const fits = () => document.documentElement.scrollWidth <= innerWidth;
        const closed = fits();
        card.querySelectorAll('summary').forEach(node => node.click());
        return [closed, fits(), input.bottom <= box.top || input.right <= box.left, card.querySelectorAll('.intro-rates dd').length];
      })()`);
      assert.deepEqual(result, [true, true, true, 6], layout + width);
    }
  }
});

test('login terms and controls align across locales without clipping the recovery link', async t => {
  const b = await browser();
  t.after(() => b.close());
  const page = await b.tab();
  const file = read('src/pages/public.rs');
  const template = file.slice(file.indexOf('<form id="login-form"'),file.indexOf('{FEEDBACK}',file.indexOf('<form id="login-form"')))
    .replace('{email}', '<div class="field"><label for="email">{{{{public.field.email}}}}</label><input id="email" type="email"></div>');
  await page.js(`document.head.appendChild(document.createElement('style')).textContent = ${JSON.stringify(css)}`);
  for (const lang of ['en-US','de-DE','es-ES','fr-FR','it-IT','pt-PT']) {
    const words = JSON.parse(read('locales/' + lang + '/public.json'));
    const form = template.replace(/\{\{\{\{([^}]+)\}\}\}\}/g, (_, key) => words[key]);
    const markup = `<div class="login-pair"><main class="public-page"><h1 class="auth-title">Log in</h1>${form}</form><a class="auth-switch create-link" href="/register">${words['public.login.register']}</a></main>
      <section class="newest-universe">${intro(lang).universeSpotlight(world)}</section></div>`;
    await page.js(`(document.body.className='auth-page',document.body.innerHTML=${JSON.stringify(markup)},true)`);
    for (const width of [320, 900, 1440]) {
      await page.size(width, 850);
      assert.ok(await page.js(`(() => {
        const rect = s => document.querySelector(s).getBoundingClientRect();
        const field = rect('#email');
        return ['#password','#login-terms','#login-form button[type=submit]'].every(s =>
          Math.abs(rect(s).left - field.left)<1 && Math.abs(rect(s).width-field.width)<1) &&
          Math.abs(rect('#login-terms a').left-field.left)<1 &&
          rect('.login-password-label a').bottom <= rect('#password').top &&
          document.documentElement.scrollWidth <= innerWidth;
      })()`), lang + width);
    }
  }
});

test('signup rules follow the chosen world, scroll inside the dialog and leave the draft alone', async t => {
  const b = await browser();
  t.after(() => b.close());
  const p = await b.tab();
  const openDialog = read('src/client/components.js').match(/function openDialog\(dialog\)[\s\S]*?\n  \}/)[0];
  const trigger = read('src/pages/public.rs').match(/<button [^>]+data-world-rules[^>]*><\/button>/)[0];
  const labels = JSON.parse(read('locales/en-US/public.json'));
  for (const width of [320, 1280]) {
    await p.size(width, 550);
    await p.js(`(async () => {
      document.head.appendChild(document.createElement('style')).textContent = ${JSON.stringify(css)};
      document.body.innerHTML = '<form><input name="username" value="Raider"><div data-universe><select name="universe"></select></div>${trigger}<p data-signup-announcement></p><p data-approval></p><button type="submit">Join</button></form>';
      const $ = (s,r=document) => r.querySelector(s), language='en-US', numeric=Number, formatDateTime=String;
      const t = k => (${JSON.stringify(labels)})[k] || k, escapeHtml = s => String(s).replaceAll('<','&lt;');
      const wireTerms=()=>{}, captureApi=async()=>({ok:true,value:[${JSON.stringify(world)},{...${JSON.stringify(world)},id:22,name:'Orion',description:'Star '.repeat(700)}]});
      ${openDialog}
      ${source.slice(source.indexOf('function registrationRules'),source.indexOf('function wireForgot'))}
      wireRegister(document.forms[0]);
      await Promise.resolve();
      $('select').value='22'; $('select').dispatchEvent(new Event('change'));
    })()`);
    await p.click('[data-world-rules]');
    assert.ok(await p.js(`document.querySelector('dialog:modal h2').textContent.includes('Orion')`));
    assert.ok(await p.js(`(() => {
      const area=document.querySelector('dialog .signup-rules');
      area.querySelectorAll('summary').forEach(el=>el.click());
      area.scrollTop=area.scrollHeight;
      return area.scrollTop>0 && area.scrollWidth<=area.clientWidth+1 &&
        document.querySelector('[data-close]').getBoundingClientRect().top>=0;
    })()`));
    await p.key('Escape');
    assert.ok(await p.until('!document.querySelector("dialog") && document.activeElement.matches("[data-world-rules]")'));
    assert.equal(await p.js('document.forms[0].elements.username.value'), 'Raider');
    await p.js('document.querySelector("select").value="21", document.querySelector("select").dispatchEvent(new Event("change"))');
    await p.click('[data-world-rules]');
    assert.ok(await p.js('document.querySelector("dialog h2").textContent.includes("Andromeda")'));
    await p.click('[data-close]');
    assert.ok(await p.until('!document.querySelector("dialog")'));
  }
});

test('event effects compare public values without exposing private defaults or unknown keys', () => {
  for (const language of ['en-US','de-DE','es-ES','fr-FR','it-IT','pt-PT']) {
    const texts = JSON.parse(read('locales/' + language + '/public.json'));
    const html = intro(language).registrationRules({ ruleChanges: {
      'resources.production_multiplier':['1','2'], 'buildings.time_multiplier':['1','0.5'],
      'fleet.acs_enabled':['true','false'], 'marketplace.fee_percent':[null,'5'],
      'unknown.key':['1','<script>'], 'fleet.speed_multiplier':['1','<img>']
    }});
    assert.ok(html.includes('1× → 2×'));
    assert.ok(html.includes(texts['public.rules.enabled'] + ' → ' + texts['public.rules.disabled']));
    assert.match(html, /<dd>5%<\/dd>/);
    assert.doesNotMatch(html, /unknown|script|img|null/);
    assert.equal((html.match(/<dt>/g) || []).length, 4);
  }
});
