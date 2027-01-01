  // --- Signing in and out, account recovery ---------------------------------

  /** Tells the other tabs of this browser. */
  const sessionChannel = 'BroadcastChannel' in globalThis ? new BroadcastChannel('universus.session') : null;
  sessionChannel?.addEventListener('message', (event) => {
    if (event.data === 'signed-out' && document.body.classList.contains('app')) leaveSession('/login');
  });

  async function logOut() {
    realtime.stop();
    // The site removes the cookies even when the gateway is down.
    await captureApi('/api/auth/logout', { method: 'POST', body: jsonBody({}) });
    sessionChannel?.postMessage('signed-out');
    try { window.sessionStorage.clear(); } catch (_) { /* private mode */ }
    leaveSession('/login');
  }

  /** The token of an emailed link. It leaves the address bar at once. */
  function takeLinkToken() {
    const token = new URLSearchParams(window.location.hash.slice(1)).get('token') || '';
    if (window.location.hash) window.history.replaceState(null, '', window.location.pathname);
    return /^[A-Za-z0-9_-]{20,200}$/.test(token) ? token : '';
  }

  // The gateway counts UTF-8 bytes and uses Rust's Unicode case properties.
  function passwordRules(password) {
    const bytes = new TextEncoder().encode(password).length;
    return {
      length: bytes >= 8 && bytes <= 1024,
      upper: /\p{Uppercase}/u.test(password),
      lower: /\p{Lowercase}/u.test(password),
      digit: /[0-9]/.test(password)
    };
  }

  function passwordProblem(password) {
    const rules = passwordRules(password);
    const failed = Object.keys(rules).find((key) => !rules[key]);
    return failed ? t(`public.password.${failed}`) : '';
  }

  // A local estimate, never a submission requirement. Count characters here,
  // so an emoji or accented letter does not inflate the length estimate.
  function passwordStrength(password) {
    if (!password) return 'empty';
    const length = Array.from(password).length;
    const distinct = new Set(password.toLowerCase()).size;
    if (length < 10 || distinct < 6 || /^(.{1,12})\1+$/u.test(password)
      || /^(?:passw[o0]rd|qwerty|123456|abcdef|universus)[\d\W_]*$/iu.test(password)) return 'weak';
    return length >= 16 && distinct >= 10 ? 'strong' : 'fair';
  }

  function wirePasswordHints(form) {
    const input = form.elements.password;
    const hint = $('#password-hint', form);
    if (!input || !hint) return;
    hint.classList.add('password-hints');
    hint.setAttribute('aria-live', 'polite');
    hint.setAttribute('aria-atomic', 'true');
    let previous;
    const update = () => {
      const rules = passwordRules(input.value);
      const rating = passwordStrength(input.value);
      const checks = Object.entries(rules).map(([key, met]) =>
        `<span data-rule="${key}" data-met="${met}"><span aria-hidden="true">${met ? '✓' : '○'}</span><span class="sr-only">${escapeHtml(t(met ? 'public.password.met' : 'public.password.missing'))} </span>${escapeHtml(t(`public.password.rule_${key}`))}</span>`
      ).join('');
      const html = `<span class="password-strength" data-strength="${rating}">${escapeHtml(t('public.password.strength'))} <strong>${escapeHtml(t(`public.password.${rating}`))}</strong></span><span class="password-rules">${checks}</span>`;
      // Announce a change of state only. The password stays in the field.
      if (previous !== html) {
        hint.innerHTML = html;
        previous = html;
      }
    };
    input.addEventListener('input', update);
    input.addEventListener('change', update);
    update();
  }

  function checkNewPassword(form) {
    const { password, password_confirm: repeat } = form.elements;
    const problem = passwordProblem(password.value);
    if (problem) {
      fieldError(password, problem);
      password.focus();
      return false;
    }
    if (password.value !== repeat.value) {
      fieldError(repeat, t('public.password.different'));
      repeat.focus();
      return false;
    }
    return true;
  }

  /** Runs a request for a form: locks the button, shows progress and errors. */
  function submitForm(form, progress, task) {
    const button = $('button[type="submit"]', form);
    return withButtonLock(button, async () => {
      feedback(form, progress);
      try { await task(); }
      catch (error) { feedback(form, error.message, true); }
    });
  }

  /** Replaces a form by its result and moves the focus there. */
  function showResult(form, text, link) {
    const result = document.createElement('div');
    result.className = 'auth-form';
    result.tabIndex = -1;
    result.setAttribute('role', 'status');
    result.innerHTML = `<p class="callout">${escapeHtml(text)}</p>${link ? `<a class="button wide" href="${escapeHtml(link.href)}">${escapeHtml(link.label)}</a>` : ''}`;
    form.replaceWith(result);
    result.focus();
  }

  function passwordChangeNotice(form) {
    for (const field of ['password', 'code', 'backup', 'mailCode']) {
      if (form.elements[field]) form.elements[field].value = '';
    }
    showResult(form, t('public.login.password_required'), { href: '/forgot-password', label: t('public.reset.new_link') });
  }

  const signInLink = () => ({ href: '/login', label: t('shell.login') });

  // --- Challenge after repeated failures ------------------------------------

  const SHA_CONSTANTS = (() => {
    const fraction = (value) => Math.floor((value - Math.floor(value)) * 2 ** 32) | 0;
    const primes = [];
    for (let candidate = 2; primes.length < 64; candidate += 1) {
      if (primes.every((prime) => candidate % prime)) primes.push(candidate);
    }
    return { start: Int32Array.from(primes.slice(0, 8), (prime) => fraction(Math.sqrt(prime))), rounds: Int32Array.from(primes, (prime) => fraction(Math.cbrt(prime))) };
  })();

  // Written for speed: up to a few million of these run while a player waits.
  const shaWords = new Int32Array(64);

  /** One block of SHA-256: the next state after 16 words. */
  function shaBlock(state, block) {
    const w = shaWords;
    const k = SHA_CONSTANTS.rounds;
    w.set(block);
    for (let i = 16; i < 64; i += 1) {
      const x = w[i - 15];
      const y = w[i - 2];
      w[i] = w[i - 16] + w[i - 7]
        + (((x >>> 7) | (x << 25)) ^ ((x >>> 18) | (x << 14)) ^ (x >>> 3))
        + (((y >>> 17) | (y << 15)) ^ ((y >>> 19) | (y << 13)) ^ (y >>> 10));
    }
    let a = state[0], b = state[1], c = state[2], d = state[3], e = state[4], f = state[5], g = state[6], h = state[7];
    for (let i = 0; i < 64; i += 1) {
      const first = (h + (((e >>> 6) | (e << 26)) ^ ((e >>> 11) | (e << 21)) ^ ((e >>> 25) | (e << 7))) + ((e & f) ^ (~e & g)) + k[i] + w[i]) | 0;
      const second = ((((a >>> 2) | (a << 30)) ^ ((a >>> 13) | (a << 19)) ^ ((a >>> 22) | (a << 10))) + ((a & b) ^ (a & c) ^ (b & c))) | 0;
      h = g; g = f; f = e; e = (d + first) | 0; d = c; c = b; b = a; a = (first + second) | 0;
    }
    return Int32Array.of(state[0] + a, state[1] + b, state[2] + c, state[3] + d, state[4] + e, state[5] + f, state[6] + g, state[7] + h);
  }

  /**
   * Hashes texts that share a beginning. The browser's own `crypto.subtle` is
   * missing on plain http and slow for many small texts.
   */
  function shaWithPrefix(prefix) {
    const pack = (text) => {
      const words = new Int32Array(16);
      for (let i = 0; i < text.length; i += 1) words[i >> 2] |= text.charCodeAt(i) << (24 - (i % 4) * 8);
      return words;
    };
    let state = SHA_CONSTANTS.start;
    let at = 0;
    for (; prefix.length - at >= 64; at += 64) state = shaBlock(state, pack(prefix.slice(at, at + 64)));
    const rest = prefix.slice(at);
    return (ending) => {
      const text = `${rest}${ending}\u0080`;
      const bits = (prefix.length + ending.length) * 8;
      let current = state;
      let block = pack(text.slice(0, 64));
      if (text.length > 56) {
        current = shaBlock(current, block);
        block = pack(text.slice(64));
      }
      block[15] = bits;
      return shaBlock(current, block);
    };
  }

  /** Finds the number the API asks for, in short pieces so that the page stays usable. */
  async function solveChallenge({ token, difficulty }, isStopped = () => false) {
    const hash = shaWithPrefix(`${token}:`);
    for (let number = 0; !isStopped();) {
      const end = Date.now() + 30;
      while (Date.now() < end) {
        // The difficulty never passes 32, so the first word is enough.
        if (Math.clz32(hash(String(number))[0]) >= difficulty) return { token, nonce: String(number) };
        number += 1;
      }
      await new Promise((resolve) => { window.setTimeout(resolve, 0); });
    }
    return null;
  }

  const CAPTCHA_SCRIPT = 'https://challenges.cloudflare.com/turnstile/v0/api.js?render=explicit';

  /**
   * Offers the check of another company, if the operator has set one up. Nothing
   * is loaded from there before the player agrees. Resolves with the answer.
   */
  function offerExternalCheck(form, challenge) {
    const box = document.createElement('div');
    box.className = 'callout';
    box.innerHTML = `<p>${escapeHtml(t('public.challenge.external_text'))}</p><button type="button" class="secondary">${escapeHtml(t('public.challenge.external_use'))}</button><div data-check></div>`;
    form.append(box);
    const button = $('button', box);
    const answer = new Promise((resolve) => {
      const fail = () => { feedback(form, t('public.challenge.external_failed')); box.remove(); };
      button.addEventListener('click', () => {
        button.hidden = true;
        feedback(form, t('public.challenge.external_open'));
        const show = () => {
          try {
            window.turnstile.render($('[data-check]', box), {
              sitekey: challenge.captcha.siteKey, action: challenge.form, language, callback: (captcha) => resolve({ captcha }), 'error-callback': fail
            });
          } catch (_) { fail(); }
        };
        if (window.turnstile) return show();
        const script = document.createElement('script');
        script.src = CAPTCHA_SCRIPT;
        script.addEventListener('load', show);
        script.addEventListener('error', fail);
        document.head.append(script);
      }, { once: true });
    });
    return { answer, remove: () => box.remove() };
  }

  async function answerChallenge(form, challenge) {
    feedback(form, t('public.challenge.working'));
    let done = false;
    const waiting = window.setTimeout(() => feedback(form, t('public.challenge.still')), 10000);
    const external = challenge.captcha ? offerExternalCheck(form, challenge) : null;
    try {
      return await Promise.race([solveChallenge(challenge, () => done), ...(external ? [external.answer] : [])]);
    } finally {
      done = true;
      window.clearTimeout(waiting);
      external?.remove();
    }
  }

  /** Posts a form, with a challenge if the API asks for one. */
  async function postForm(form, path, body) {
    let challenge;
    for (let round = 0; round < 3; round += 1) {
      try { return await api(path, { method: 'POST', body: jsonBody({ ...body, challenge }) }); }
      catch (error) {
        if (error.code !== 'challenge_required' || !error.challenge) throw error;
        challenge = await answerChallenge(form, error.challenge);
      }
    }
    throw new Error(t('public.challenge.failed'));
  }

  // --- Providers and terms --------------------------------------------------

  /** Sends the browser to a provider. It comes back to /oauth/callback. */
  async function openProvider(path, provider, next) {
    const { url } = await api(path, { method: 'POST', body: jsonBody({ provider, next }) });
    await visitDestination(url);
  }

  let signInOptions = null;
  /** What the operator has set up, read once and again after a failure. */
  function loadSignInOptions() {
    signInOptions ||= api('/api/auth/options').catch((error) => { signInOptions = null; throw error; });
    return signInOptions;
  }

  async function wireProviders(section) {
    const list = $('[data-provider-list]', section);
    let providers = [];
    // Without an answer the page works as if there were no providers.
    try { ({ providers } = await loadSignInOptions()); } catch (_) { return; }
    if (!providers.length) return;
    list.innerHTML = providers.map(({ id, label }) => `<button type="button" class="secondary wide" data-provider="${escapeHtml(id)}">${escapeHtml(t('public.provider.continue', { name: label }))}</button>`).join('');
    section.hidden = false;
    list.addEventListener('click', (event) => {
      const button = event.target.closest('[data-provider]');
      if (!button) return;
      withButtonLock(button, async () => {
        feedback(section, t('public.provider.opening', { name: providers.find(({ id }) => id === button.dataset.provider).label }));
        try { await openProvider('/api/auth/oauth/start', button.dataset.provider, $('#login-form')?.dataset.next || '/overview'); }
        catch (error) { feedback(section, error.message, true); }
      });
    });
  }

  /** Fills in the terms and age limit. `answer()` gives what the player ticked and saw. */
  function wireTerms(form) {
    let shown = null;
    const { accept_terms: accept, confirm_age: age } = form.elements;
    async function load() {
      const { terms } = await loadSignInOptions();
      shown = terms;
      $('[data-terms-draft]', form).hidden = !terms.draft;
      // These routes resolve operator overrides and deployment defaults alike.
      $('[data-terms-link]', form).href = '/terms';
      $('[data-privacy-link]', form).href = '/privacy-policy';
      $('[data-age-label]', form).textContent = t('public.terms.age', { age: terms.minimumAge });
    }
    load().catch(() => feedback(form, t('public.terms.unavailable'), true));
    return {
      /** False if the player has not seen the terms yet and must tick again. */
      async ready() {
        // Universe availability may have been loading since form validation.
        // Check the current choices before sending the registration request.
        if (shown) {
          const missing = [accept, age].find((box) => !box.checked);
          if (!missing) return true;
          fieldError(missing, t('shell.field.tick'));
          missing.focus();
          return false;
        }
        accept.checked = false;
        age.checked = false;
        try { await load(); } catch (_) { throw new Error(t('public.terms.unavailable')); }
        return false;
      },
      answer: () => ({ acceptTerms: accept.checked, confirmAge: age.checked, termsVersion: shown.version, minimumAge: shown.minimumAge }),
      /** The operator published new terms while the page was open. */
      async changed() {
        signInOptions = null;
        shown = null;
        await this.ready();
        throw new Error(t('public.terms.changed'));
      }
    };
  }

  /**
   * Goes to a page of the game. It is loading already while form and picture
   * fade, so the fade takes no time of its own.
   */
  function leaveFor(address) {
    const back = () => document.body.classList.remove('is-leaving');
    document.body.classList.add('is-leaving');
    // Shown again by the way back, or because the page does not come.
    window.addEventListener('pageshow', back, { once: true });
    window.setTimeout(back, 4000);
    window.location.assign(address);
  }

  /** Opens the game, or the privacy page if the account can do nothing else. */
  async function enterGame(next) {
    // The answer to a login does not say whether the account is restricted.
    const session = await captureApi('/api/auth/session');
    leaveFor(session.value?.restricted ? '/account/privacy' : next || '/overview');
  }

  /** Shows a wrong code at its field. */
  function codeRefused(form, input, error) {
    feedback(form, '');
    fieldError(input, error.message);
    input.focus();
    input.select();
  }

  const typedCode = (method, { code, backup }) => method === 'backup' ? backup.value : code.value.replaceAll(' ', '');

  // The browser handles the WebAuthn JSON conversion. Never put a challenge,
  // assertion or attestation in a form field, URL or browser storage.
  function supportsPasskeys(enrol = false) {
    const key = globalThis.PublicKeyCredential;
    const method = enrol ? 'create' : 'get';
    const parser = enrol ? 'parseCreationOptionsFromJSON' : 'parseRequestOptionsFromJSON';
    return Boolean(globalThis.isSecureContext && globalThis.navigator?.credentials?.[method]
      && key?.[parser] && key.prototype?.toJSON);
  }

  async function browserPasskey(options, enrol = false) {
    if (!supportsPasskeys(enrol)) throw new Error(t('public.passkey.device'));
    if (!options?.challengeId || !options?.publicKey) throw new Error(t('public.passkey.options'));
    const { challengeId, publicKey } = options;
    // Both gateways pin the RP to the exact configured site's hostname.
    // Never rewrite the server's RP ID to make an alternate host work.
    const rp = enrol ? publicKey.rp?.id : publicKey.rpId;
    if (rp && rp !== globalThis.location?.hostname) throw new Error(t('public.passkey.origin'));
    let parsed;
    const key = globalThis.PublicKeyCredential;
    try {
      parsed = enrol ? key.parseCreationOptionsFromJSON(publicKey) : key.parseRequestOptionsFromJSON(publicKey);
    } catch { throw new Error(t('public.passkey.options')); }

    let credential;
    try {
      credential = enrol
        ? await navigator.credentials.create({ publicKey: parsed })
        : await navigator.credentials.get({ publicKey: parsed });
    } catch (error) {
      // Only map known exception names. The browser's message can include
      // account or device details, and NotAllowedError has several causes.
      switch (error?.name) {
        case 'InvalidStateError':
          if (enrol) throw new Error(t('public.passkey.duplicate'));
          break;
        case 'SecurityError': throw new Error(t('public.passkey.blocked'));
        case 'NotAllowedError': throw new Error(t('public.passkey.not_allowed'));
        case 'NotSupportedError': throw new Error(t('public.passkey.device'));
        case 'AbortError':
        case 'TimeoutError': throw new Error(t('public.passkey.cancelled'));
        case 'TypeError':
        case 'EncodingError': throw new Error(t('public.passkey.options'));
      }
      throw new Error(t('public.passkey.failed'));
    }
    if (!credential) throw new Error(t('public.passkey.not_allowed'));
    try { return { challengeId, credential: credential.toJSON() }; }
    catch { throw new Error(t('public.passkey.failed')); }
  }

  // Share the submit lock with the code button. A user can still switch to
  // a backup code after cancelling the browser sheet.
  function wirePasskey(form, complete) {
    const button = $('[data-passkey]', form);
    let options;
    function offer(value) {
      options = value;
      button.hidden = !(options?.challengeId && options?.publicKey && supportsPasskeys());
    }
    button.addEventListener('click', () => {
      if (button.hidden) return;
      submitForm(form, t('public.login.progress'), async () => {
        const requested = options;
        const assertion = await browserPasskey(requested);
        if (!form.isConnected || requested !== options) return;
        offer(null);
        await complete('webauthn:' + jsonBody(assertion));
      });
    });
    return offer;
  }

  // A link only fills the field in a waiting tab. Confirmation is explicit in
  // both tabs, and neither credentials nor the link go into browser storage.
  const loginMailToken = (token) => typeof token === 'string' && /^[A-Za-z0-9_-]{43}$/.test(token);
  function loginMailChannel() {
    try { return new BroadcastChannel('universus.login.mail'); }
    catch (_) { return null; }
  }

  function wireMailLink(form) {
    if (!window.location.hash.startsWith('#email-login=')) return false;
    const token = new URLSearchParams(window.location.hash.slice(1)).get('email-login');
    window.history.replaceState(null, '', window.location.pathname + window.location.search);
    const panel = $('[data-mail-link]');
    const button = $('[data-transfer]', panel);
    const status = $('[data-transfer-status]', panel);
    form.hidden = true;
    panel.hidden = false;
    const channel = loginMailToken(token) && loginMailChannel();
    if (!channel) {
      button.hidden = true;
      status.textContent = t('public.login.mail_manual');
      return true;
    }
    button.addEventListener('click', () => {
      button.disabled = true;
      status.textContent = t('public.login.mail_manual');
      channel.postMessage({ token });
      channel.close();
    });
    button.focus();
    return true;
  }

  function wireLogin(form) {
    if (form.elements.mailCode && wireMailLink(form)) return;
    const steps = Object.fromEntries($$('[data-step]', form).map((node) => [node.dataset.step, node]));
    const methods = Object.fromEntries($$('[data-method]', form).map((node) => [node.dataset.method, node]));
    const { email, password, code, backup, mailCode } = form.elements;
    const send = $('[data-mail-send]', form);
    let channel;
    let hasApp = true;
    let hasMail = false;
    const switcher = $('[data-switch-method]', form);
    let method = null;
    const offer = wirePasskey(form, (assertion) => login(assertion));

    // Fields that are not shown are disabled: not checked and not filled in.
    function show(next) {
      method = next;
      if (!next) {
        offer(null);
        hasMail = false;
      }
      channel?.close();
      channel = null;
      send.hidden = !hasMail;
      switcher.hidden = !hasApp;
      if (mailCode) {
        methods.mail.hidden = next !== 'mail';
        mailCode.disabled = next !== 'mail';
        mailCode.value = '';
        fieldError(mailCode, '');
        if (next === 'mail') {
          channel = loginMailChannel();
          channel?.addEventListener('message', ({ data }) => {
            if (method !== 'mail' || mailCode.value || !loginMailToken(data?.token)) return;
            mailCode.value = data.token;
            feedback(form, t('public.login.mail_ready'));
            mailCode.focus();
          });
        }
      }
      steps.password.hidden = next !== null;
      steps.code.hidden = next === null;
      methods.authenticator.hidden = next !== 'authenticator';
      methods.backup.hidden = next !== 'backup';
      code.disabled = next !== 'authenticator';
      backup.disabled = next !== 'backup';
      switcher.textContent = next === 'authenticator' ? t('public.login.use_backup') : t('public.login.use_authenticator');
      feedback(form, '');
      [code, backup].forEach((input) => { input.value = ''; fieldError(input, ''); });
      ({ authenticator: code, backup, mail: mailCode }[next] || password).focus();
    }
    switcher.addEventListener('click', () => show(method === 'backup' ? 'authenticator' : 'backup'));
    $('[data-back]', form).addEventListener('click', () => { password.value = ''; show(null); });

    send.addEventListener('click', () => {
      if (method && hasMail) submitForm(form, t('public.email.progress'), () => login('email:send'));
    });

    async function login(assertion) {
      const body = { email: email.value, password: password.value };
      if (method) body.code = assertion || (method === 'mail' ? 'email:' + mailCode.value.trim().replaceAll(' ', '') : typedCode(method, form.elements));
      if (!assertion && method === 'mail' && !/^\d{8}$/.test(body.code.slice(6)) && !loginMailToken(body.code.slice(6))) return codeRefused(form, mailCode, { message: t('public.login.mail_hint') });
      let signedIn;
      try {
        signedIn = await postForm(form, '/api/auth/login', body);
      } catch (error) {
        if (error.code === 'password_change_required') {
          channel?.close();
          return passwordChangeNotice(form);
        }
        if (error.code === 'second_factor_required') {
          const data = error.answer?.data;
          offer(data?.passkey);
          hasMail = data?.emailLogin === true;
          hasApp = !hasMail || data.enrolledApp !== false;
          show(hasApp ? 'authenticator' : 'mail');
          if (!hasApp) send.focus();
          return;
        }
        if (error.code === 'email_login_sent' && hasMail) {
          show('mail');
          return feedback(form, t('public.login.mail_sent'));
        }
        if (error.code === 'account_banned' && error.answer.appealToken) return showAppeal(form, error.answer);
        if (error.code === 'second_factor_invalid') {
          if (assertion?.startsWith('webauthn:')) throw new Error(t('public.passkey.rejected'));
          return codeRefused(form, method === 'mail' ? mailCode : method === 'backup' ? backup : code, error);
        }
        if (error.status === 401) {
          if (method) show(null);
          password.focus();
          throw new Error(t('public.login.wrong'));
        }
        throw error;
      }
      channel?.close();
      feedback(form, t('public.login.done'));
      const next = form.dataset.next;
      const lobby = ['/lobby', '/lobby?auto=1'].includes(signedIn?.next);
      await enterGame(lobby && (!next || next === '/' || next === '/overview') ? signedIn.next : next);
    }
    form.addEventListener('submit', (event) => {
      event.preventDefault();
      if (validateForm(form)) submitForm(form, t('public.login.progress'), () => login());
    });
  }

  // Match the explicit public projection on /api/universe. Unknown keys never
  // become labels or content, even during a rolling upgrade.
  function registrationRules(item, showDescription = true, embedded = false) {
    const rules = item.rules || {};
    const label = key => key === 'created' ? t('public.intro.created') : t(`public.rules.${key}`);
    const number = new Intl.NumberFormat(language, { maximumFractionDigits: 6 });
    const row = (key, value) => `<div><dt>${escapeHtml(label(key))}</dt><dd>${escapeHtml(value)}</dd></div>`;
    function amount(key, value, unit) {
      if (typeof value === 'boolean') return label(value ? 'enabled' : 'disabled');
      if (key === 'targets' && !value) return label('unlimited');
      if (unit === 'h' && !value) return label('instant');
      const n = number.format(unit === 'fraction' ? value * 100 : value);
      if (unit === 'x') return n + '×';
      if (unit === 'fraction' || unit === 'percent') return n + '%';
      const time = { h: 'hours', s: 'seconds', min: 'minutes' }[unit];
      return n + (time ? ' ' + label(time) : unit === 'km' ? ' km' : '');
    }
    const fields = [
      ['economy'],
      ['gameplay.overall_multiplier', 'overall_multiplier', 'x'],
      ['gameplay.overall_production', 'overall_production'],
      ['gameplay.overall_construction', 'overall_construction'],
      ['gameplay.overall_research', 'overall_research'],
      ['gameplay.overall_fleet', 'overall_fleet'],
      ['resources.production_multiplier', 'production', 'x'],
      ['resources.metal_multiplier', 'metal', 'x'],
      ['resources.crystal_multiplier', 'crystal', 'x'],
      ['resources.deuterium_multiplier', 'deuterium', 'x'],
      ['resources.starting_metal', 'start_metal'],
      ['resources.starting_crystal', 'start_crystal'],
      ['resources.starting_deuterium', 'start_deuterium'],
      ['buildings.time_multiplier', 'build_time', 'x'],
      ['buildings.cost_multiplier', 'build_cost', 'x'],
      ['research.time_multiplier', 'research_time', 'x'],
      ['research.cost_multiplier', 'research_cost', 'x'],
      ['buildings.max_queue_size', 'queue'],
      ['buildings.demolition_enabled', 'demolition'],
      ['ships.max_units_per_order', 'units'],
      ['ships.max_waiting_orders', 'orders'],
      ['space'],
      ['universe.max_galaxies', 'galaxies'],
      ['universe.max_systems', 'systems'],
      ['universe.max_planets', 'slots'],
      ['fleet.speed_multiplier', 'flight', 'x'],
      ['fleet.ship_speed_multiplier', 'ship_speed', 'x'],
      ['fleet.fuel_consumption_multiplier', 'fuel', 'x'],
      ['fleet.cargo_multiplier', 'hold', 'x'],
      ['fleet.max_active_per_planet', 'active'],
      ['fleet.espionage_launches_per_minute', 'spies'],
      ['fleet.espionage_launches_per_target', 'targets'],
      ['expeditions'],
      ['fleet.expedition_max_dark_matter', 'find_dm'],
      ['fleet.expedition_max_ships', 'find_ships'],
      ['fleet.expedition_hourly_bonus', 'find_hours', 'percent'],
      ['fleet.expedition_max_metal', 'find'],
      ['fleet.expedition_max_crystal', 'find_crystal'],
      ['fleet.expedition_max_deuterium', 'find_deuterium'],
      ['fleet.expedition_pirate_percent', 'pirate_size', 'percent'],
      ['fleet.expedition_alien_percent', 'alien_size', 'percent'],
      ['combat'],
      ['combat.noob_protection_enabled', 'protection'],
      ['combat.noob_protection_points', 'threshold'],
      ['combat.noob_protection_multiplier', 'ratio', 'x'],
      ['combat.max_battle_rounds', 'rounds'],
      ['combat.rapid_fire_enabled', 'rapid'],
      ['combat.damage_multiplier', 'damage', 'x'],
      ['combat.shield_absorption', 'shields', 'x'],
      ['combat.armor_reduction', 'hull', 'x'],
      ['combat.debris_field_percentage', 'debris', 'fraction'],
      ['combat.loot_percentage', 'loot', 'fraction'],
      ['defense.rebuild_chance', 'repair', 'fraction'],
      ['missiles.range_per_drive_level', 'range'],
      ['missiles.range_reduction', 'reduction'],
      ['missiles.flight_base_seconds', 'base_flight', 's'],
      ['missiles.flight_seconds_per_system', 'per_system', 's'],
      ['joint'],
      ['fleet.acs_enabled', 'acs'],
      ['fleet.acs_attack_enabled', 'attack'],
      ['fleet.acs_defend_enabled', 'defend'],
      ['fleet.acs_pacts_enabled', 'pacts'],
      ['fleet.acs_max_hold_seconds', 'stay', 's'],
      ['fleet.acs_max_holding_fleets', 'guards'],
      ['fleet.acs_max_invitations', 'invites'],
      ['fleet.acs_max_participants', 'participants'],
      ['fleet.acs_max_delay_percent', 'delay', 'percent'],
      ['fleet.depot_deuterium_per_hour', 'depot'],
      ['moon'],
      ['moon.chance_cap_percent', 'chance', 'percent'],
      ['moon.chance_unit', 'unit'],
      ['moon.min_diameter', 'minimum', 'km'],
      ['moon.max_diameter', 'maximum', 'km'],
      ['moon.base_diameter', 'diameter', 'km'],
      ['moon.diameter_per_percent', 'growth', 'km'],
      ['moon.diameter_jitter', 'variation', 'km'],
      ['moon.base_fields', 'fields'],
      ['moon.fields_per_lunar_base', 'fields_level'],
      ['moon.max_lunar_base', 'base'],
      ['moon.scan_cost_deuterium', 'scancost'],
      ['moon.scan_cooldown_seconds', 'scanwait', 's'],
      ['moon.daily_scan_limit', 'scans'],
      ['moon.jump_gate_cooldown_seconds', 'jump', 's'],
      ['moon.destroy_factor', 'destroy', 'x'],
      ['moon.deathstar_loss_factor', 'loss', 'x'],
      ['moon.destroy_launch_pause_seconds', 'pause', 's'],
      ['fleet.min_destroy_flight_seconds', 'destroy_time', 's'],
      ['access'],
      ['access.chat_min_age_hours', 'chat', 'h'],
      ['access.trade_min_age_hours', 'trade', 'h'],
      ['access.attack_min_age_hours', 'attacks', 'h'],
      ['vacation.enabled', 'vacation'],
      ['vacation.attack_window_minutes', 'window', 'min'],
      ['vacation.max_pending_minutes', 'pending', 'min'],
    ];
    if (item.ruleChanges) {
      const extra = [
        ['gameplay.achievement_points_multiplier', 'event_points', 'x'],
        ['alliance.creation_cost', 'event_alliance_cost'],
        ['alliance.max_members', 'event_members'],
        ['alliance.treasury_daily_deposit', 'event_deposit'],
        ['alliance.treasury_daily_withdrawal', 'event_withdrawal'],
        ['marketplace.fee_percent', 'event_fee', 'percent'],
        ['marketplace.listing_duration_hours', 'event_duration', 'h'],
        ['marketplace.max_ratio_factor', 'event_ratio', 'x'],
        ['marketplace.max_open_listings', 'event_open'],
        ['marketplace.listings_per_hour', 'event_listings']
      ];
      const changes = [];
      for (const [parameter, key, unit] of [...fields, ...extra]) {
        const pair = item.ruleChanges[parameter];
        if (!key || !Array.isArray(pair)) continue;
        const pretty = value => {
          if (value == null) return '';
          if (value === 'true' || value === 'false') return amount(key, value === 'true', unit);
          return Number.isFinite(Number(value)) ? amount(key, Number(value), unit) : '';
        };
        const before = pretty(pair[0]), during = pretty(pair[1]);
        if (during) changes.push(row(key, before && before !== during ? before + ' → ' + during : during));
      }
      return changes.length ? `<details class="event-changes"${changes.length <= 3 ? ' open' : ''}><summary>${escapeHtml(label('event_effects'))} (${changes.length})</summary><dl>${changes.join('')}</dl></details>` : '';
    }
    const conditions = [item.invitationOnly && label('invitation'), item.approvalRequired && label('approval')].filter(Boolean).join(' · ');
    const entry = [
      row('players', number.format(item.playerCount)),
      row('speed', amount('speed', item.speed, 'x')),
      Number.isFinite(item.fleetFactor) && row('local_fleet', amount('local_fleet', item.fleetFactor, 'x')),
      row('conditions', item.registrationOpen === false ? t('public.intro.closed') : conditions || label('open')),
      item.playHours && row('play_hours', item.playHours.timeZone + ' · ' + item.playHours.windows.map(slot => {
        const weekday = new Intl.DateTimeFormat(language, { weekday: 'short', timeZone: 'UTC' });
        return slot.days.map(day => weekday.format(Date.UTC(2024, 0, day))).join(', ') + ' ' + slot.start + '–' + slot.end;
      }).join(' · ')),
      item.playHours && row('progression', label(item.playHours.pauseGameplay ? 'paused' : 'running')),
      item.nextOpenAt && row('next_open', formatDateTime(item.nextOpenAt * 1000)),
      item.launchAt && row('launch', formatDateTime(item.launchAt * 1000)),
      item.launchAt == null && item.createdAt && row('created', formatDateTime(item.createdAt * 1000)),
      item.paidBoosts && row('payments', t(`shell.boosts_${item.paidBoosts}`))
    ].filter(Boolean);
    let group;
    const groups = [];
    for (const [parameter, key, unit] of fields) {
      if (!key) {
        group = { title: label(parameter), rows: [] };
        groups.push(group);
        continue;
      }
      const value = rules[parameter];
      if (typeof value !== 'boolean' && !Number.isFinite(value)) continue;
      group.rows.push(row(key, amount(key, value, unit)));
    }
    const weights = rules['fleet.expedition_outcomes'];
    if (weights) {
      const chances = ['metal','crystal','deuterium','darkMatter','nothing','shipLoss','pirates','aliens','ships','blackHole'];
      const rows = chances.filter(key => Number.isFinite(weights[key])).map(key => row('odds_' + key, number.format(weights[key]) + '%'));
      if (rows.length) groups.push({ title: label('odds'), rows });
    }
    const schedule = rules['gameplay.multiplier_schedule'];
    if (Array.isArray(schedule)) {
      const axes = ['days','economy','military','research','total'];
      const rows = [];
      for (const [parameter, key, unit] of fields) {
        if (unit !== 'x') continue;
        for (const step of schedule.filter(s => s?.key === parameter && axes.includes(s.by) && Number.isFinite(s.at) && Number.isFinite(s.value)).sort((a,b) => a.at - b.at)) {
          rows.push(row(key, label('axis_' + step.by) + ' ≥ ' + number.format(step.at) + ' → ' + number.format(step.value) + '×'));
        }
      }
      if (rows.length) groups.push({title: label('tiers'), rows});
    }
    const heading = embedded ? '' : `<summary>${escapeHtml(label('title'))} · <bdi>${escapeHtml(item.name)}</bdi></summary>`;
    return `${heading}
      ${showDescription && item.description ? `<p class="world-description" dir="auto">${escapeHtml(item.description)}</p>` : ''}
      <dl>${entry.join('')}</dl><p class="field-hint">${escapeHtml(label('note'))}</p>
      ${groups.filter(section => section.rows.length).map(section => `<details><summary>${escapeHtml(section.title)}</summary><dl>${section.rows.join('')}</dl></details>`).join('')}`;
  }

  // Use only the same public projection that registration offers. A launch
  // can be scheduled in the future, and older worlds may have no launch date.
  function latestUniverse(items) {
    const start = world => world.launchAt ?? world.createdAt ?? 0;
    return items.filter(world => world && Number.isSafeInteger(world.id) && world.id > 0
      && typeof world.name === 'string' && ['online', 'maintenance'].includes(world.state))
      .sort((a, b) => start(b) - start(a) || b.id - a.id)[0];
  }

  function universeSpotlight(item) {
    const label = key => escapeHtml(t(`public.rules.${key}`));
    const status = !item.registrationOpen ? t('public.intro.closed')
      : item.launchPending ? t('public.register.reserve') : t('public.rules.open');
    const entry = [item.invitationOnly && label('invitation'), item.approvalRequired && label('approval')].filter(Boolean);
    const start = item.launchAt ?? item.createdAt;
    const date = Number.isFinite(start) && Number.isFinite(new Date(start * 1000).getTime())
      ? new Intl.DateTimeFormat(language, { dateStyle: 'medium', timeStyle: 'short' }).format(new Date(start * 1000)) : '';
    const number = new Intl.NumberFormat(language, { maximumFractionDigits: 6 });
    const rules = item.rules || {};
    const stats = [
      ['speed', item.speed], ['local_fleet', item.fleetFactor],
      ['overall_multiplier', rules['gameplay.overall_multiplier']],
      ['production', rules['resources.production_multiplier']], ['ship_speed', rules['fleet.ship_speed_multiplier']],
      ['build_time', rules['buildings.time_multiplier']], ['research_time', rules['research.time_multiplier']]
    ].filter(([, value]) => Number.isFinite(value));
    return `<header class="intro-world">
      <div><p class="intro-kicker">${escapeHtml(item.launchPending ? t('public.intro.upcoming') : t('public.intro.latest'))}</p><h2 id="latest-title"><bdi>${escapeHtml(item.name)}</bdi></h2></div>
      ${item.description ? `<p class="world-description" dir="auto">${escapeHtml(item.description)}</p>` : ''}
      <dl><div><dt>${label('players')}</dt><dd>${escapeHtml(number.format(item.playerCount))}</dd></div>
        ${date ? `<div><dt>${item.launchAt == null ? escapeHtml(t('public.intro.created')) : label('launch')}</dt><dd>${escapeHtml(date)}</dd></div>` : ''}
        ${item.nextOpenAt && !item.launchPending ? `<div><dt>${label('next_open')}</dt><dd>${escapeHtml(formatDateTime(item.nextOpenAt * 1000))}</dd></div>` : ''}
      </dl></header>
      <dl class="intro-rates">${stats.map(([key, value]) => `<div><dt>${label(key)}</dt><dd>${escapeHtml(number.format(value))}×</dd></div>`).join('')}</dl>
      <div class="intro-entry">
        ${item.registrationOpen ? `<a href="/register?universe=${item.id}">${escapeHtml(status)} <span aria-hidden="true">↗</span></a>` : `<span>${escapeHtml(status)}</span>`}
        ${entry.length ? `<span>${entry.join(' · ')}</span>` : ''}
      </div>
      <details class="signup-rules">${registrationRules(item, false)}</details>`;
  }

  async function showLatestUniverse(card) {
    const result = await captureApi('/api/universe', { fresh: true });
    if (!result.ok || !Array.isArray(result.value)) return;
    const scheduled = result.value.filter(item => item?.state === 'online' && item.launchPending
      && Number.isFinite(item.launchAt) && Number.isSafeInteger(item.id) && item.id > 0 && typeof item.name === 'string')
      .sort((a, b) => a.launchAt - b.launchAt || a.id - b.id);
    const world = latestUniverse(result.value.filter(item => !item?.launchPending)) || scheduled.shift();
    if (!world) {
      card.hidden = true;
      if (card._spotlight) { card.innerHTML = ''; delete card._spotlight; }
      return;
    }
    const notices = scheduled.map(item => `<article>
      <div><strong dir="auto">${escapeHtml(item.name)}</strong>
        <time>${escapeHtml(formatDateTime(item.launchAt * 1000))}</time></div>
      ${item.registrationOpen ? `<a href="/register?universe=${item.id}">${escapeHtml(t('public.register.reserve'))} ↗</a>` : `<span>${escapeHtml(t('public.intro.closed'))}</span>`}
      <details class="signup-rules">${registrationRules(item)}</details>
    </article>`).join('');
    const markup = universeSpotlight(world) + (notices ? `<section class="intro-launches"><h3>${escapeHtml(t('public.intro.upcoming'))}</h3>${notices}</section>` : '');
    if (card._spotlight !== markup) {
      card.innerHTML = markup;
      card._spotlight = markup;
    }
    card.hidden = false;
  }

  function wireRegister(form) {
    const { username, email, password, universe } = form.elements;
    const field = $('[data-universe]', form);
    const invite = form.elements.invitation;
    const link = window.location && new URL(window.location.href);
    const invited = link?.searchParams.get('universe');
    let token = new URLSearchParams(link?.hash.slice(1)).get('invite');
    if (token) window.history.replaceState(window.history.state, '', link.pathname + link.search);
    let offers = [];
    const selected = () => offers.find(item => String(item.id) === universe.value);
    function showOffer() {
      const item = selected();
      if (!item) return;
      field.hidden = universe.options.length === 1 && item.showSelectorWhenSingle === false;
      const details = $('[data-world-rules]', form);
      const title = `${escapeHtml(t('public.rules.title'))} · <bdi>${escapeHtml(item.name)}</bdi>`;
      details.innerHTML = title;
      details.onclick = () => {
        const dialog = document.createElement('dialog');
        dialog.className = 'world-rules-dialog';
        dialog.setAttribute('aria-labelledby', 'world-rules-title');
        dialog.innerHTML = `<div class="dialog-heading">
          <h2 id="world-rules-title">${title}</h2>
          <button type="button" class="secondary" data-close autofocus>${escapeHtml(t('shell.close'))}</button>
        </div><div class="signup-rules" tabindex="0" role="region" aria-labelledby="world-rules-title">${registrationRules(item, true, true)}</div>`;
        document.body.append(dialog);
        dialog.addEventListener('close', () => { dialog.remove(); details.focus({ preventScroll: true }); }, { once: true });
        openDialog(dialog);
      };
      details.hidden = false;
      const notice = $('[data-signup-announcement]', form);
      const season = item.season;
      notice.textContent = [item.signupAnnouncement, item.paidBoosts && t(`shell.boosts_${item.paidBoosts}`),
        season && [season.name, season.description, season.price ? t('shell.pass', { amount: formatNumber(season.price) }) : t('shell.free'),
          formatDateTime(season.startsAtUnix * 1000) + ' – ' + formatDateTime(season.endsAtUnix * 1000)].filter(Boolean).join(' · ')
      ].filter(Boolean).join(' · ');
      notice.hidden = !notice.textContent;
      const approval = $('[data-approval]', form);
      approval.hidden = !item.approvalRequired;
      approval.textContent = item.approvalRequired ? t('public.register.review') : '';
      $('button[type="submit"]', form).textContent = item.approvalRequired ? t('public.register.request')
        : t(item.launchPending ? 'public.register.reserve' : 'public.register.submit');
      if (!invite) return;
      invite.disabled = !item.invitationOnly;
      invite.required = !!item.invitationOnly;
      invite.closest('.field').hidden = invite.disabled;
      if (token && String(item.id) === invited && item.invitationOnly) {
        invite.value = token;
        token = null;
      }
      const pending = $('[data-launch]', form);
      pending.hidden = !item.launchPending && !item.nextOpenAt;
      pending.textContent = item.launchPending ? launchText(item.launchAt)
        : item.nextOpenAt ? t('shell.hours.next', { time: formatDateTime(item.nextOpenAt * 1000) }) : '';
    }
    const launchText = at => t('public.register.launch', { date: new Date(Number(at) * 1000).toLocaleString(language, { dateStyle: 'medium', timeStyle: 'long' }) });
    universe.addEventListener?.('change', () => { if (invite) invite.value = ''; showOffer(); });
    // After signing in at a provider there is no password to choose.
    const withProvider = 'withProvider' in form.dataset;
    const terms = wireTerms(form);
    const restart = () => showResult(form, t('shell.error.sign_in_expired'), signInLink());

    async function fillFromProvider() {
      const answer = await captureApi('/api/auth/oauth/pending');
      if (!answer.ok) return answer.code === 'sign_in_expired' ? restart() : feedback(form, answer.error, true);
      const { label, suggestedName, email: address } = answer.value;
      username.value ||= suggestedName || '';
      email.value ||= address || '';
      $('[data-provider-lead]').textContent = t('public.provider.register_lead_name', { name: label });
    }
    if (withProvider) fillFromProvider();

    /**
     * Offers universes accepting players or reservations. Returns
     * false if there is none. Without an answer the API chooses.
     */
    async function offerUniverses() {
      const answer = await captureApi('/api/universe');
      if (!answer.ok || !Array.isArray(answer.value)) return true;
      const open = answer.value.filter((item) => item.registrationOpen);
      if (!open.length) {
        const held = answer.value.find((item) => item.state === 'maintenance');
        const notice = localText(held?.maintenanceNotice);
        const notices = answer.value.filter(item => item.signupAnnouncement)
          .map(item => answer.value.length === 1 ? item.signupAnnouncement : `${item.name} — ${item.signupAnnouncement}`);
        showResult(form, [t(held ? 'public.register.maintenance' : 'public.register.closed'), notice, ...notices].filter(Boolean).join(' '), signInLink());
        return false;
      }
      offers = open;
      const chosen = invited || universe.value;
      universe.innerHTML = open.map((item) => `<option value="${escapeHtml(item.id)}">${escapeHtml(t('public.register.universe_option', { name: item.name, speed: numeric(item.speed), count: numeric(item.playerCount) }))}</option>`).join('');
      if (open.some((item) => String(item.id) === chosen)) universe.value = chosen;
      showOffer();
      return true;
    }
    const offered = offerUniverses();

    /** Shows why a universe took nobody in, and stops offering it. */
    function universeRefused(code) {
      universe.selectedOptions[0]?.remove();
      if (code === 'no_universe_open' || !universe.options.length) {
        return showResult(form, t(code === 'universe_maintenance' ? 'public.register.maintenance' : 'public.register.closed'), signInLink());
      }
      // Also with one left: the player chose another.
      if (invite) invite.value = '';
      showOffer();
      const reasons = { universe_maintenance: 'public.register.universe_maintenance', universe_full: 'public.register.universe_full' };
      throw new Error(t(reasons[code] || 'public.register.universe_closed'));
    }
    const UNIVERSE_CODES = ['no_universe_open', 'registration_closed', 'universe_full', 'universe_maintenance', 'universe_unknown'];

    form.addEventListener('submit', (event) => {
      event.preventDefault();
      if (!validateForm(form) || !(withProvider || checkNewPassword(form))) return;
      submitForm(form, t('public.register.progress'), async () => {
        if (!await offered) return;
        if (!await terms.ready()) return feedback(form, '');
        const body = { username: username.value, email: email.value, language, ...terms.answer() };
        if (!withProvider) body.password = password.value;
        if (universe.value) body.universeId = Number(universe.value);
        if (selected()?.invitationOnly) body.invitationToken = invite.value.trim();
        try {
          const created = await postForm(form, withProvider ? '/api/auth/oauth/register' : '/api/auth/register', body);
          if (created?.approvalPending) return showResult(form, t('public.register.requested'), signInLink());
          if (created?.registered && created.nextOpenAt) return showResult(form, t('public.register.scheduled') + ' ' + t('shell.hours.next', { time: formatDateTime(created.nextOpenAt * 1000) }), signInLink());
          if (created?.preregistered) return showResult(form, t('public.register.reserved') + ' ' + launchText(created.launchAt), signInLink());
        } catch (error) {
          if (error.code === 'invitation_invalid') throw new Error(t('public.register.invite_invalid'));
          if (error.code === 'terms_changed') return terms.changed();
          if (error.code === 'sign_in_expired') return restart();
          if (error.code === 'account_exists') throw new Error(t('public.register.taken'));
          if (UNIVERSE_CODES.includes(error.code)) return universeRefused(error.code);
          throw error;
        }
        feedback(form, t('public.register.done'));
        leaveFor('/overview');
      });
    });
  }

  function wireForgot(form) {
    form.addEventListener('submit', (event) => {
      event.preventDefault();
      if (!validateForm(form)) return;
      submitForm(form, t('public.forgot.progress'), async () => {
        await postForm(form, '/api/auth/password/forgot', { email: form.elements.email.value });
        showResult(form, t('public.forgot.done'));
      });
    });
  }

  function wireReset(form) {
    const token = takeLinkToken();
    if (!token) return showResult(form, t('public.link.incomplete'));
    form.addEventListener('submit', (event) => {
      event.preventDefault();
      if (!validateForm(form) || !checkNewPassword(form)) return;
      submitForm(form, t('public.reset.progress'), async () => {
        await api('/api/auth/password/reset', { method: 'POST', body: jsonBody({ token, password: form.elements.password.value }) });
        showResult(form, t('public.reset.done'), signInLink());
      });
    });
  }

  function wireEmailLink(form) {
    const token = takeLinkToken();
    const { action } = form.dataset;
    const done = {
      verify: () => showResult(form, t('public.email.verified'), { href: '/overview', label: t('public.email.play') }),
      confirm: () => showResult(form, t('public.email.confirmed'), signInLink()),
      undo: () => showResult(form, t('public.email.undone'), { href: '/forgot-password', label: t('public.email.new_password') })
    }[action];
    if (!token) {
      $('button[type="submit"]', form).hidden = true;
      feedback(form, t('public.link.incomplete'), true);
    }
    form.addEventListener('submit', (event) => {
      event.preventDefault();
      submitForm(form, t('public.email.progress'), async () => {
        await api(`/api/auth/email/${action}`, { method: 'POST', body: jsonBody({ token }) });
        done();
      });
    });
    const resend = $('[data-resend]', form);
    resend?.addEventListener('click', () => withButtonLock(resend, async () => {
      feedback(form, t('public.email.progress'));
      try {
        await api('/api/auth/email/verification', { method: 'POST' });
        feedback(form, t('public.email.resent'));
      } catch (error) {
        feedback(form, error.status === 401 ? t('public.email.resend_sign_in') : error.message, true);
      }
    }));
  }

  /** The code after signing in at a provider. */
  function wireProviderCode(form) {
    const { code, backup } = form.elements;
    const switcher = $('[data-switch-method]', form);
    let method;
    function show(next) {
      method = next;
      $$('[data-method]', form).forEach((node) => { node.hidden = node.dataset.method !== next; });
      code.disabled = next !== 'authenticator';
      backup.disabled = next !== 'backup';
      switcher.textContent = next === 'backup' ? t('public.login.use_authenticator') : t('public.login.use_backup');
      (next === 'backup' ? backup : code).focus();
    }
    switcher.addEventListener('click', () => show(method === 'backup' ? 'authenticator' : 'backup'));
    show('authenticator');
    const endpoint = '/api/auth/oauth/second-factor';
    const offer = wirePasskey(form, submit);
    // The provider already checked the first factor. An empty code requests
    // the same optional challenge as the password step and spends no attempt.
    if (supportsPasskeys()) {
      api(endpoint, { method: 'POST', body: jsonBody({ code: '' }) }).catch((error) => {
        if (error.code === 'password_change_required') return passwordChangeNotice(form);
        if (error.code === 'second_factor_required') offer(error.answer?.data?.passkey);
      });
    }
    async function submit(assertion) {
      try {
        const { next } = await api(endpoint, { method: 'POST', body: jsonBody({ code: assertion || typedCode(method, form.elements) }) });
        feedback(form, t('public.login.done'));
        await enterGame(next === '/' ? '' : next);
      } catch (error) {
        if (error.code === 'password_change_required') return passwordChangeNotice(form);
        if (error.code === 'second_factor_invalid') {
          if (assertion) throw new Error(t('public.passkey.rejected'));
          return codeRefused(form, method === 'backup' ? backup : code, error);
        }
        if (error.code === 'sign_in_expired') return showResult(form, error.message, signInLink());
        throw error;
      }
    }
    form.addEventListener('submit', (event) => {
      event.preventDefault();
      if (validateForm(form)) submitForm(form, t('public.login.progress'), () => submit());
    });
  }

  /** What an account has to do before it can go on playing. */
  async function wireConditions(form) {
    const lead = $('[data-conditions-lead]');
    const verification = $('[data-verification]');
    const { next } = form.dataset;
    $('[data-leave]').addEventListener('click', logOut);
    verification.addEventListener('submit', (event) => {
      event.preventDefault();
      submitForm(verification, t('public.email.progress'), async () => {
        await api('/api/auth/email/verification', { method: 'POST' });
        feedback(verification, t('public.email.resent'));
      });
    });
    releaseForm(verification);

    async function show() {
      const answer = await captureApi('/api/auth/conditions');
      if (!answer.ok) {
        lead.textContent = answer.code === 'session_over' ? t('public.conditions.sign_in') : answer.error;
        return;
      }
      const { termsRequired, verificationRequired } = answer.value;
      if (!termsRequired && !verificationRequired) return leaveFor(next);
      form.hidden = !termsRequired;
      verification.hidden = termsRequired;
      lead.textContent = t(termsRequired ? 'public.conditions.terms_lead' : 'public.conditions.verify_lead');
    }
    const terms = wireTerms(form);
    form.addEventListener('submit', (event) => {
      event.preventDefault();
      if (!validateForm(form)) return;
      submitForm(form, t('public.email.progress'), async () => {
        if (!await terms.ready()) return feedback(form, '');
        try { await api('/api/auth/terms', { method: 'POST', body: jsonBody(terms.answer()) }); }
        catch (error) {
          if (error.code === 'terms_changed') return terms.changed();
          throw error;
        }
        feedback(form, t('public.conditions.done'));
        await show();
      });
    });
    await show();
  }

  const AUTH_FORMS = { login: wireLogin, register: wireRegister, forgot: wireForgot, reset: wireReset, email: wireEmailLink, 'provider-code': wireProviderCode, conditions: wireConditions };

  function wireAuthentication() {
    $$('[data-auth-form]').forEach((form) => {
      if (form.elements.password_confirm) wirePasswordHints(form);
      form.addEventListener('input', (event) => { if (event.target.id) fieldError(event.target, ''); });
      AUTH_FORMS[form.dataset.authForm](form);
      releaseForm(form);
    });
    $$('[data-still-loading]').forEach((node) => node.remove());
    $$('[data-providers]').forEach(wireProviders);
    $$('[data-newest-universe]').forEach(card => {
      showLatestUniverse(card);
      const timer = setInterval(() => {
        if (!card.isConnected) return clearInterval(timer);
        if (!document.hidden && !card.matches(':focus-within') && !card.querySelector('details[open]')) showLatestUniverse(card);
      }, 60000);
    });
  }

