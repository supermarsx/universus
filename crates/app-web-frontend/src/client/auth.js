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

  /** Same rules as the API, so that the player need not send to find out. */
  function passwordProblem(password) {
    if (password.length < 8) return t('shell.field.too_short', { min: 8 });
    if (!/\p{Lu}/u.test(password)) return t('public.password.upper');
    if (!/\p{Ll}/u.test(password)) return t('public.password.lower');
    if (!/[0-9]/.test(password)) return t('public.password.digit');
    return '';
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

  const signInLink = () => ({ href: '/login', label: t('shell.login') });

  function wireLogin(form) {
    const steps = Object.fromEntries($$('[data-step]', form).map((node) => [node.dataset.step, node]));
    const methods = Object.fromEntries($$('[data-method]', form).map((node) => [node.dataset.method, node]));
    const { email, password, code, backup } = form.elements;
    const switcher = $('[data-switch-method]', form);
    let method = null;

    // Fields that are not shown are disabled: not checked and not filled in.
    function show(next) {
      method = next;
      steps.password.hidden = next !== null;
      steps.code.hidden = next === null;
      methods.authenticator.hidden = next !== 'authenticator';
      methods.backup.hidden = next !== 'backup';
      code.disabled = next !== 'authenticator';
      backup.disabled = next !== 'backup';
      switcher.textContent = next === 'backup' ? t('public.login.use_authenticator') : t('public.login.use_backup');
      feedback(form, '');
      [code, backup].forEach((input) => { input.value = ''; fieldError(input, ''); });
      ({ authenticator: code, backup }[next] || password).focus();
    }
    switcher.addEventListener('click', () => show(method === 'backup' ? 'authenticator' : 'backup'));
    $('[data-back]', form).addEventListener('click', () => { password.value = ''; show(null); });

    form.addEventListener('submit', (event) => {
      event.preventDefault();
      if (!validateForm(form)) return;
      const body = { email: email.value, password: password.value };
      if (method) body.code = method === 'backup' ? backup.value : code.value.replaceAll(' ', '');
      submitForm(form, t('public.login.progress'), async () => {
        try {
          await api('/api/auth/login', { method: 'POST', body: jsonBody(body) });
        } catch (error) {
          if (error.code === 'second_factor_required') return show('authenticator');
          if (error.code === 'second_factor_invalid') {
            const input = method === 'backup' ? backup : code;
            feedback(form, '');
            fieldError(input, error.message);
            input.focus();
            input.select();
            return;
          }
          if (error.status === 401) {
            // The password may also have been changed since the first step.
            if (method) show(null);
            password.focus();
            throw new Error(t('public.login.wrong'));
          }
          throw error;
        }
        // The answer does not say whether the account is restricted.
        const session = await captureApi('/api/auth/session');
        feedback(form, t('public.login.done'));
        window.location.assign(session.value?.restricted ? '/account/privacy' : form.dataset.next);
      });
    });
  }

  function wireRegister(form) {
    const { username, email, password, universe } = form.elements;
    const field = $('[data-universe]', form);

    /**
     * Offers the universes that take new players; one is no choice. Returns
     * false if there is none. Without an answer the API chooses.
     */
    async function offerUniverses() {
      const answer = await captureApi('/api/universe');
      if (!answer.ok || !Array.isArray(answer.value)) return true;
      const open = answer.value.filter((item) => item.registrationOpen);
      if (!open.length) {
        const held = answer.value.find((item) => item.state === 'maintenance');
        const notice = localText(held?.maintenanceNotice);
        showResult(form, [t(held ? 'public.register.maintenance' : 'public.register.closed'), notice].filter(Boolean).join(' '), signInLink());
        return false;
      }
      const chosen = universe.value;
      universe.innerHTML = open.map((item) => `<option value="${escapeHtml(item.id)}">${escapeHtml(t('public.register.universe_option', { name: item.name, speed: numeric(item.speed), count: numeric(item.playerCount) }))}</option>`).join('');
      if (open.some((item) => String(item.id) === chosen)) universe.value = chosen;
      field.hidden = open.length < 2;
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
      field.hidden = false;
      const reasons = { universe_maintenance: 'public.register.universe_maintenance', universe_full: 'public.register.universe_full' };
      throw new Error(t(reasons[code] || 'public.register.universe_closed'));
    }
    const UNIVERSE_CODES = ['no_universe_open', 'registration_closed', 'universe_full', 'universe_maintenance', 'universe_unknown'];

    form.addEventListener('submit', (event) => {
      event.preventDefault();
      if (!validateForm(form) || !checkNewPassword(form)) return;
      submitForm(form, t('public.register.progress'), async () => {
        if (!await offered) return;
        const body = { username: username.value, email: email.value, password: password.value };
        if (universe.value) body.universeId = Number(universe.value);
        try {
          await api('/api/auth/register', { method: 'POST', body: jsonBody(body) });
        } catch (error) {
          if (error.code === 'account_exists') throw new Error(t('public.register.taken'));
          if (UNIVERSE_CODES.includes(error.code)) return universeRefused(error.code);
          throw error;
        }
        feedback(form, t('public.register.done'));
        window.location.assign('/overview');
      });
    });
  }

  function wireForgot(form) {
    form.addEventListener('submit', (event) => {
      event.preventDefault();
      if (!validateForm(form)) return;
      submitForm(form, t('public.forgot.progress'), async () => {
        await api('/api/auth/password/forgot', { method: 'POST', body: jsonBody({ email: form.elements.email.value }) });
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

  const AUTH_FORMS = { login: wireLogin, register: wireRegister, forgot: wireForgot, reset: wireReset, email: wireEmailLink };

  function wireAuthentication() {
    $$('[data-auth-form]').forEach((form) => {
      form.addEventListener('input', (event) => { if (event.target.id) fieldError(event.target, ''); });
      AUTH_FORMS[form.dataset.authForm](form);
    });
  }

