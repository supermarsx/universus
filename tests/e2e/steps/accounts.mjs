// People come: with a password, with two-step login, through a sign-in provider,
// and as staff.
import { ADMIN_SITE, linkIn, sleep } from '../world.mjs';

/** Notes the number and the universe of a new account, as the directory has them. */
async function found(world, name) {
  const me = world.people[name];
  const [row] = await world.need(`${name} is in the directory once`, () => world.rows('shard-1', `SELECT user_id::text AS id, universe_id FROM directory_accounts WHERE username_normalized = lower('${name}') AND user_id IS NOT NULL`), (rows) => rows.length === 1);
  Object.assign(me, { id: row.id, universe: row.universe_id });
}

/** Signs somebody up at the site and proves the address with the mailed link. */
export async function signUp(world, name, universe) {
  const me = world.invent(name);
  const page = await world.visitor(name);
  await page.open('/register');
  await page.fill({
    '#register-form [name=username]': name, '#register-form [name=email]': me.email,
    '#register-form [name=password]': me.password, '#register-form [name=password_confirm]': me.password,
    '#register-form [name=accept_terms]': true, '#register-form [name=confirm_age]': true
  });
  if (universe) {
    await page.expect(`[...document.querySelector('#register-form [name=universe]').options].some(o=>o.value==='${universe}')`, `the universe ${universe} is not offered`);
    await page.set('#register-form [name=universe]', universe);
  }
  await page.submit('#register-form');
  await page.expect("location.pathname==='/overview'", `${name} cannot sign up`, 60_000);
  await page.ready();
  page.signedIn = true;
  await found(world, name);
  const mail = await world.mail(me.email, /verify-email/);
  await page.go(linkIn(mail.text, 'verify-email'));
  await page.submit('form[data-auth-form=email]');
  await world.need(`the address of ${name} is proved`, async () => (await world.ofPerson(name, `SELECT email_verified FROM users WHERE id = ${me.id}`))[0]?.email_verified);
  return page;
}

/** Fills the pages of authentik, which are web components inside each other. */
async function signInAtProvider(page, name, password) {
  const field = (selector) => `(()=>{const look=(root)=>{const own=root.querySelector(${JSON.stringify(selector)});if(own&&own.getClientRects().length)return own;for(const n of root.querySelectorAll('*'))if(n.shadowRoot){const inner=look(n.shadowRoot);if(inner)return inner}return null};return look(document)})()`;
  for (const [selector, value] of [['input[name=uidField]', name], ['input[name=password]', password]]) {
    await page.expect(`!!${field(selector)}`, `the sign-in provider shows no ${selector}`, 60_000);
    await sleep(300);
    await page.js(`(${field(selector)}.focus(),1)`);
    await page.cdp('Input.insertText', { text: value });
    // Its form does not listen at once; a person would press Enter again too.
    for (let press = 0; press < 10 && await page.js(`!!${field(selector)}`).catch(() => false); press += 1) {
      for (const type of ['keyDown', 'keyUp']) await page.cdp('Input.dispatchKeyEvent', { type, key: 'Enter', code: 'Enter', windowsVirtualKeyCode: 13, ...(type === 'keyDown' ? { text: '\r' } : {}) });
      await page.until(`!${field(selector)}`, 2500);
    }
  }
}

export default [
  {
    id: 'sign-up', name: 'Sign up, prove the address by mail', requirements: ['IDN-001', 'IDN-004', 'DLV-001'],
    async run(world) {
      const ada = await signUp(world, 'Ada');
      const me = world.people.Ada;
      const here = await world.both(`SELECT count(*) FROM users WHERE id = ${me.id} AND username = 'Ada'`);
      world.check('the account is in one database alone', Number(here['shard-1']) + Number(here['shard-2']) === 1, here);
      world.check('one mail to prove the address', (await world.mails(me.email)).filter(({ text }) => /verify-email/.test(text)).length === 1);
      const planet = await world.planet('Ada');
      await ada.open('/overview');
      world.check('the first planet is on the page', await ada.says(planet.name), planet.name);
      world.facts.universe = me.universe;
    }
  },
  {
    id: 'two-step', name: 'Two-step login', requirements: ['IDN-017'], needs: ['sign-up'],
    async run(world) {
      const ada = await world.player('Ada');
      const me = world.people.Ada;
      await ada.open('/account/2fa');
      await ada.set('main form [name=current]', me.password);
      await ada.submit('main form');
      await ada.expect("!!document.querySelector('main code.secret')", 'no key for the app');
      me.secret = (await ada.text('main code.secret')).replace(/\s/g, '');
      await ada.set('main form [name=code]', await world.code('Ada'));
      await ada.submit('main form');
      await ada.expect("document.querySelectorAll('.code-list li').length>=8", 'no backup codes');
      await ada.click('[data-done]');
      const fresh = await world.visitor('Ada', 'again');
      await fresh.open('/login');
      await fresh.fill({ '#login-form [name=email]': me.email, '#login-form [name=password]': me.password });
      await fresh.submit('#login-form');
      await fresh.expect("document.querySelector('[data-step=code]')?.hidden===false", 'the password alone is enough');
      world.check('the password alone opens nothing', (await fresh.ask('GET', '/api/planets')).status === 401);
      await fresh.set('#login-form [name=code]', '000000');
      await fresh.submit('#login-form');
      world.check('a wrong code opens nothing', await fresh.until("[...document.querySelectorAll('.field-error')].some(n=>!n.hidden)") && (await fresh.ask('GET', '/api/planets')).status === 401);
      await fresh.set('#login-form [name=code]', await world.code('Ada'));
      await fresh.submit('#login-form');
      await fresh.expect("location.pathname==='/overview'", 'the right code does not open the game', 30_000);
      world.checks += 1;
      await world.forget('Ada', 'again');
    }
  },
  {
    id: 'provider', name: 'Sign in through authentik', requirements: ['IDN-029'],
    async run(world) {
      const me = world.invent('Nova', { password: undefined, provider: true });
      await world.stack.signInReady();
      const page = await world.visitor('Nova');
      await page.open('/login');
      await page.click('[data-provider=authentik]');
      await signInAtProvider(page, 'nova', world.stack.signInPassword);
      await page.expect("!!document.querySelector('#register-form[data-with-provider]')", 'no way back from the provider', 60_000);
      await page.expect("document.querySelector('#register-form [name=email]').value!==''", 'the address of the provider is not filled in');
      await page.fill({ '#register-form [name=username]': 'Nova', '#register-form [name=accept_terms]': true, '#register-form [name=confirm_age]': true });
      await page.submit('#register-form');
      await page.expect("location.pathname==='/overview'", 'Nova cannot sign up', 60_000);
      page.signedIn = true;
      await found(world, 'Nova');
      await world.forget('Nova');
      const again = await world.visitor('Nova');
      await again.open('/login');
      await again.click('[data-provider=authentik]');
      await signInAtProvider(again, 'nova', world.stack.signInPassword);
      await again.expect("location.pathname==='/overview'", 'the second sign-in does not lead into the game', 60_000);
      again.signedIn = true;
      const [{ count }] = await world.ofPerson('Nova', `SELECT count(*) FROM users WHERE lower(email) = '${me.email}'`);
      world.check('the second sign-in finds the same account', Number(count) === 1, count);
      world.check('the page is that of Nova', String((await again.get('/api/users/me')).id) === String(me.id));
    }
  },
  {
    id: 'friends', name: 'Three more players', requirements: ['IDN-001'], needs: ['sign-up'],
    async run(world) {
      for (const name of ['Bram', 'Cleo', 'Dana']) await signUp(world, name);
      const names = (await world.rows('shard-1', 'SELECT username_normalized AS name FROM directory_accounts WHERE user_id IS NOT NULL')).map(({ name }) => name);
      world.check('all are in the directory', ['ada', 'bram', 'cleo', 'dana'].every((name) => names.includes(name)), names);
    }
  },
  {
    id: 'staff', name: 'Three members of staff', requirements: ['ADM-001', 'IDN-017'], needs: ['sign-up'],
    async run(world) {
      const said = await world.stack.staff('address');
      world.facts.adminAddress = said.match(/https?:\/\/[^\s/]+\/[\w-]+/)[0].replace(/^https?:\/\/[^/]+/, ADMIN_SITE);
      for (const name of ['Vera', 'Olga', 'Tess']) {
        const own = await signUp(world, name);
        world.check(`${name} is no staff before`, (await own.ask('GET', '/api/users/me')).status === 200);
        world.people[name].activation = (await world.stack.staff('superadmin', name)).split('once:')[1].trim().split(/\s/)[0];
        await world.staff(name);
        // Staff do not play during the journey, and their code belongs to one app.
        await world.forget(name);
      }
      const roles = await world.rows('shard-1', "SELECT u.username FROM staff_role_grants g JOIN users u ON u.id = g.user_id JOIN roles r ON r.id = g.role_id WHERE r.name = 'superadmin'");
      world.check('the three are superadmins in the database', roles.length === 3, roles);
      const page = await world.visitor('stranger');
      await page.go(world.facts.adminAddress);
      world.check('nobody else gets behind the sign-in', await page.has('form[data-step-form=sign-in]') && !(await page.text()).includes('Overview'));
      await page.go(`${ADMIN_SITE}/admin`);
      world.check('a guessed address says nothing about staff', !await page.has('form[data-step-form=sign-in]'));
      await world.forget('stranger');
    }
  }
];
