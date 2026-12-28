  // --- What is different on the admin site ----------------------------------
  // These replace functions of `core.js`, which knows the player site.

  const UNIVERSE_SHUT = {};
  function openConditions() { /* Terms and verification concern players. */ }
  /** The server decides what to show next: sign-in, a missing step or a refusal. */
  function sessionEnded() { leaveSession(window.location.pathname); }

  /** Permissions of the person, to leave out what the API would refuse anyway. */
  const permissions = new Set(meta('permissions').split(' ').filter(Boolean));
  const can = (permission) => permissions.has('*') || permissions.has(permission);

  /** The API refuses because a step before the admin session is missing. */
  const STEP_CODES = new Set(['admin_session_required', 'admin_session_expired', 'second_factor_required',
    'second_factor_enrolment_required', 'activation_code_required', 'address_not_allowed']);

  let staffLinkGeneration = 0;
  function showStaffUpdate(updating) {
    const status = $('.admin-updating');
    if (!status || signedOut) return;
    status.hidden = !updating;
    if (updating) document.documentElement.dataset.live = 'updating';
    else if (document.documentElement.dataset.live === 'updating') {
      document.documentElement.dataset.live = staffSocket?.readyState === 1 ? 'connected' : 'offline';
    }
  }
  document.addEventListener('universus:updating', () => showStaffUpdate(true));

  /**
   * Whether the secret address still is the one of this page. If not, the page
   * is emptied: what it shows belongs to a site that is no longer here.
   */
  async function checkAddress() {
    const generation = staffLinkGeneration;
    let response;
    try { response = await fetch(`${apiPrefix}/alive`, { credentials: 'same-origin' }); }
    catch (_) { return true; }
    if (generation === staffLinkGeneration) {
      if ([502, 503].includes(response.status) && response.headers.get('x-universus-update') === '1') showStaffUpdate(true);
      else if (response.ok) showStaffUpdate(false);
    }
    if (response.status !== 404) return true;
    signedOut = true;
    signedOutHandlers.forEach((handler) => handler());
    window.clearInterval(addressTimer);
    $$('dialog[open]').forEach((dialog) => dialog.close());
    document.title = t('admin.gone.title');
    document.body.className = 'public auth-page admin';
    document.body.innerHTML = `<main id="main" class="public-page" tabindex="-1"><h1>${escapeHtml(t('admin.gone.title'))}</h1><p>${escapeHtml(t('admin.gone.text'))}</p></main>`;
    $('#main').focus();
    return false;
  }
  // This asks nothing about the session, which would never become idle.
  const addressTimer = window.setInterval(() => {
    if (document.visibilityState === 'visible') checkAddress();
  }, 5000);
  document.addEventListener('visibilitychange', () => {
    if (document.visibilityState === 'visible' && !signedOut) checkAddress();
  });
  // A page from the browser's memory may be older than the session.
  window.addEventListener('pageshow', (event) => { if (event.persisted) window.location.reload(); });

  /** The server notes the use of a session only every so often. */
  const USE_NOTED = 15000;
  /**
   * When the admin session ends: some time after its last use, and at the
   * latest at a fixed time. Another tab may have used it since, so this can be
   * too early but never too late.
   */
  const sessionTimes = (() => {
    let idle = 0;
    let last = 0;
    let used = 0;
    const learn = (idleSeconds, endsInSeconds) => {
      idle = numeric(idleSeconds) * 1000;
      used = serverNow();
      last = used + numeric(endsInSeconds) * 1000;
    };
    learn(meta('session-idle'), meta('session-ends'));
    return {
      learn,
      used: () => { used = serverNow(); },
      // A regular staff request already records use. Once the fixed end is
      // closer than the idle deadline, only explicit reauthentication helps.
      needsUse: now => now - used >= 30000 && now < used + idle - USE_NOTED && used + idle - USE_NOTED < last,
      acknowledge(state, asked) {
        if (asked < used) return;
        // Never move the absolute deadline later on a passive session read.
        last = Math.min(last, asked + numeric(state.endsInSeconds) * 1000);
        idle = numeric(state.idleSeconds) * 1000;
        used = asked;
      },
      end: () => (idle ? Math.min(used + idle - USE_NOTED, last) : 0),
      /** Whether using the session is not enough to go on. */
      isLast: () => last - serverNow() <= SESSION_WARNING
    };
  })();

  /** Show the same conservative deadline as the session warning. Reading the
   * local clock never counts as activity and never extends a session. */
  function startSessionClock() {
    const time = $('[data-session-time]');
    if (!time || !sessionTimes.end()) return;
    const clock = time.closest('.session-clock');
    const update = () => {
      if (document.hidden) return;
      const left = Math.max(0, sessionTimes.end() - serverNow());
      const seconds = Math.ceil(left / 1000);
      const parts = [Math.floor(seconds / 3600), Math.floor(seconds / 60) % 60, seconds % 60];
      time.textContent = parts.map((n) => String(n).padStart(2, '0')).join(':');
      time.dateTime = `PT${seconds}S`;
      clock.classList.toggle('is-ending', left <= SESSION_WARNING);
    };
    update();
    clock.hidden = false;
    // Include the phone navigation and any extra lines of enlarged text.
    const bottom = clock.closest('.admin-bottom');
    const reserve = () => document.documentElement.style.setProperty('--admin-bottom', `${bottom.offsetHeight}px`);
    const observer = new ResizeObserver(reserve);
    observer.observe(bottom);
    reserve();
    const timer = window.setInterval(update, 1000);
    document.addEventListener('visibilitychange', update);
    signedOutHandlers.add(() => {
      window.clearInterval(timer);
      observer.disconnect();
      document.removeEventListener('visibilitychange', update);
      clock.hidden = true;
    });
  }
  startSessionClock();

  /** Real input in an open, visible admin tab can refresh idle time. No
   * interval or delayed callback can keep a desk session alive on its own. */
  function watchStaffInput() {
    if (!sessionTimes.end()) return;
    let pending = false;
    let retryAt = 0;
    async function record(event) {
      if (!event.isTrusted || event.repeat || signedOut || document.hidden || pending) return;
      if (event.type === 'pointermove' && !event.movementX && !event.movementY) return;
      const asked = serverNow();
      if (asked < retryAt || !sessionTimes.needsUse(asked)) return;
      pending = true;
      retryAt = asked + 30000;
      try {
        const state = await api('/api/admin/session');
        if (signedOut) return;
        if (!state.open) return sessionEnded();
        sessionTimes.acknowledge(state, asked);
      } catch (error) {
        // Leave the original deadline intact on network failures.
        if (!signedOut && STEP_CODES.has(error.code)) sessionEnded();
      } finally { pending = false; }
    }
    const inputs = ['pointermove', 'pointerdown', 'keydown', 'wheel'];
    inputs.forEach(name => document.addEventListener(name, record, { passive: true, capture: true }));
    signedOutHandlers.add(() => inputs.forEach(name => document.removeEventListener(name, record, true)));
  }
  watchStaffInput();

  /** Goes on with the admin session. At its fixed end that takes password and code. */
  async function continueSession() {
    try {
      if (sessionTimes.isLast()) {
        if (!await stepUp()) return;
        await api('/api/admin/session', { method: 'POST' });
      }
      const state = await staffApi('/api/admin/session');
      if (!state.open) return sessionEnded();
      sessionTimes.learn(state.idleSeconds, state.endsInSeconds);
    } catch (error) { if (!signedOut) notify({ tone: 'danger', text: error.message }); }
  }

  /**
   * Calls the API with the rights of a staff member. If the action needs a
   * fresh confirmation, asks for it and tries once more. Do not call it on a
   * timer: every call counts as use of the admin session.
   */
  async function staffApi(path, options = {}) {
    try {
      const answer = await api(path, options);
      sessionTimes.used();
      return answer;
    }
    catch (error) {
      if (error.code === 'step_up_required') {
        if (!await stepUp()) throw new Error(t('admin.step_up.cancelled'));
        const answer = await api(path, options);
        sessionTimes.used();
        return answer;
      }
      if (STEP_CODES.has(error.code)) sessionEnded();
      else if (error.status === 404 && error.code === 'request_failed') await checkAddress();
      throw error;
    }
  }

  /** The answer to a list in pages: its rows, and the shards that did not answer. */
  const listed = (answer, name) => ({ rows: answer[name], missing: answer.unavailableShards });

  /**
   * The pages of a list. `load({ from, limit, headers })` resolves to rows or to
   * `listed(answer, name)`. `from` is the `cursor` of the last row before.
   *
   * With several shards the API joins the first page of all, but a cursor
   * belongs to one. So each shard has its own rows and cursor here, and `at`
   * says which row comes first, the highest. One shard is the same without a
   * name. `names`: ask these shards one by one from the start, for a list whose
   * answer says itself where its next page begins (`next`).
   */
  function shardPages({ load, size, cursor = (row) => row.id, at = null, names = null }) {
    const pages = [];
    let shards = names?.map((name) => ({ name, rows: [], from: undefined, more: true }));
    let missing = [];
    const headersOf = (name) => name === undefined ? {} : { 'X-Universus-Shard': name };
    const read = async (from, headers) => {
      const found = await load({ from, limit: size + 1, headers });
      return Array.isArray(found) ? { rows: found } : found;
    };
    const take = (shard, { rows, next }) => {
      shard.rows.push(...rows.map((row) => shard.name === undefined ? row : { ...row, shardId: shard.name }));
      shard.from = next !== undefined ? next : rows.length ? cursor(rows.at(-1)) : shard.from;
      shard.more = next !== undefined ? next !== null : rows.length > size;
    };
    const nextShard = () => shards.filter(({ rows }) => rows.length)
      .reduce((best, shard) => !best || (at && at(shard.rows[0]) > at(best.rows[0])) ? shard : best, null);
    async function fetchPage() {
      if (!shards) {
        const first = await read(undefined, {});
        missing = first.missing || [];
        shards = [...Map.groupBy(first.rows, (row) => row.shardId)].map(([name, rows]) => {
          const shard = { name, rows: [] };
          take(shard, { rows });
          return shard;
        });
      }
      await Promise.all(shards.map(async (shard) => {
        while (shard.more && shard.rows.length <= size) take(shard, await read(shard.from, headersOf(shard.name)));
      }));
      const page = [];
      for (let shard = nextShard(); shard && page.length < size; shard = nextShard()) page.push(shard.rows.shift());
      pages.push(page);
    }
    /** Pages are read in order, and kept for the way back. */
    return async (number) => {
      while (pages.length <= number) await fetchPage();
      return { rows: pages[number], more: number + 1 < pages.length || Boolean(nextShard()), missing };
    };
  }

  /** The names of all database servers, those that do not answer now last. */
  async function serverNames() {
    const { shards, unavailableShards = [] } = await staffApi('/api/admin/places');
    return [...shards.map(({ shardId }) => shardId), ...unavailableShards];
  }

  /** A field to choose one of several servers, or with `all` all of them. One server is no choice. */
  function serverChoice(id, names, chosen, all = '') {
    if (names.length < 2) return '';
    const options = [...(all ? [['', all]] : []), ...names.map((name) => [name, name])];
    return `<label for="${id}">${escapeHtml(t('configuration.universes.database'))}<select id="${id}">${options.map(([value, text]) => `<option value="${escapeHtml(value)}"${value === chosen ? ' selected' : ''}>${escapeHtml(text)}</option>`).join('')}</select></label>`;
  }

  const typedCode = (value) => value.replaceAll(' ', '');

  /** Asks for password and code in a dialog. Resolves to true once they are accepted. */
  function stepUp() {
    return new Promise((resolve) => {
      const dialog = document.createElement('dialog');
      dialog.setAttribute('aria-labelledby', 'step-up-title');
      dialog.innerHTML = `<h2 id="step-up-title">${escapeHtml(t('admin.step_up.title'))}</h2><p>${escapeHtml(t('admin.step_up.text'))}</p>
        <form class="stacked-form" method="post" novalidate>
          <div class="field"><label for="step-up-password">${escapeHtml(t('admin.field.password'))}</label><input id="step-up-password" name="password" type="password" autocomplete="current-password" required aria-describedby="step-up-password-error"><p class="field-error" id="step-up-password-error" hidden></p></div>
          <div class="field"><label for="step-up-code">${escapeHtml(t('admin.field.code'))}</label><input id="step-up-code" name="code" autocomplete="one-time-code" autocapitalize="none" spellcheck="false" required aria-describedby="step-up-code-hint step-up-code-error"><p class="field-hint" id="step-up-code-hint">${escapeHtml(t('admin.field.code_hint'))}</p><p class="field-error" id="step-up-code-error" hidden></p></div>
          <button type="button" class="secondary" data-passkey hidden>${escapeHtml(t('public.passkey.use'))}</button>
          <p class="form-feedback" role="status"></p>
          <div class="dialog-actions"><button type="button" class="secondary" data-close>${escapeHtml(t('shell.cancel'))}</button><button type="submit">${escapeHtml(t('admin.step_up.submit'))}</button></div>
        </form>`;
      document.body.append(dialog);
      let confirmed = false;
      const form = $('form', dialog);
      wireProof(form, () => {
        confirmed = true;
        dialog.close();
      });
      dialog.addEventListener('close', () => { dialog.remove(); resolve(confirmed); }, { once: true });
      openDialog(dialog);
      form.elements.password.focus();
    });
  }

  // The dialog and the full-page unlock use the same password-bound proof.
  // An email link is only for initial sign-in.
  function wireProof(form, done) {
    const { password } = form.elements;
    const passkey = $('[data-passkey]', form);
    passkey.hidden = !supportsPasskeys();
    function check(usePasskey) {
      if (usePasskey) {
        const problem = fieldProblem(password);
        fieldError(password, problem);
        if (problem) return password.focus();
      } else if (!validateForm(form)) return;
      submitForm(form, t('admin.checking'), async () => {
        await confirmIdentity(form, usePasskey);
        if (form.isConnected) await done();
      });
    }
    passkey.addEventListener('click', () => check(true));
    form.addEventListener('submit', event => { event.preventDefault(); check(false); });
  }

  async function confirmIdentity(form, usePasskey) {
    const { password, code } = form.elements;
    const secret = password.value;
    const post = proof => api('/api/auth/step-up', { method: 'POST', body: jsonBody({ password: secret, code: proof }) });
    try {
      if (!usePasskey) return await post(typedCode(code.value));
      let challenge;
      try { await post(); }
      catch (error) {
        if (error.code !== 'second_factor_required') throw error;
        challenge = error.answer?.data?.passkey;
      }
      if (!challenge?.challengeId || !challenge.publicKey) throw new Error(t('public.passkey.rejected'));
      const proof = await browserPasskey(challenge);
      if (!form.isConnected || password.value !== secret) throw new Error(t('admin.step_up.cancelled'));
      await post('webauthn:' + jsonBody(proof));
    }
    catch (error) {
      const field = { password_incorrect: password, second_factor_invalid: code, second_factor_required: code }[error.code];
      if (field) {
        fieldError(field, error.message);
        field.select();
        field.focus();
        // The place of the message is the field.
        throw new Error('');
      }
      if (error.status === 401) sessionEnded();
      throw error;
    }
  }

  /** Runs a request for a form: locks the button, shows progress and errors. */
  function submitForm(form, progress, task) {
    return withButtonLock($('button[type="submit"]', form), async () => {
      feedback(form, progress);
      try {
        await task();
        feedback(form, '');
      } catch (error) {
        feedback(form, error.message, true);
        if (error.status === 404 && error.code === 'request_failed') await checkAddress();
      }
    });
  }

  async function signOut() {
    // The cookie goes even when the gateway is down.
    await captureApi('/api/auth/logout', { method: 'POST', body: jsonBody({}) });
    leaveSession(apiPrefix);
  }

  /** Ends the admin session only. Password and code open it again. */
  async function lock() {
    const closed = await captureApi('/api/admin/session', { method: 'DELETE' });
    if (closed.ok) sessionEnded();
    else notify({ tone: 'danger', text: closed.error });
  }

