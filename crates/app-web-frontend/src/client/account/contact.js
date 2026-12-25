  // --- Password, email address and phone number -----------------------------

  async function loadPassword(root) {
    loading(root, t('account.loading'));
    let links;
    try { links = await api('/api/auth/oauth/links'); }
    catch (error) { return failure(root, error, () => loadPassword(root)); }
    const text = (key) => escapeHtml(t(key));
    root.innerHTML = links.hasPassword
      ? `<section class="panel"><p>${text('account.password.text')}</p><form method="post" class="stacked-form narrow-form" novalidate>${currentPasswordField()}${newPasswordFields()}<button type="submit">${text('public.reset.submit')}</button>${FORM_FEEDBACK}</form><p><a href="/forgot-password">${text('public.login.forgot')}</a></p></section>`
      : `<section class="panel"><p>${text('account.password.missing')}</p><a class="button" href="/forgot-password">${text('account.password.set')}</a></section>`;
    finish(root);
    const form = $('form', root);
    if (!form) return;
    wirePasswordHints(form);
    onSubmit(form, t('public.reset.progress'), async () => {
      const { current, password } = form.elements;
      try {
        const done = await withIdentity(async () => { await api('/api/auth/password/change', { method: 'POST', body: jsonBody({ currentPassword: current.value, newPassword: password.value }) }); return true; }, '/account/password');
        if (!done) return feedback(form, '');
      } catch (error) {
        if (error.code !== 'password_incorrect') throw error;
        return codeRefused(form, current, error);
      }
      reopenView(root, loadPassword, t('account.password.done'));
    }, checkNewPassword);
  }
  registerView('password', loadPassword);

  async function loadEmail(root) {
    loading(root, t('account.loading'));
    let profile;
    let conditions;
    let links;
    try { [profile, conditions, links] = await Promise.all([api('/api/account/profile'), api('/api/auth/conditions'), api('/api/auth/oauth/links')]); }
    catch (error) { return failure(root, error, () => loadEmail(root)); }
    const text = (key, values) => escapeHtml(t(key, values));
    // `null` is confirmed, a time is the last day to do it. An older gateway says neither.
    const due = conditions.verificationDueAtUnix;
    const state = due === null ? text('account.email.confirmed')
      : due ? text('account.email.due', { date: formatDateTime(due * 1000) }) : text('account.email.unknown');
    root.innerHTML = `<section class="panel"><h2>${text('account.email.current')}</h2><p><strong class="address">${escapeHtml(profile.email)}</strong></p><p>${state}</p>
        ${due === null ? '' : `<form method="post" data-resend novalidate><button type="submit" class="secondary">${text('public.email.resend')}</button>${FORM_FEEDBACK}</form>`}</section>
      <section class="panel"><h2>${text('account.email.change')}</h2><p>${text('account.email.change_text')}</p>
        ${links.hasPassword ? `<form method="post" class="stacked-form narrow-form" data-change novalidate>${accountField({ id: 'new-email', label: t('account.email.new'), attributes: 'type="email" name="email" required maxlength="254" autocomplete="email" spellcheck="false"' })}${currentPasswordField()}<button type="submit">${text('account.email.send')}</button>${FORM_FEEDBACK}</form>`
        : `<p class="callout" role="note">${text('account.email.needs_password')} <a href="/account/password">${text('account.password.set')}</a></p>`}</section>`;
    finish(root);
    const resend = $('[data-resend]', root);
    if (resend) onSubmit(resend, t('public.forgot.progress'), async () => {
      await api('/api/auth/email/verification', { method: 'POST' });
      feedback(resend, t('public.email.resent'));
    });
    const change = $('[data-change]', root);
    if (change) onSubmit(change, t('public.forgot.progress'), async () => {
      const { email, current } = change.elements;
      try {
        const done = await withIdentity(async () => { await api('/api/auth/email/change', { method: 'POST', body: jsonBody({ email: email.value.trim(), password: current.value }) }); return true; }, '/account/email');
        if (!done) return feedback(change, '');
      } catch (error) {
        if (error.code !== 'password_incorrect') throw error;
        return codeRefused(change, current, error);
      }
      current.value = '';
      feedback(change, t('account.email.sent'));
    });
  }
  registerView('email', loadEmail);

  async function loadPhone(root) {
    loading(root, t('account.loading'));
    let phone;
    try { phone = await api('/api/account/phone'); }
    catch (error) { return failure(root, error, () => loadPhone(root)); }
    const text = (key, values) => escapeHtml(t(key, values));
    const codeForm = `<form method="post" class="stacked-form narrow-form" data-code novalidate>${accountField({ id: 'phone-code', label: t('account.phone.code'), hint: t('account.phone.code_hint'), attributes: 'type="text" name="code" inputmode="numeric" required maxlength="12" autocomplete="one-time-code" spellcheck="false"' })}<button type="submit">${text('account.phone.verify')}</button>${FORM_FEEDBACK}</form>`;
    root.innerHTML = `<section class="panel"><h2>${text('account.phone.current')}</h2>
        ${phone.number ? `<p><strong class="address">${escapeHtml(phone.number)}</strong> ${statusChip(t('account.phone.verified'), 'good')}</p><p>${text(phone.consent ? 'account.phone.consent' : 'account.phone.no_consent')} <a href="/account/privacy">${text('page.account.privacy')}</a></p><div class="button-row"><button type="button" class="danger" data-remove>${text('account.phone.remove')}</button></div>${FORM_FEEDBACK}` : `<p>${text('account.phone.none')}</p>`}</section>
      ${phone.codeRequested ? `<section class="panel"><h2>${text('account.phone.enter_code')}</h2>${codeForm}</section>` : ''}
      <section class="panel"><h2>${text(phone.number ? 'account.phone.change' : 'account.phone.add')}</h2>
        ${phone.available ? `<p>${text('account.phone.text')}</p><form method="post" class="stacked-form narrow-form" data-number novalidate>${accountField({ id: 'phone-number', label: t('account.phone.number'), hint: t('account.phone.number_hint'), attributes: 'type="tel" name="number" required maxlength="30" autocomplete="tel"' })}<button type="submit">${text(phone.codeRequested ? 'account.phone.send_again' : 'account.phone.send')}</button>${FORM_FEEDBACK}</form>` : `<p class="callout" role="note">${text('shell.error.sms_off')}</p>`}</section>`;
    finish(root);
    const remove = $('[data-remove]', root);
    remove?.addEventListener('click', () => withButtonLock(remove, async () => {
      if (!await confirmAction({ title: t('account.phone.remove_title'), text: t('account.phone.remove_text'), confirm: t('account.phone.remove'), danger: true })) return;
      try {
        await api('/api/account/phone', { method: 'DELETE' });
        reopenView(root, loadPhone, t('account.phone.removed'));
      } catch (error) { feedback(root, error.message, true); }
    }));
    const code = $('[data-code]', root);
    if (code) onSubmit(code, t('public.email.progress'), async () => {
      try { await api('/api/account/phone/verify', { method: 'POST', body: jsonBody({ code: code.elements.code.value.replace(/\s/g, '') }) }); }
      catch (error) {
        if (error.code !== 'code_wrong') throw error;
        return codeRefused(code, code.elements.code, error);
      }
      reopenView(root, loadPhone, t('account.phone.done'));
    });
    const number = $('[data-number]', root);
    if (number) onSubmit(number, t('public.forgot.progress'), async () => {
      await api('/api/account/phone', { method: 'POST', body: jsonBody({ number: number.elements.number.value }) });
      reopenView(root, loadPhone, t('account.phone.sent'));
    });
  }
  registerView('phone', loadPhone);

