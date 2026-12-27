  // --- Two-step login (IDN-012) ---------------------------------------------

  function recoveryCodesHtml(codes) {
    return `<section class="panel"><h2 tabindex="-1">${escapeHtml(t('account.two_step.codes_title'))}</h2>
      <p>${escapeHtml(t('account.two_step.codes_text'))}</p>
      <ul class="code-list" aria-label="${escapeHtml(t('account.two_step.codes_title'))}">${codes.map((code) => `<li><code>${escapeHtml(code)}</code></li>`).join('')}</ul>
      <div class="button-row"><button type="button" class="secondary" data-copy>${escapeHtml(t('account.copy'))}</button><button type="button" class="secondary" data-save>${escapeHtml(t('account.two_step.save_file'))}</button><button type="button" data-done>${escapeHtml(t('account.two_step.codes_done'))}</button></div></section>`;
  }

  /** The codes are shown once and are in this page only. */
  function showRecoveryCodes(root, codes) {
    root.innerHTML = recoveryCodesHtml(codes);
    $('h2', root).focus();
    const text = `${codes.join('\n')}\n`;
    $('[data-copy]', root).addEventListener('click', () => copyText(text));
    $('[data-save]', root).addEventListener('click', () => saveFile(new Blob([text], { type: 'text/plain' }), 'universus-backup-codes.txt'));
    $('[data-done]', root).addEventListener('click', () => reopenView(root, loadTwoStep));
  }

  function showEnrolment(root, { secret, uri, qr }) {
    const spaced = secret.replace(/(.{4})(?=.)/g, '$1 ');
    root.innerHTML = `<section class="panel"><h2 tabindex="-1">${escapeHtml(t('account.two_step.scan_title'))}</h2>
      <p>${escapeHtml(t('account.two_step.scan_text'))}</p>
      <div class="qr-row"><svg class="qr" viewBox="0 0 ${numeric(qr.size)} ${numeric(qr.size)}" role="img" aria-label="${escapeHtml(t('account.two_step.qr'))}"><path d="${escapeHtml(qr.path)}"/></svg>
      <div><p>${escapeHtml(t('account.two_step.manual'))}</p><p><code class="secret">${escapeHtml(spaced)}</code></p><p class="button-row"><button type="button" class="secondary compact-button" data-copy>${escapeHtml(t('account.copy'))}</button><a href="${escapeHtml(uri.startsWith('otpauth://') ? uri : '#')}">${escapeHtml(t('account.two_step.open_app'))}</a></p></div></div>
      <form method="post" class="stacked-form narrow-form" novalidate>${accountField({ id: 'new-code', label: t('public.login.code'), hint: t('public.login.code_hint'), attributes: 'type="text" name="code" inputmode="numeric" pattern="[0-9 ]{6,7}" maxlength="7" required autocomplete="one-time-code" spellcheck="false"' })}
        <div class="button-row"><button type="submit">${escapeHtml(t('account.two_step.turn_on'))}</button><button type="button" class="secondary" data-cancel>${escapeHtml(t('shell.cancel'))}</button></div>${FORM_FEEDBACK}</form></section>`;
    $('h2', root).focus();
    $('[data-copy]', root).addEventListener('click', () => copyText(secret));
    $('[data-cancel]', root).addEventListener('click', () => reopenView(root, loadTwoStep));
    onSubmit($('form', root), t('public.email.progress'), async (form) => {
      const input = form.elements.code;
      try {
        const { recoveryCodes } = await api('/api/auth/second-factor/confirmation', { method: 'POST', body: jsonBody({ code: input.value.replaceAll(' ', '') }) });
        notify({ tone: 'good', id: 'account', text: t('account.two_step.on_done') });
        showRecoveryCodes(root, recoveryCodes);
      } catch (error) {
        if (error.code !== 'second_factor_invalid') throw error;
        codeRefused(form, input, error);
      }
    });
  }

  function passkeyPanel(info) {
    if (!info || (!info.available && !info.keys.length)) return '';
    const label = (key, values) => escapeHtml(t(key, values));
    const list = info.keys.map(({ name }, index) => `<li><bdi>${escapeHtml(name)}</bdi>
        <button type="button" class="secondary compact-button" data-remove-key="${index}" aria-label="${label('account.passkey.remove_named', { name })}">${label('account.passkey.remove')}</button></li>`).join('');
    const canAdd = info.available && supportsPasskeys(true);
    const add = !canAdd ? `<p class="field-hint">${label(info.available ? 'account.passkey.unsupported' : 'public.passkey.unavailable')}</p>`
      : info.keys.length >= 10 ? `<p class="field-hint">${label('account.passkey.limit')}</p>`
        : `<form method="post" class="stacked-form narrow-form" novalidate>
            ${accountField({ id: 'key-name', label: t('account.passkey.name'), attributes: 'type="text" name="keyName" required maxlength="64" autocomplete="off"' })}
            <button type="submit">${label('account.passkey.add')}</button>${FORM_FEEDBACK}</form>`;
    return `<section class="panel" data-passkeys><h2>${label('account.passkey.title')}</h2>
      <p>${label('account.passkey.about')}</p>${list ? `<ul class="plain-list">${list}</ul>` : ''}${add}</section>`;
  }

  function wirePasskeySettings(root, info) {
    const panel = $('[data-passkeys]', root);
    if (!panel) return;
    const change = (route, body) => withIdentity(() => api('/api/auth/passkeys/' + route, {
      method: 'POST', body: jsonBody(body)
    }), '/account/2fa');
    const changed = () => { if (panel.isConnected) reopenView(root, loadTwoStep, t('account.saved')); };
    const form = $('form', panel);
    if (form) onSubmit(form, t('public.email.progress'), async () => {
      const name = form.elements.keyName.value.trim();
      if (!name) {
        fieldError(form.elements.keyName, t('shell.field.required'));
        feedback(form, '');
        return form.elements.keyName.focus();
      }
      const challenge = await change('register/options', {});
      if (!challenge || !panel.isConnected) return;
      const response = await browserPasskey(challenge, true);
      if (panel.isConnected && await change('register/finish', { ...response, name })) changed();
    });
    $$('[data-remove-key]', panel).forEach((button) => {
      button.addEventListener('click', () => withButtonLock(button, async () => {
        const { id, name } = info.keys[button.dataset.removeKey];
        const sure = await confirmAction({ title: t('account.passkey.remove_named', { name }),
          text: t('account.passkey.remove_text'), confirm: t('account.passkey.remove'), danger: true });
        if (!sure || !panel.isConnected) return;
        try {
          if (await change('remove', { id })) changed();
        } catch (error) {
          notify({ tone: 'danger', id: 'passkeys', text: error.message });
        }
      }));
    });
  }

  function loginMailPanel(state, hasPassword) {
    const text = (key) => escapeHtml(t(key));
    const status = state.emailLogin && state.emailLoginAllowed ? statusChip(t('account.on'), 'good') : statusChip(t('account.off'), 'warn');
    const unavailable = !state.emailLoginAllowed ? `<p class="field-hint">${text('account.login_mail.unavailable')} <a href="/account/email">${text('account.email.current')}</a></p>` : '';
    const code = state.enrolled ? accountField({ id: 'mail-proof', label: t('account.sign_in.confirm_code'), attributes: 'type="text" name="code" required maxlength="64" autocomplete="one-time-code" spellcheck="false"' }) : '';
    const action = !hasPassword ? `<p><a href="/account/password">${text('account.password.set')}</a></p>`
      : !state.emailLoginAllowed && !state.emailLogin ? ''
      : `<form method="post" class="stacked-form narrow-form" data-login-mail novalidate>
          ${currentPasswordField('mail-password')}${code}
          <button type="submit" class="${state.emailLogin ? 'danger' : 'secondary'}">${text(state.emailLogin ? 'account.login_mail.disable' : 'account.login_mail.enable')}</button>${FORM_FEEDBACK}</form>`;
    return `<section class="panel"><h2>${text('account.login_mail.title')} ${status}</h2><p>${text('account.login_mail.about')}</p>${unavailable}${action}</section>`;
  }

  function wireLoginMailSettings(root, state) {
    const form = $('[data-login-mail]', root);
    if (!form) return;
    onSubmit(form, t('public.email.progress'), async () => {
      const { current, code } = form.elements;
      const body = { enabled: !state.emailLogin, password: current.value };
      if (state.enrolled) body.code = code.value.trim();
      try {
        const updated = await withIdentity(() => api('/api/auth/second-factor/email-login', {
          method: 'POST', body: jsonBody(body)
        }), '/account/2fa');
        if (updated) reopenView(root, loadTwoStep, t('account.saved'));
      } catch (error) {
        if (!code || error.code !== 'second_factor_invalid') throw error;
        codeRefused(form, code, error);
      }
    });
  }

  async function loadTwoStep(root) {
    loading(root, t('account.two_step.loading'));
    let state;
    let hasPassword;
    try { [state, { hasPassword }] = await Promise.all([api('/api/auth/second-factor'), api('/api/auth/oauth/links')]); }
    catch (error) { return failure(root, error, () => loadTwoStep(root)); }
    const text = (key, values) => escapeHtml(t(key, values));
    if (!state.enrolled) {
      root.innerHTML = `<section class="panel"><h2>${text('account.two_step.off')} ${statusChip(t('account.off'), 'warn')}</h2><p>${text('account.two_step.what')}</p>
        ${hasPassword ? `<form method="post" class="stacked-form narrow-form" novalidate>${currentPasswordField()}<button type="submit">${text('account.two_step.start')}</button>${FORM_FEEDBACK}</form>`
        : `<p class="callout" role="note">${text('account.two_step.needs_password')} <a href="/account/password">${text('account.password.set')}</a></p>`}</section>${loginMailPanel(state, hasPassword)}`;
      finish(root);
      wireLoginMailSettings(root, state);
      const form = $('form', root);
      if (form) onSubmit(form, t('public.email.progress'), async () => showEnrolment(root, await api('/api/auth/second-factor/enrolment', { method: 'POST', body: jsonBody({ password: form.elements.current.value }) })));
      return;
    }
    const passkeys = await api('/api/auth/passkeys').catch(() => null);
    root.innerHTML = `<section class="panel"><h2>${text('account.two_step.on')} ${statusChip(t('account.on'), 'good')}</h2>
        <p>${text('account.two_step.codes_left', { count: state.recoveryCodesLeft })}</p>
        <p>${text('account.two_step.renew_text')}</p><div class="button-row"><button type="button" class="secondary" data-renew>${text('account.two_step.renew')}</button></div>${FORM_FEEDBACK}</section>
      ${passkeyPanel(passkeys)}
      ${loginMailPanel(state, hasPassword)}
      <section class="panel" data-remove-factor><h2>${text('account.two_step.remove_title')}</h2><p>${text('account.two_step.remove_text')}</p>
        <form method="post" class="stacked-form narrow-form" novalidate>${currentPasswordField()}${accountField({ id: 'remove-code', label: t('account.sign_in.confirm_code'), attributes: 'type="text" name="code" required maxlength="64" autocomplete="one-time-code" spellcheck="false"' })}<button type="submit" class="danger">${text('account.two_step.remove')}</button>${FORM_FEEDBACK}</form></section>`;
    finish(root);
    takeProviderResult();
    wirePasskeySettings(root, passkeys);
    wireLoginMailSettings(root, state);
    const renew = $('[data-renew]', root);
    renew.addEventListener('click', () => withButtonLock(renew, async () => {
      feedback(root, '');
      try {
        const fresh = await withIdentity(() => api('/api/auth/second-factor/recovery-codes', { method: 'POST' }), '/account/2fa');
        if (fresh) showRecoveryCodes(root, fresh.recoveryCodes);
      } catch (error) { feedback(root, error.message, true); }
    }));
    onSubmit($('[data-remove-factor] form', root), t('public.email.progress'), async (form) => {
      const { current, code } = form.elements;
      try { await api('/api/auth/second-factor/removal', { method: 'POST', body: jsonBody({ password: current.value, code: code.value.trim() }) }); }
      catch (error) {
        if (error.code !== 'second_factor_invalid') throw error;
        return codeRefused(form, code, error);
      }
      reopenView(root, loadTwoStep, t('account.two_step.off_done'));
    });
  }
  registerView('two-step', loadTwoStep);

