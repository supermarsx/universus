  /** Asks for the password, and a code if the account needs one. Resolves to whether it was right. */
  function confirmPassword() {
    return new Promise((resolve) => {
      const dialog = document.createElement('dialog');
      dialog.setAttribute('aria-labelledby', 'proof-title');
      dialog.innerHTML = `<form class="stacked-form" novalidate><h2 id="proof-title">${escapeHtml(t('account.sign_in.confirm_title'))}</h2>
        <div class="field"><label for="proof-password">${escapeHtml(t('account.sign_in.password'))}</label><input id="proof-password" type="password" name="password" required autocomplete="current-password" aria-describedby="proof-password-error" autofocus><p class="field-error" id="proof-password-error" hidden></p></div>
        <div class="field" data-code hidden><label for="proof-code">${escapeHtml(t('account.sign_in.confirm_code'))}</label><input id="proof-code" type="text" name="code" required disabled maxlength="64" autocomplete="one-time-code" spellcheck="false" aria-describedby="proof-code-error"><p class="field-error" id="proof-code-error" hidden></p></div>
        <p class="form-feedback" role="status" aria-live="polite"></p>
        <div class="dialog-actions"><button type="button" class="secondary" data-close>${escapeHtml(t('shell.cancel'))}</button><button type="submit">${escapeHtml(t('account.sign_in.confirm_submit'))}</button></div></form>`;
      document.body.append(dialog);
      const form = $('form', dialog);
      const { password, code } = form.elements;
      let confirmed = false;
      form.addEventListener('submit', (event) => {
        event.preventDefault();
        if (!validateForm(form)) return;
        submitForm(form, t('public.email.progress'), async () => {
          const body = { password: password.value };
          if (!code.disabled) body.code = code.value.trim();
          try {
            await api('/api/auth/step-up', { method: 'POST', body: jsonBody(body) });
          } catch (error) {
            if (error.code === 'second_factor_required') {
              $('[data-code]', form).hidden = false;
              code.disabled = false;
              feedback(form, error.message);
              return code.focus();
            }
            throw error;
          }
          confirmed = true;
          dialog.close();
        });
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

  async function loadSecurity(root) {
    loading(root, t('account.sign_in.loading'));
    let data;
    try { data = await api('/api/auth/oauth/links'); }
    catch (error) { return failure(root, error, () => loadSecurity(root)); }
    const { linked, offered, hasPassword } = data;
    const nameOf = (id) => [...linked, ...offered].find((provider) => provider.id === id).label;
    const row = (title, detail, action = '') => `<div><dt>${escapeHtml(title)}</dt><dd>${escapeHtml(detail)} ${action}</dd></div>`;
    const button = (kind, id, text, look) => `<button type="button" class="compact-button ${look}" data-${kind}="${escapeHtml(id)}">${escapeHtml(text)}</button>`;
    const isLinked = (id) => linked.some((provider) => provider.id === id);
    root.innerHTML = `<section class="panel"><h2>${escapeHtml(t('account.sign_in.title'))}</h2><dl class="detail-list">
      ${row(t('account.sign_in.password'), t(hasPassword ? 'account.sign_in.password_set' : 'account.sign_in.password_missing'), `<a href="/forgot-password">${escapeHtml(t('account.sign_in.password_change'))}</a>`)}
      ${linked.map((provider) => row(provider.label, `${t('account.sign_in.linked', { date: formatDateTime(provider.linkedAtUnix * 1000) })}${provider.available ? '' : ` ${t('account.sign_in.not_offered')}`}`, button('unlink', provider.id, t('account.sign_in.unlink', { name: provider.label }), 'danger'))).join('')}
      </dl><div class="button-row">${offered.filter(({ id }) => !isLinked(id)).map(({ id, label }) => button('link', id, t('account.sign_in.link', { name: label }), 'secondary')).join('')}</div><p class="form-feedback" role="status" aria-live="polite"></p></section>`;
    finish(root);
    takeProviderResult();

    /** Runs a change, after confirming who it is if the API wants that. */
    async function withProof(change) {
      try { return await change(); }
      catch (error) {
        if (error.code !== 'step_up_required') throw error;
      }
      if (hasPassword) return await confirmPassword() ? change() : feedback(root, '');
      const usable = linked.find((provider) => provider.available);
      if (!usable) throw new Error(t('shell.error.password_not_set'));
      const go = await confirmAction({ title: t('account.sign_in.confirm_title'), text: t('account.sign_in.confirm_at', { name: usable.label }), confirm: t('public.provider.continue', { name: usable.label }) });
      if (go) await openProvider('/api/auth/oauth/confirm', usable.id, '/account/security');
    }
    root.addEventListener('click', (event) => {
      const target = event.target.closest('[data-link], [data-unlink]');
      if (!target) return;
      withButtonLock(target, async () => {
        const { link, unlink } = target.dataset;
        const name = nameOf(link || unlink);
        try {
          if (link) return await withProof(() => openProvider('/api/auth/oauth/link', link, '/account/security'));
          if (!await confirmAction({ title: t('account.sign_in.unlink_title', { name }), text: t('account.sign_in.unlink_text', { name }), confirm: t('account.sign_in.unlink', { name }), danger: true })) return;
          await withProof(async () => {
            await api(`/api/auth/oauth/links/${encodeURIComponent(unlink)}`, { method: 'DELETE' });
            notify({ tone: 'good', text: t('account.sign_in.unlink_done', { name }) });
            restartView(root) || loadSecurity(root);
          });
        } catch (error) { feedback(root, error.message, true); }
      });
    });
  }
  registerView('security', loadSecurity);

