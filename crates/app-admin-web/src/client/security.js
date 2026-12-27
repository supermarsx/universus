  // --- Security ----------------------------------------------------------------

  async function loadSessions(target) {
    loading(target, t('security.sessions.loading'));
    let sessions;
    try { sessions = await staffApi('/api/auth/sessions'); }
    catch (error) { return failure(target, error, () => loadSessions(target)); }
    const now = Date.now() / 1000;
    const open = sessions.filter((session) => !session.revokedAtUnix && session.expiresAtUnix > now)
      .sort((left, right) => Number(right.current) - Number(left.current) || right.lastUsedAtUnix - left.lastUsedAtUnix);
    const others = open.filter((session) => !session.current);
    const name = (session) => session.deviceLabel || t('security.sessions.unknown_device');
    target.innerHTML = `${dataTable({
      caption: t('security.sessions.caption'),
      rows: open,
      empty: t('security.sessions.none'),
      isOwn: (session) => session.current,
      columns: [
        { label: t('security.sessions.device'), html: (session) => `${escapeHtml(name(session))}${session.current ? ` ${statusChip(t('security.sessions.this_one'), 'good')}` : ''}` },
        { label: t('security.sessions.site'), value: (session) => t(session.staffSite ? 'security.sessions.admin_site' : 'security.sessions.game') },
        { label: t('security.sessions.started'), value: (session) => formatDateTime(session.createdAtUnix * 1000) },
        { label: t('security.sessions.used'), value: (session) => formatDateTime(session.lastUsedAtUnix * 1000) },
        { label: t('security.sessions.action'), html: (session) => `<button type="button" class="secondary compact-button" data-end="${escapeHtml(session.sessionId)}">${escapeHtml(t('admin.sign_out'))}<span class="sr-only"> ${escapeHtml(name(session))}</span></button>` }
      ]
    })}${others.length > 1 ? `<div class="dialog-actions"><button type="button" class="danger" data-end-others>${escapeHtml(t('security.sessions.end_others'))}</button></div>` : ''}`;
    const end = (ids, button) => withButtonLock(button, async () => {
      try {
        for (const id of ids) await staffApi(`/api/auth/sessions/${encodeURIComponent(id)}`, { method: 'DELETE' });
        notify({ tone: 'good', text: t('security.sessions.ended', { count: ids.length }) });
      } catch (error) { notify({ tone: 'danger', text: error.message }); }
      await loadSessions(target);
    });
    target.onclick = (event) => {
      const one = event.target.closest('[data-end]');
      if (one) return open.find(({ sessionId }) => sessionId === one.dataset.end)?.current ? signOut() : end([one.dataset.end], one);
      const all = event.target.closest('[data-end-others]');
      if (all) end(others.map(({ sessionId }) => sessionId), all);
    };
    finish(target);
  }

  async function loadPasskeys(target) {
    loading(target, t('security.factor.loading'));
    let info;
    try { info = await staffApi('/api/auth/passkeys'); }
    catch (error) { return failure(target, error, () => loadPasskeys(target)); }
    const label = (key, values) => escapeHtml(t(key, values));
    const list = info.keys.map(({ name }, index) => `<li><bdi>${escapeHtml(name)}</bdi>
      <button type="button" class="secondary compact-button" data-remove-key="${index}" aria-label="${label('account.passkey.remove_named', { name })}">${label('account.passkey.remove')}</button></li>`).join('');
    target.innerHTML = (list ? `<ul class="plain-list">${list}</ul>` : '') +
      (!info.available ? `<p>${label('public.passkey.unavailable')}</p>`
       : !supportsPasskeys(true) ? `<p>${label('account.passkey.unsupported')}</p>`
       : info.keys.length >= 10 ? `<p>${label('account.passkey.limit')}</p>`
       : `<form class="stacked-form" method="post" novalidate>
            <div class="field"><label for="key-name">${label('account.passkey.name')}</label>
              <input id="key-name" name="keyName" required maxlength="64" autocomplete="off" aria-describedby="key-name-error">
              <p class="field-error" id="key-name-error" hidden></p></div>
            <button type="submit">${label('account.passkey.add')}</button>
            <p class="form-feedback" role="status"></p></form>`);
    finish(target);
    const form = $('form', target);
    form?.addEventListener('submit', event => {
      event.preventDefault();
      const input = form.elements.keyName;
      input.value = input.value.trim();
      if (!validateForm(form)) return;
      const name = input.value;
      submitForm(form, t('admin.checking'), async () => {
        const options = await staffApi('/api/auth/passkeys/register/options', { method: 'POST', body: jsonBody({}) });
        if (!form.isConnected) return;
        const proof = await browserPasskey(options, true);
        if (!form.isConnected) return;
        await staffApi('/api/auth/passkeys/register/finish', { method: 'POST', body: jsonBody({ ...proof, name }) });
        if (target.isConnected) await loadPasskeys(target);
      });
    });
    $$('[data-remove-key]', target).forEach(button => button.addEventListener('click', () => withButtonLock(button, async () => {
      const { id, name } = info.keys[button.dataset.removeKey];
      if (!await confirmAction({ title: t('account.passkey.remove_named', { name }),
        text: t('account.passkey.remove_text'), confirm: t('account.passkey.remove'), danger: true }) || !button.isConnected) return;
      try {
        await staffApi('/api/auth/passkeys/remove', { method: 'POST', body: jsonBody({ id }) });
        if (target.isConnected) await loadPasskeys(target);
      } catch (error) { notify({ tone: 'danger', text: error.message }); }
    })));
  }

  async function loadFactor(target) {
    loading(target, t('security.factor.loading'));
    let factor;
    try { factor = await staffApi('/api/auth/second-factor'); }
    catch (error) { return failure(target, error, () => loadFactor(target)); }
    target.innerHTML = `<p>${escapeHtml(t('security.factor.codes_left', { count: factor.recoveryCodesLeft }))}</p><ul class="recovery-codes" data-codes hidden></ul><button type="button" class="secondary" data-renew>${escapeHtml(t('security.factor.renew'))}</button>`;
    const button = $('[data-renew]', target);
    button.addEventListener('click', () => withButtonLock(button, async () => {
      if (!await confirmAction({ title: t('security.factor.renew'), text: t('security.factor.renew_text'), confirm: t('security.factor.renew') })) return;
      try {
        const { recoveryCodes } = await staffApi('/api/auth/second-factor/recovery-codes', { method: 'POST' });
        const list = $('[data-codes]', target);
        showRecoveryCodes(list, recoveryCodes);
        list.hidden = false;
        $('p', target).textContent = t('admin.recovery.text');
      } catch (error) { notify({ tone: 'danger', text: error.message }); }
    }));
    finish(target);
  }

  const LIMITS = [['idleMinutes', 5, 60], ['absoluteMinutes', 15, 1440], ['stepUpSeconds', 60, 900], ['dailyGrantLimit', 0, 1000000]];

  async function loadLimits(target) {
    loading(target, t('security.limits.loading'));
    let settings;
    try { settings = await staffApi('/api/admin/security/settings'); }
    catch (error) { return failure(target, error, () => loadLimits(target)); }
    const label = { idleMinutes: t('security.limits.idle'), absoluteMinutes: t('security.limits.absolute'), stepUpSeconds: t('security.limits.step_up'), dailyGrantLimit: t('security.limits.grants') };
    target.innerHTML = `<form class="stacked-form" method="post" novalidate>
      ${LIMITS.map(([name, min, max]) => `<div class="field"><label for="limit-${name}">${escapeHtml(label[name])}</label><input id="limit-${name}" name="${name}" type="number" min="${min}" max="${max}" step="1" value="${escapeHtml(settings[name])}" required aria-describedby="limit-${name}-hint limit-${name}-error"><p class="field-hint" id="limit-${name}-hint">${escapeHtml(t('security.limits.range', { min: formatNumber(min), max: formatNumber(max) }))}</p><p class="field-error" id="limit-${name}-error" hidden></p></div>`).join('')}
      <div class="field"><label for="networks">${escapeHtml(t('security.limits.networks'))}</label><textarea id="networks" name="networks" rows="3" spellcheck="false" aria-describedby="networks-hint networks-error">${escapeHtml(settings.allowedNetworks.join('\n'))}</textarea><p class="field-hint" id="networks-hint">${escapeHtml(t('security.limits.networks_hint'))}</p><p class="field-error" id="networks-error" hidden></p></div>
      ${reasonField('limits-reason')}
      <div><button type="submit">${escapeHtml(t('security.limits.save'))}</button></div>
      <p class="form-feedback" role="status"></p>
    </form>`;
    const form = $('form', target);
    form.addEventListener('submit', (event) => {
      event.preventDefault();
      if (!validateForm(form)) return;
      submitForm(form, t('admin.saving'), async () => {
        const body = { reason: form.elements.reason.value, allowedNetworks: form.elements.networks.value.split(/[\s,]+/).filter(Boolean) };
        LIMITS.forEach(([name]) => { body[name] = Number(form.elements[name].value); });
        try { await staffApi('/api/admin/security/settings', { method: 'PUT', body: jsonBody(body) }); }
        catch (error) {
          if (!['allowed_networks', 'would_lock_you_out'].includes(error.code)) throw error;
          fieldError(form.elements.networks, error.message);
          form.elements.networks.focus();
          throw new Error('');
        }
        notify({ tone: 'good', text: t('security.limits.saved') });
        form.elements.reason.value = '';
      });
    });
    finish(target);
  }

  /** The reason of a change goes into the audit log. */
  const reasonField = (id) => `<div class="field"><label for="${id}">${escapeHtml(t('admin.field.reason'))}</label><input id="${id}" name="reason" maxlength="500" required aria-describedby="${id}-hint ${id}-error"><p class="field-hint" id="${id}-hint">${escapeHtml(t('admin.field.reason_hint'))}</p><p class="field-error" id="${id}-error" hidden></p></div>`;

  /**
   * Asks for a reason before a destructive change and runs it. `run(reason)`
   * may throw: the dialog stays open and shows why. Resolves to true once done.
   */
  function changeWithReason({ title, text, confirm, run }) {
    return new Promise((resolve) => {
      const dialog = document.createElement('dialog');
      dialog.setAttribute('aria-labelledby', 'change-title');
      dialog.innerHTML = `<h2 id="change-title">${escapeHtml(title)}</h2><p>${escapeHtml(text)}</p><form class="stacked-form" method="post" novalidate>${reasonField('change-reason')}<p class="form-feedback" role="status"></p><div class="dialog-actions"><button type="button" class="secondary" data-close>${escapeHtml(t('shell.cancel'))}</button><button type="submit" class="danger">${escapeHtml(confirm)}</button></div></form>`;
      document.body.append(dialog);
      let done = false;
      const form = $('form', dialog);
      form.addEventListener('submit', (event) => {
        event.preventDefault();
        if (!validateForm(form)) return;
        submitForm(form, t('admin.saving'), async () => {
          await run(form.elements.reason.value);
          done = true;
          dialog.close();
        });
      });
      dialog.addEventListener('close', () => { dialog.remove(); resolve(done); }, { once: true });
      openDialog(dialog);
      form.elements.reason.focus();
    });
  }

  registerView('security', async (root) => {
    const loads = [loadSessions($('[data-sessions]', root)), loadFactor($('[data-factor]', root)), loadPasskeys($('[data-passkeys]', root))];
    if (can('security:manage')) {
      $('[data-manage]', root).hidden = false;
      loads.push(loadLimits($('[data-limits]', root)));
      $('[data-rotate]', root).addEventListener('click', async () => {
        const rotated = await changeWithReason({
          title: t('security.address.rotate'),
          text: t('security.address.warning'),
          confirm: t('security.address.rotate'),
          run: (reason) => staffApi('/api/admin/security/site-address/rotation', { method: 'POST', body: jsonBody({ reason }) })
        });
        if (rotated) checkAddress();
      });
    } else {
      $('[data-manage]', root).remove();
    }
    await Promise.all(loads);
  });

