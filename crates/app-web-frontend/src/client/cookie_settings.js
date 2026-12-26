  // Session cookies and the language cookie are managed by the server.
  // Change preferences through the same controls that set them.
  function openCookieSettings() {
    const player = Boolean($('#resource-bar')) && !meta('staff-view') && typeof adConsentControl === 'function';
    const languageMenu = $('.languages details');
    const label = (key) => escapeHtml(t(key));
    let remembered = false;
    try { remembered = !accountMotion() && Boolean(motionChoice.get()); } catch (_) { /* Cookies blocked */ }
    const dialog = document.createElement('dialog');
    dialog.setAttribute('aria-labelledby', 'cookie-settings-title');
    dialog.innerHTML = `
      <div class="dialog-heading"><h2 id="cookie-settings-title">${label('shell.cookies')}</h2>
        <button type="button" class="tool" data-close aria-label="${label('shell.close')}">${icon('close')}</button>
      </div>
      <div class="stacked-form">
        <section><h3>${label('shell.cookie.essential')}</h3><p>${label('shell.cookie.session')}</p></section>
        <section><h3>${label('shell.cookie.preferences')}</h3><p>${label('shell.cookie.remember')}</p>
          <div class="button-row">
            ${languageMenu ? `<button type="button" class="secondary compact-button" data-cookie-language>${label('shell.language.label')}</button>` : ''}
            ${player ? `<a href="/account/appearance" class="button secondary compact-button">${label('shell.appearance')}</a>` : ''}
            ${remembered ? `<button type="button" class="secondary compact-button" data-forget-motion>${label('shell.cookie.forget')}</button>` : ''}
          </div>
          <p role="status" tabindex="-1" data-cookie-result></p>
        </section>
        ${player ? `<section><h3>${label('account.privacy.ads')}</h3><div data-cookie-ads>${label('gameplay.loading')}</div></section>
          <a href="/account/privacy#analytics">${label('account.privacy.analytics')}</a>` : ''}
        <div class="button-row"><a href="/privacy-policy">${label('shell.privacy')}</a>
          <a href="/impressum">${label('page.impressum')}</a></div>
      </div>`;
    document.body.append(dialog);
    dialog.addEventListener('close', () => dialog.remove(), { once: true });
    $('[data-cookie-language]', dialog)?.addEventListener('click', () => {
      dialog.close();
      languageMenu.open = true;
      ($('button[aria-current]', languageMenu) || $('button[lang]', languageMenu))?.focus();
    });
    const forget = $('[data-forget-motion]', dialog);
    forget?.addEventListener('click', () => {
      const result = $('[data-cookie-result]', dialog);
      try {
        motionChoice.forget();
        forget.hidden = !motionChoice.get();
      } catch (_) { /* Browser settings may prevent changes. */ }
      result.textContent = t(forget.hidden ? 'shell.cookie.forgotten' : 'shell.cookie.blocked');
      result.focus();
    });
    openDialog(dialog);
    if (player) adConsentControl($('[data-cookie-ads]', dialog));
  }

  $('[data-cookie-settings]')?.addEventListener('click', openCookieSettings);
  // A consent change in the footer must also update an open Privacy page.
  document.addEventListener('universus:ad-consent', ({ detail }) => {
    const panel = $('#ads [data-ad-consent]');
    if (panel && detail.source !== panel && typeof adConsentControl === 'function') adConsentControl(panel);
  });
