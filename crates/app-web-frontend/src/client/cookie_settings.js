  // Only names leave this function. The cookie getter returns one opaque header;
  // skip directly to each delimiter and never parse, store or render a value.
  function scanBrowserNames() {
    const found = [];
    const blocked = [];
    const scan = (source, collect) => {
      const names = new Set();
      try { collect(names); } catch (_) { blocked.push(source); }
      for (const name of names) found.push({ source, name });
    };
    scan('cookie', names => {
      for (const match of document.cookie.matchAll(/(?:^|;)\s*([^;=\s]+)=/g)) names.add(match[1]);
    });
    for (const area of ['sessionStorage', 'localStorage']) scan(area, names => {
      const storage = window[area];
      const length = storage.length;
      for (let i = 0; i < length; i += 1) {
        const name = storage.key(i);
        if (name !== null) names.add(name);
      }
    });
    return { found, blocked };
  }

  function cookieInventory(dialog, onScan) {
    const label = key => escapeHtml(t(key));
    const area = { cookie: 'shell.cookie.cookies', sessionStorage: 'shell.cookie.tab', localStorage: 'shell.cookie.local' };
    const types = { required: 'shell.cookie.required', preference: 'shell.cookie.preferences', other: 'shell.cookie.unknown' };
    const server = [
      ['universus_token', 'shell.cookie.login'], ['universus_refresh', 'shell.cookie.renew'],
      ['universus_lang', 'shell.language.label'], ['universus_oauth', 'shell.cookie.oauth'],
      ['universus_assistant', 'shell.cookie.assistant'], ['universus_view', 'shell.cookie.staff']
    ];
    // Match exact names in their intended area. Never infer consent from presence.
    const known = new Map([
      ['cookie:universus_session_mark', ['required', 'shell.cookie.mark']],
      ['cookie:universus_session_ends', ['required', 'shell.cookie.expiry']],
      ...['', '__Host-'].flatMap(prefix => [
        [`cookie:${prefix}universus_motion`, ['preference', 'shell.cookie.motion']],
        [`cookie:${prefix}universus_daytime`, ['preference', 'shell.cookie.daytime']]
      ]),
      ['sessionStorage:universus.staff-view-tab', ['required', 'shell.cookie.staff']],
      ['localStorage:universus.addresses', ['preference', 'gameplay.galaxy.addresses']],
      ['localStorage:universus.device-security', ['preference', 'account.device.title']],
      ['localStorage:universus.last-input', ['required', 'account.device.logout']],
      ['sessionStorage:universus.shop-return', ['required', 'page.shop']],
      ['sessionStorage:universus.page-again', ['required', 'shell.cookie.retry']],
      ['sessionStorage:universus.language', ['preference', 'shell.language.label']],
      ['sessionStorage:universus.language-synced', ['preference', 'shell.cookie.sync']],
      ['sessionStorage:universus.language-change', ['preference', 'shell.cookie.resume']],
      ['sessionStorage:universus.quick-start', ['preference', 'shell.tour.title']],
      ['sessionStorage:universus.homeworld', ['preference', 'shell.cookie.map']],
      ['sessionStorage:universus.sidebar', ['preference', 'shell.nav.main']],
      ['sessionStorage:universus.colony', ['preference', 'shell.cookie.colony']]
    ]);
    const options = choices => Object.entries(choices).map(([value, key]) => `<option value="${value}">${label(key)}</option>`).join('');
    const row = (name, purpose, tag = '') => `<li><div><bdi dir="ltr">${escapeHtml(name)}</bdi><span>${label(purpose)}</span></div>${tag}</li>`;
    const root = $('[data-inventory]', dialog);
    root.innerHTML = `
      <div class="cookie-toolbar"><h3>${label('shell.cookie.inventory')}</h3>
        <button type="button" class="secondary compact-button" data-rescan>${label('shell.cookie.scan')}</button></div>
      <p>${label('shell.cookie.scope')}</p>
      <div class="cookie-filters">
        <label>${label('shell.cookie.search')}<input type="search" autocomplete="off" maxlength="160" data-cookie-search></label>
        <label>${label('shell.cookie.source')}<select data-cookie-source>${options({ '': 'shell.cookie.all', ...area })}</select></label>
        <label>${label('shell.cookie.kind')}<select data-cookie-kind>${options({ '': 'shell.cookie.all', ...types })}</select></label>
      </div>
      <p role="status" data-cookie-total></p><ul class="cookie-list" data-cookie-list></ul>
      <details><summary>${label('shell.cookie.declared')}</summary><p>${label('shell.cookie.http')}</p>
        <ul class="cookie-list">${server.map(([name, purpose]) => row(name, purpose)).join('')}</ul>
      </details>`;
    const search = $('[data-cookie-search]', root);
    const source = $('[data-cookie-source]', root);
    const kind = $('[data-cookie-kind]', root);
    let snapshot;
    function render() {
      const query = search.value.trim().toLowerCase();
      const items = snapshot.found.filter(item => (!source.value || source.value === item.source) &&
        (!kind.value || kind.value === item.type) && item.name.toLowerCase().includes(query));
      const unavailable = snapshot.blocked.map(key => t(area[key])).join(', ');
      const count = t('shell.cookie.total', { shown: Math.min(100, items.length), total: snapshot.found.length });
      $('[data-cookie-total]', root).textContent = [count, unavailable && t('shell.cookie.unavailable', { areas: unavailable })].filter(Boolean).join(' ');
      $('[data-cookie-list]', root).innerHTML = items.slice(0, 100).map(item =>
        row(item.name, item.purpose, `<small>${label(area[item.source])} · ${label(types[item.type])}</small>`)).join('');
    }
    function refresh() {
      snapshot = scanBrowserNames();
      onScan(snapshot);
      for (const item of snapshot.found) {
        [item.type, item.purpose] = known.get(`${item.source}:${item.name.replace(/^universus\.addresses\.\d+\.\d+$/, 'universus.addresses')}`) || ['other', 'shell.cookie.unknown'];
      }
      render();
    }
    search.addEventListener('input', render);
    source.addEventListener('change', render);
    kind.addEventListener('change', render);
    $('[data-rescan]', root).addEventListener('click', refresh);
    refresh();
    return refresh;
  }

  // Account consent lives on the server, independently of the browser inventory.
  async function cookiePageCounts(target) {
    const label = key => escapeHtml(t(key));
    try {
      const state = await api('/api/privacy/consents');
      if (!target.isConnected) return;
      const current = state.consents.find(item => item.purpose === 'page_counts' && item.channel === 'all');
      const on = state.pageCountsEnabled;
      if (typeof on !== 'boolean') { target.textContent = ''; return; }
      target.innerHTML = `<p>${label('account.privacy.analytics_text')}</p><div class="cookie-toolbar">
        <strong>${label(on ? 'account.privacy.counts_on' : 'account.privacy.counts_off')}</strong>
        <button type="button" class="secondary compact-button">${label(on ? 'account.privacy.withdraw' : 'account.privacy.allow')}</button></div>`;
      const button = $('button', target);
      button.addEventListener('click', () => withButtonLock(button, async () => {
        try {
          await api('/api/privacy/consents/all', { method: 'PUT', body: jsonBody({
            purpose: 'page_counts', status: on ? 'withdrawn' : 'granted', policyVersion: state.currentPolicyVersion,
            expectedVersion: current?.version || 0, confirmed: !on
          }) });
          startView.countsDisabled = on;
          await cookiePageCounts(target);
          $('button', target)?.focus();
        } catch (error) { failure(target, error, () => cookiePageCounts(target)); }
      }));
    } catch (error) { failure(target, error, () => cookiePageCounts(target)); }
  }

  function openCookieSettings() {
    const staff = Boolean(meta('staff-view'));
    const player = Boolean($('#resource-bar')) && !staff && typeof adConsentControl === 'function';
    const languageMenu = $('.languages details');
    const sky = !staff && !player && $('.sky-pause');
    const label = key => escapeHtml(t(key));
    const dialog = document.createElement('dialog');
    dialog.className = 'cookie-settings';
    dialog.setAttribute('aria-labelledby', 'cookie-settings-title');
    dialog.innerHTML = `
      <div class="dialog-heading"><h2 id="cookie-settings-title">${label('shell.cookies')}</h2>
        <button type="button" class="tool" data-close aria-label="${label('shell.close')}">${icon('close')}</button>
      </div>
      <div class="cookie-body">
        <section><div class="cookie-toolbar"><h3>${label('shell.cookie.essential')}</h3>
          <strong class="cookie-fixed">${label('shell.cookie.required')}</strong></div><p>${label('shell.cookie.session')}</p></section>
        <section><h3>${label('shell.cookie.preferences')}</h3><p>${label('shell.cookie.remember')}</p>
          <div class="button-row">
            ${languageMenu ? `<button type="button" class="secondary compact-button" data-cookie-language>${label('shell.language.label')}</button>` : ''}
            ${player ? `<a href="/account/appearance" class="button secondary compact-button">${label('shell.appearance')}</a>` : ''}
            ${sky && !sky.hidden ? `<button type="button" class="secondary compact-button" data-cookie-sky>${escapeHtml(sky.textContent)}</button>` : ''}
            ${!staff && !accountMotion() ? `<button type="button" class="secondary compact-button" data-forget-motion hidden>${label('shell.cookie.forget')}</button>` : ''}
          </div>
          <p role="status" tabindex="-1" data-cookie-result></p>
        </section>
        ${player ? `<section><h3>${label('account.privacy.analytics')}</h3>
          ${$('#analytics [data-counts]') ? '' : `<div data-cookie-counts>${label('gameplay.loading')}</div>`}
          <a href="/account/privacy#analytics">${label('shell.restricted.action')}</a></section>
          <section><h3>${label('account.privacy.ads')}</h3><div data-cookie-ads>${label('gameplay.loading')}</div></section>` : ''}
        <section data-inventory></section>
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
    const motion = $('[data-cookie-sky]', dialog);
    const result = $('[data-cookie-result]', dialog);
    const motionKey = window.location.protocol === 'https:' ? '__Host-universus_motion' : 'universus_motion';
    let readable;
    const refresh = cookieInventory(dialog, ({ found, blocked }) => {
      readable = !blocked.includes('cookie');
      if (motion) motion.textContent = sky.textContent;
      if (forget) forget.hidden = !found.some(item => item.source === 'cookie' && item.name === motionKey);
    });
    motion?.addEventListener('click', () => {
      sky.click();
      result.textContent = '';
      refresh();
    });
    forget?.addEventListener('click', () => {
      try { motionChoice.forget(); } catch (_) { /* Browser settings may prevent changes. */ }
      refresh();
      result.textContent = t(readable && forget.hidden ? 'shell.cookie.forgotten' : 'shell.cookie.blocked');
      result.focus();
    });
    openDialog(dialog);
    if (player) {
      adConsentControl($('[data-cookie-ads]', dialog));
      const counts = $('[data-cookie-counts]', dialog);
      if (counts) cookiePageCounts(counts);
    }
  }

  $('[data-cookie-settings]')?.addEventListener('click', openCookieSettings);
  // A consent change in the footer must also update an open Privacy page.
  document.addEventListener('universus:ad-consent', ({ detail }) => {
    const panel = $('#ads [data-ad-consent]');
    if (panel && detail.source !== panel && typeof adConsentControl === 'function') adConsentControl(panel);
  });
