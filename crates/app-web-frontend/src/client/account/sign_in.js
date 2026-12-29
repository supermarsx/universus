  /** Asks for the password, and a code if the account needs one. Resolves to whether it was right. */
  function confirmPassword() {
    return new Promise((resolve) => {
      const dialog = document.createElement('dialog');
      dialog.setAttribute('aria-labelledby', 'proof-title');
      dialog.innerHTML = `<form method="post" class="stacked-form" novalidate><h2 id="proof-title">${escapeHtml(t('account.sign_in.confirm_title'))}</h2>
        <div class="field"><label for="proof-password">${escapeHtml(t('account.sign_in.password'))}</label><input id="proof-password" type="password" name="password" required autocomplete="current-password" aria-describedby="proof-password-error" autofocus><p class="field-error" id="proof-password-error" hidden></p></div>
        <button type="button" class="secondary" data-passkey hidden>${escapeHtml(t('public.passkey.use'))}</button>
        <div class="field" data-code hidden><label for="proof-code">${escapeHtml(t('account.sign_in.confirm_code'))}</label><input id="proof-code" type="text" name="code" required disabled maxlength="64" autocomplete="one-time-code" spellcheck="false" aria-describedby="proof-code-error"><p class="field-error" id="proof-code-error" hidden></p></div>
        <p class="form-feedback" role="status" aria-live="polite"></p>
        <div class="dialog-actions"><button type="button" class="secondary" data-close>${escapeHtml(t('shell.cancel'))}</button><button type="submit">${escapeHtml(t('account.sign_in.confirm_submit'))}</button></div></form>`;
      document.body.append(dialog);
      const form = $('form', dialog);
      const { password, code } = form.elements;
      let confirmed = false;
      const offer = wirePasskey(form, verify);
      password.addEventListener('input', () => {
        offer(null);
        code.value = '';
        code.disabled = true;
        $('[data-code]', form).hidden = true;
      });
      async function verify(assertion) {
        const body = { password: password.value };
        if (!code.disabled) body.code = assertion || code.value.trim();
        try {
          await api('/api/auth/step-up', { method: 'POST', body: jsonBody(body) });
        } catch (error) {
          if (error.code === 'second_factor_required') {
            offer(error.answer?.data?.passkey);
            $('[data-code]', form).hidden = false;
            code.disabled = false;
            feedback(form, error.message);
            return code.focus();
          }
          if (assertion && error.code === 'second_factor_invalid') throw new Error(t('public.passkey.rejected'));
          throw error;
        }
        confirmed = true;
        dialog.close();
      }
      form.addEventListener('submit', (event) => {
        event.preventDefault();
        if (validateForm(form)) submitForm(form, t('public.email.progress'), () => verify());
      });
      dialog.addEventListener('close', () => { dialog.remove(); resolve(confirmed); }, { once: true });
      openDialog(dialog);
    });
  }

  /**
   * Runs a change that needs a recent proof of identity, and asks for the proof
   * if the last one is old. A provider takes the player away and back to `next`,
   * where they press the button again. `null` if the change did not happen.
   */
  async function withIdentity(change, next) {
    try { return await change(); }
    catch (error) { if (error.code !== 'step_up_required') throw error; }
    const { linked, hasPassword } = await api('/api/auth/oauth/links');
    if (hasPassword) return await confirmPassword() ? change() : null;
    const usable = linked.find((provider) => provider.available);
    if (!usable) throw new Error(t('shell.error.password_not_set'));
    const go = await confirmAction({ title: t('account.sign_in.confirm_title'), text: t('account.sign_in.confirm_at', { name: usable.label }), confirm: t('public.provider.continue', { name: usable.label }) });
    if (go) await openProvider('/api/auth/oauth/confirm', usable.id, next);
    return null;
  }

  /** The result of coming back from a provider is in the address, once. */
  function takeProviderResult() {
    const query = new URLSearchParams(window.location.search);
    const problem = query.get('problem');
    if (!problem && !query.has('linked')) return;
    window.history.replaceState(null, '', window.location.pathname);
    if (!problem) return notify({ tone: 'good', text: t('account.sign_in.link_done') });
    const known = /^[a-z_]+$/.test(problem) && texts[`shell.error.${problem}`];
    notify({ tone: 'danger', text: known || t('shell.error.provider_failed') });
  }

  /** Devices that are signed in now: this one first, then the last one used. */
  function sessionsHtml(sessions) {
    const now = serverNow() / 1000;
    const open = sessions.filter((session) => !session.revokedAtUnix && session.expiresAtUnix > now)
      .sort((one, other) => other.current - one.current || other.lastUsedAtUnix - one.lastUsedAtUnix);
    const date = (unix) => formatDateTime(unix * 1000);
    const device = (session) => session.deviceLabel || t('account.sessions.unknown');
    return dataTable({
      caption: t('account.sessions.caption'),
      columns: [
        { label: t('account.sessions.device'), html: (session) => `${escapeHtml(device(session))}${session.current ? ` ${statusChip(t('account.sessions.this'), 'good')}` : ''}${session.staffSite ? ` ${statusChip(t('account.sessions.staff'))}` : ''}` },
        { label: t('account.sessions.network'), html: (session) => deviceSecurity.mask() && session.address
          ? `<details><summary>${escapeHtml(t('account.device.reveal'))}</summary><bdi>${escapeHtml(session.address)}</bdi></details>`
          : escapeHtml(session.address || t('account.sessions.unknown_network')) },
        { label: t('account.sessions.started'), value: (session) => date(session.createdAtUnix) },
        { label: t('account.sessions.used'), value: (session) => date(session.lastUsedAtUnix) },
        { label: t('account.sessions.end'), html: (session) => session.current ? '' : `<button type="button" class="secondary compact-button" data-end="${escapeHtml(session.sessionId)}" aria-label="${escapeHtml(t('account.sessions.end_name', { name: device(session) }))}">${escapeHtml(t('account.sessions.end'))}</button>` }
      ],
      rows: open,
      empty: t('account.sessions.none')
    });
  }

  async function loadSecurity(root) {
    loading(root, t('account.sign_in.loading'));
    let links;
    let factor;
    let sessions;
    let me;
    try {
      [links, factor, sessions, me] = await Promise.all([
        api('/api/auth/oauth/links'), api('/api/auth/second-factor'), api('/api/auth/sessions'),
        meta('staff-view') ? null : captureApi('/api/users/me')
      ]);
    } catch (error) { return failure(root, error, () => loadSecurity(root)); }
    if (me?.ok) deviceSecurity.start(me.value);
    const { linked, offered, hasPassword } = links;
    const nameOf = (id) => [...linked, ...offered].find((provider) => provider.id === id).label;
    const text = (key, values) => escapeHtml(t(key, values));
    const row = (title, detail, action = '') => `<div><dt>${escapeHtml(title)}</dt><dd>${escapeHtml(detail)} ${action}</dd></div>`;
    const button = (kind, id, label, look) => `<button type="button" class="compact-button ${look}" data-${kind}="${escapeHtml(id)}">${escapeHtml(label)}</button>`;
    const isLinked = (id) => linked.some((provider) => provider.id === id);
    root.innerHTML = `<section class="panel"><h2>${text('account.sign_in.title')}</h2><dl class="detail-list">
      ${row(t('account.sign_in.password'), t(hasPassword ? 'account.sign_in.password_set' : 'account.sign_in.password_missing'), `<a href="/account/password">${text(hasPassword ? 'account.sign_in.password_change' : 'account.password.set')}</a>`)}
      ${row(t('page.account.2fa'), factor.enrolled ? `${t('account.on')}. ${t('account.two_step.codes_left', { count: factor.recoveryCodesLeft })}` : t('account.off'), `<a href="/account/2fa">${text(factor.enrolled ? 'account.two_step.manage' : 'account.two_step.start')}</a>`)}
      ${linked.map((provider) => row(provider.label, `${t('account.sign_in.linked', { date: formatDateTime(provider.linkedAtUnix * 1000) })}${provider.available ? '' : ` ${t('account.sign_in.not_offered')}`}`, button('unlink', provider.id, t('account.sign_in.unlink', { name: provider.label }), 'danger'))).join('')}
      </dl><div class="button-row">${offered.filter(({ id }) => !isLinked(id)).map(({ id, label }) => button('link', id, t('account.sign_in.link', { name: label }), 'secondary')).join('')}</div>${FORM_FEEDBACK}</section>
      ${deviceSecurity.panel()}
      <section class="panel" data-sessions><h2>${text('account.sessions.title')}</h2><p>${text('account.sessions.text')}</p><div data-session-list>${sessionsHtml(sessions)}</div><div class="button-row"><button type="button" class="danger" data-end-all>${text('account.sessions.end_all')}</button></div>${FORM_FEEDBACK}</section>`;
    deviceSecurity.wire(root, () => { $('[data-session-list]', root).innerHTML = sessionsHtml(sessions); });
    finish(root);
    takeProviderResult();

    root.addEventListener('click', (event) => {
      const target = event.target.closest('[data-link], [data-unlink], [data-end], [data-end-all]');
      if (!target) return;
      withButtonLock(target, async () => {
        const { link, unlink, end } = target.dataset;
        const panel = target.closest('.panel');
        feedback(panel, '');
        try {
          if (link) return await withIdentity(() => openProvider('/api/auth/oauth/link', link, '/account/security'), '/account/security');
          if (end) {
            await api(`/api/auth/sessions/${encodeURIComponent(end)}`, { method: 'DELETE' });
            return reopenView(root, loadSecurity, t('account.sessions.end_done'));
          }
          if (!unlink) {
            if (!await confirmAction({ title: t('account.sessions.end_all_title'), text: t('account.sessions.end_all_text'), confirm: t('account.sessions.end_all'), danger: true })) return;
            await api('/api/auth/sessions', { method: 'DELETE' });
            return await logOut();
          }
          const name = nameOf(unlink);
          if (!await confirmAction({ title: t('account.sign_in.unlink_title', { name }), text: t('account.sign_in.unlink_text', { name }), confirm: t('account.sign_in.unlink', { name }), danger: true })) return;
          const done = await withIdentity(async () => { await api(`/api/auth/oauth/links/${encodeURIComponent(unlink)}`, { method: 'DELETE' }); return true; }, '/account/security');
          if (done) reopenView(root, loadSecurity, t('account.sign_in.unlink_done', { name }));
        } catch (error) { feedback(panel, error.message, true); }
      });
    });
  }
  registerView('security', loadSecurity);

