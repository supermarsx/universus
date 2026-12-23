  // --- Appeals of banned players (ANT-020) ----------------------------------

  /**
   * Shows why an account is banned, and the appeal. `answer` comes from a
   * sign-in and holds the token to appeal, which lives in this function only.
   */
  function showAppeal(target, answer) {
    const token = answer.appealToken;
    const text = (key, values) => escapeHtml(t(key, values));
    const state = document.createElement('div');
    state.className = 'auth-form';
    state.tabIndex = -1;
    target.replaceWith(state);
    // "Your session has ended. Log in to continue."
    if (state.previousElementSibling?.matches('.callout')) state.previousElementSibling.remove();
    // Other ways to log in do not help here.
    while (state.nextElementSibling) state.nextElementSibling.remove();
    const heading = $('main h1');
    if (heading) heading.textContent = t('public.appeal.banned');

    function draw(appeal, message = '') {
      const STATES = {
        open: ['public.appeal.open', { date: formatDateTime(numeric(appeal?.filedAtUnix) * 1000) }],
        accepted: ['public.appeal.accepted'],
        rejected: ['public.appeal.rejected']
      };
      const [key, values] = STATES[appeal?.status] || ['public.appeal.open', { date: '' }];
      state.innerHTML = `<p>${escapeHtml(banText(answer))}</p>
        <p>${text('public.appeal.checks')}</p>
        ${appeal ? `<div class="callout" role="status"><p>${text(key, values)}</p>${appeal.decisionReason ? `<p>${text('public.appeal.reason', { reason: appeal.decisionReason })}</p>` : ''}</div>
          ${appeal.status === 'open' ? `<button type="button" class="secondary wide" data-refresh>${text('public.appeal.refresh')}</button>` : ''}
          ${message ? `<p class="form-feedback" role="status">${escapeHtml(message)}</p>` : ''}`
        : token ? `<form method="post" class="auth-form" novalidate><div class="field"><label for="appeal-text">${text('public.appeal.text')}</label><textarea id="appeal-text" name="text" rows="7" maxlength="2000" required aria-describedby="appeal-text-hint appeal-text-error"></textarea><p class="field-hint" id="appeal-text-hint">${text('public.appeal.hint')}</p><p class="field-error" id="appeal-text-error" hidden></p></div><button type="submit" class="wide">${text('public.appeal.send')}</button>${FORM_FEEDBACK}</form>` : ''}
        <p class="auth-switch"><a href="/login">${text('public.back_to_login')}</a></p>`;
      const form = $('form', state);
      if (form) onSubmit(form, t('public.appeal.sending'), async () => {
        const answered = await api('/api/appeals', { method: 'POST', body: jsonBody({ token, text: form.elements.text.value.trim() }) });
        draw(answered.appeal);
        state.focus();
      });
      const refresh = $('[data-refresh]', state);
      refresh?.addEventListener('click', () => withButtonLock(refresh, async () => {
        try {
          const answered = await api('/api/appeals/status', { method: 'POST', body: jsonBody({ token }) });
          const same = answered.appeal?.status === 'open';
          draw(answered.appeal, same ? t('public.appeal.still_open') : '');
        } catch (error) { draw(appeal, error.message); }
        ($('[data-refresh]', state) || state).focus();
      }));
    }
    draw(answer.appeal);
    state.focus();
  }

  /** After a sign-in at a provider the page itself brings the answer, once. */
  registerView('appeal', (root) => {
    const answer = JSON.parse(root.dataset.ban);
    root.removeAttribute('data-ban');
    window.history.replaceState(null, '', '/appeal');
    showAppeal(root, answer);
  });

