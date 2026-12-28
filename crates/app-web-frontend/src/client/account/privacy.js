  // --- Privacy: data, requests, consent (PRV, ADS-006) ----------------------

  const PRIVACY_CHANNELS = ['email', 'in_app', 'push', 'sms'];
  const PRIVACY_CATEGORIES = ['marketing', 'product_updates', 'gameplay_digest', 'security', 'transactional'];
  /** What the API wants to read before it does these. The player confirms in a dialog. */
  const PRIVACY_PHRASES = { restriction: 'RESTRICT MY ACCOUNT', erasure: 'ERASE MY ACCOUNT', correction: 'APPLY MY CORRECTIONS', cancel: 'CANCEL REQUEST' };
  const PRIVACY_TONES = { completed: 'good', rejected: 'danger', failed: 'danger', cancelled: '', cooling_off: 'warn', blocked_legal_hold: 'warn' };
  const privacyDate = (unix) => formatDateTime(numeric(unix) * 1000);
  /** A word of the API in the language of the page, or as it is. */
  const privacyWord = (group, word) => texts[`account.privacy.${group}.${word}`] || pretty(word);
  const privacyStatus = (status) => statusChip(privacyWord('status', status), PRIVACY_TONES[status] || '');

  /** Fetches the files themselves; much data comes in several. */
  async function privacyDownload(requestId) {
    const path = `/api/privacy/requests/${encodeURIComponent(requestId)}`;
    const grant = await withIdentity(() => api(`${path}/delivery`, { method: 'POST' }), '/account/privacy');
    if (!grant) return false;
    for (const part of grant.parts) await privacyFile(requestId, path, part, grant);
    return true;
  }

  /** A refusal is a readable error, not a saved file. */
  async function privacyFile(requestId, path, part, grant) {
    let response;
    try {
      response = await fetch(`${apiPrefix}${path}/download?part=${part}`, {
        method: 'POST',
        credentials: 'same-origin',
        headers: { Accept: 'application/json', 'x-privacy-delivery-token': grant.token }
      });
    } catch (_) { throw requestError(0, navigator.onLine ? 'unreachable' : 'offline'); }
    if (!response.ok) {
      const payload = await response.json().catch(() => null);
      throw requestError(response.status, payload?.code, payload?.error, numeric(response.headers.get('retry-after')), payload);
    }
    const name = /filename="([A-Za-z0-9._-]+)"/.exec(response.headers.get('content-disposition') || '');
    saveFile(await response.blob(), name?.[1] || `universus-data-export-${requestId}-${part}.json`);
  }

  function privacyRequestHtml(request) {
    const text = (key, values) => escapeHtml(t(key, values));
    const notes = [];
    if (request.legalHoldActive) notes.push(text('account.privacy.hold'));
    if (request.status === 'cooling_off' && request.coolingOffUntilUnix) notes.push(text('account.privacy.cooling', { date: privacyDate(request.coolingOffUntilUnix) }));
    if (request.completedAtUnix) notes.push(text('account.privacy.completed', { date: privacyDate(request.completedAtUnix) }));
    let download = '';
    if (request.requestType === 'export' && request.export?.expired) notes.push(text('account.privacy.export_expired'));
    else if (request.requestType === 'export' && request.export?.ready) {
      notes.push(text('account.privacy.export_ready', { date: privacyDate(request.export.expiresAtUnix) }));
      if (request.export.deliveryAvailable) download = `<button type="button" data-download="${escapeHtml(request.id)}">${text('account.privacy.download')}</button>`;
      else notes.push(text('account.privacy.export_unavailable'));
    }
    return `<li class="request" data-request="${escapeHtml(request.id)}"><div class="panel-heading"><h3>${escapeHtml(privacyWord('type', request.requestType))} <small>${text('account.privacy.requested', { date: privacyDate(request.requestedAtUnix) })}</small></h3>${privacyStatus(request.status)}</div>
      ${notes.map((note) => `<p>${note}</p>`).join('')}
      <div class="button-row">${download}${request.cancellationAllowed ? `<button type="button" class="secondary" data-cancel-request="${escapeHtml(request.id)}" data-version="${escapeHtml(request.version)}">${text('account.privacy.cancel')}</button>` : ''}<button type="button" class="link-button" data-timeline="${escapeHtml(request.id)}" aria-expanded="false">${text('account.privacy.timeline')}</button></div>
      <ol class="timeline" data-steps hidden></ol>${FORM_FEEDBACK}</li>`;
  }

  const timelineHtml = (timeline) => timeline.map((event) => `<li><strong>${escapeHtml(privacyWord('status', event.toStatus))}</strong> <small>${escapeHtml(privacyDate(event.createdAtUnix))} · ${escapeHtml(privacyWord('actor', event.actorType))}</small></li>`).join('');

  /** The same key again if an answer was lost, so that no request is made twice. */
  function privacyKey(root, type) {
    root._privacyKeys ||= {};
    root._privacyKeys[type] ||= `self-service-${type}-${globalThis.crypto?.randomUUID?.() || `${Date.now()}-${Math.random().toString(36).slice(2)}`}`;
    return root._privacyKeys[type];
  }

  async function loadPrivacy(root) {
    loading(root, t('account.loading'));
    let requests;
    let consents;
    let communications;
    let restriction;
    let links;
    try {
      [requests, consents, communications, restriction, links] = await Promise.all([
        api('/api/privacy/requests?limit=50'), api('/api/privacy/consents'), api('/api/privacy/communications'),
        api('/api/privacy/restriction'), api('/api/auth/oauth/links')
      ]);
    } catch (error) { return failure(root, error, () => loadPrivacy(root)); }
    // A different tab may already have replaced this form during the requests.
    if (!root.isConnected) return;
    const backupDays = root.closest('[data-backup-days]').dataset.backupDays;
    const text = (key, values) => escapeHtml(t(key, values));
    const { hasPassword } = links;
    const policyVersion = consents.currentPolicyVersion;
    const consentOf = (purpose, channel) => consents.consents.find((consent) => consent.purpose === purpose && consent.channel === channel);
    const isGiven = (consent) => consent?.status === 'granted' && consent.policyVersion === policyVersion && (!consent.expiresAtUnix || consent.expiresAtUnix > serverNow() / 1000);
    const analytics = consentOf('analytics', 'all');
    const counts = consentOf('page_counts', 'all');
    const countsOn = consents.pageCountsEnabled ?? (counts ? isGiven(counts) : !analytics || isGiven(analytics));
    const communication = (channel, category) => communications.find((item) => item.channel === channel && item.category === category);
    const channelName = (channel) => t(`account.privacy.channel.${channel}`);
    const categoryName = (category) => t(`account.privacy.category.${category}`);
    const marketing = (channel) => {
      const own = consentOf('marketing', channel);
      return switchRow({ label: channelName(channel), detail: own ? t(isGiven(own) ? 'account.privacy.given' : 'account.privacy.not_given', { date: privacyDate(own.collectedAtUnix) }) : t('account.privacy.never_asked'), checked: isGiven(own || consentOf('marketing', 'all')), data: { consent: channel, version: own?.version || 0 } });
    };
    const message = (channel, category) => {
      const item = communication(channel, category);
      if (!item) return '';
      return `<input type="checkbox" data-message="${channel}:${category}" data-version="${escapeHtml(item.version)}"${item.enabled ? ' checked' : ''}${item.essential ? refusal(t('account.notify.mandatory')) : ''} aria-label="${escapeHtml(`${categoryName(category)}: ${channelName(channel)}`)}">`;
    };

    root.innerHTML = `${restriction.active ? `<section class="panel is-restricted"><h2>${text('account.privacy.restricted')}</h2><p>${text('account.privacy.restricted_text', { date: privacyDate(restriction.restrictedAtUnix) })}</p>${restriction.releaseAllowed ? `<div class="button-row"><button type="button" data-release>${text('account.privacy.release')}</button></div>` : `<p>${text('account.privacy.release_not')}</p>`}${FORM_FEEDBACK}</section>` : ''}
      <section class="panel" id="requests"><h2>${text('account.privacy.requests')}</h2>${requests.length ? `<ul class="requests">${requests.map(privacyRequestHtml).join('')}</ul>` : emptyState(t('account.privacy.no_requests'))}</section>
      <div class="columns privacy-actions">
        <form method="post" class="panel" data-kind="export" id="privacy-export" novalidate><h2>${text('account.privacy.export')}</h2><p>${text('account.privacy.export_text')}</p><button type="submit">${text('account.privacy.export_do')}</button>${FORM_FEEDBACK}</form>
        <form method="post" class="panel" data-kind="correction" id="correct" novalidate><h2>${text('account.privacy.correct')}</h2><p>${text('account.privacy.correct_text')}</p><div class="stacked-form">
          ${accountField({ id: 'correct-username', label: t('account.privacy.new_username'), attributes: 'type="text" name="username" minlength="3" maxlength="32" pattern="[A-Za-z0-9_\\-]+" autocomplete="off" spellcheck="false"' })}
          ${accountField({ id: 'correct-email', label: t('account.email.new'), attributes: 'type="email" name="email" maxlength="254" autocomplete="off" spellcheck="false"' })}
          ${accountField({ id: 'correct-phone', label: t('account.privacy.new_phone'), hint: t('account.phone.number_hint'), attributes: 'type="tel" name="phone" maxlength="30" autocomplete="off"' })}
          <div class="field field-check"><input type="checkbox" id="correct-clear" name="clear"><label for="correct-clear">${text('account.privacy.clear_phone')}</label></div></div>
          <button type="submit">${text('account.privacy.correct_do')}</button>${FORM_FEEDBACK}</form>
        ${restriction.active ? '' : `<form method="post" class="panel" data-kind="restriction" novalidate><h2>${text('account.privacy.restrict')}</h2><p>${text('account.privacy.restrict_text')}</p><button type="submit" class="secondary">${text('account.privacy.restrict_do')}</button>${FORM_FEEDBACK}</form>`}
        <form method="post" class="panel" data-kind="erasure" id="privacy-erasure" novalidate><h2>${text('account.privacy.erase')}</h2><p>${text('account.privacy.erase_text')}</p><p>${text('account.privacy.backups', { days: backupDays })}</p>${hasPassword ? `<div class="stacked-form">${currentPasswordField('erase-password')}</div>` : `<p>${text('account.privacy.erase_provider')}</p>`}<button type="submit" class="danger">${text('account.privacy.erase_do')}</button>${FORM_FEEDBACK}</form>
      </div>
      <section class="panel" id="ads"><h2>${text('account.privacy.ads')}</h2><div data-ad-consent></div></section>
      <section class="panel" id="analytics"><h2>${text('account.privacy.analytics')}</h2><p>${text('account.privacy.analytics_text')}</p>
        <p>${text(countsOn ? 'account.privacy.counts_on' : 'account.privacy.counts_off')}</p>
        <div class="button-row"><button type="button" class="secondary" data-counts="${countsOn ? 'withdrawn' : 'granted'}">${text(countsOn ? 'account.privacy.withdraw' : 'account.privacy.allow')}</button></div>
        ${isGiven(analytics) ? `<p>${text('account.privacy.linked')}</p><button type="button" class="secondary" data-analytics="withdrawn">${text('account.privacy.withdraw')}</button>` : ''}${FORM_FEEDBACK}</section>
      <section class="panel" id="messages"><h2>${text('account.privacy.messages')}</h2><p>${text('account.privacy.messages_text')}</p>
        ${dataTable({ caption: t('account.privacy.messages_caption'), columns: [
          { label: t('account.notify.kind'), html: (category) => `${escapeHtml(categoryName(category))}${communication('email', category)?.essential ? ` <small>${text('account.notify.mandatory')}</small>` : ''}` },
          ...PRIVACY_CHANNELS.map((channel) => ({ label: channelName(channel), html: (category) => message(channel, category) }))
        ], rows: PRIVACY_CATEGORIES })}
        <h3>${text('account.privacy.marketing')}</h3><p>${text('account.privacy.marketing_text')}</p><div class="switch-grid">${PRIVACY_CHANNELS.map(marketing).join('')}</div></section>`;
    $('table', root).classList.add('channel-table');
    finish(root);
    takeProviderResult();
    adConsentControl($('[data-ad-consent]', root));
    // Reopening a form after a save must not jump back to the original link.
    const frame = root.closest('.settings-frame');
    if (window.location.hash && !frame.dataset.fragmentShown) {
      const target = document.getElementById(window.location.hash.slice(1));
      if (target && root.contains(target)) {
        frame.dataset.fragmentShown = 'true';
        target.scrollIntoView();
      }
    }

    const reopen = (key) => reopenView(root, loadPrivacy, t(key));
    const withPanel = (button, task) => button?.addEventListener('click', () => {
      const panel = button.closest('.request, .panel');
      withButtonLock(button, async () => {
        feedback(panel, '');
        try { await task(panel); } catch (error) { feedback(panel, error.message, true); }
      });
    });

    withPanel($('[data-release]', root), async () => {
      if (!await confirmAction({ title: t('account.privacy.release'), text: t('account.privacy.release_text'), confirm: t('account.privacy.release') })) return;
      const lifted = await withIdentity(async () => { await api('/api/privacy/restriction/release', { method: 'POST' }); return true; }, '/account/privacy');
      // It ends every session, this one too.
      if (lifted) await logOut();
    });
    withPanel($('[data-counts]', root), async () => {
      const status = $('[data-counts]', root).dataset.counts;
      await api('/api/privacy/consents/all', { method: 'PUT', body: jsonBody({ purpose: 'page_counts', status, policyVersion, expectedVersion: counts?.version || 0, confirmed: status === 'granted' }) });
      startView.countsDisabled = status === 'withdrawn';
      reopen('account.saved');
    });
    withPanel($('[data-analytics]', root), async () => {
      const { analytics: status } = $('[data-analytics]', root).dataset;
      await api('/api/privacy/consents/all', { method: 'PUT', body: jsonBody({ purpose: 'analytics', status, policyVersion, expectedVersion: analytics?.version || 0, confirmed: status === 'granted' }) });
      reopen('account.saved');
    });

    $$('[data-download]', root).forEach((button) => withPanel(button, async (panel) => {
      if (await privacyDownload(button.dataset.download)) feedback(panel, t('account.privacy.downloaded'));
    }));
    $$('[data-cancel-request]', root).forEach((button) => withPanel(button, async () => {
      if (!await confirmAction({ title: t('account.privacy.cancel_title'), text: t('account.privacy.cancel_text'), confirm: t('account.privacy.cancel') })) return;
      await api(`/api/privacy/requests/${encodeURIComponent(button.dataset.cancelRequest)}/cancel`, { method: 'POST', body: jsonBody({ expectedVersion: Number(button.dataset.version), confirmation: PRIVACY_PHRASES.cancel }) });
      reopen('account.privacy.cancelled');
    }));
    $$('[data-timeline]', root).forEach((button) => withPanel(button, async (panel) => {
      const steps = $('[data-steps]', panel);
      if (steps.hidden) {
        const { timeline } = await api(`/api/privacy/requests/${encodeURIComponent(button.dataset.timeline)}`);
        steps.innerHTML = timelineHtml(timeline);
      }
      steps.hidden = !steps.hidden;
      button.setAttribute('aria-expanded', String(!steps.hidden));
    }));

    function corrections(form) {
      const { username, email, phone, clear } = form.elements;
      const changes = {};
      if (username.value.trim()) changes.username = username.value.trim();
      if (email.value.trim()) changes.email = email.value.trim();
      if (clear.checked) changes.phoneNumber = null;
      else if (phone.value.trim()) changes.phoneNumber = phone.value.replace(/[\s().\/-]/g, '');
      if (clear.checked && phone.value.trim()) throw new Error(t('account.privacy.phone_both'));
      if (!Object.keys(changes).length) throw new Error(t('account.privacy.correct_nothing'));
      return changes;
    }
    $$('form[data-kind]', root).forEach((form) => {
      const requestType = form.dataset.kind;
      onSubmit(form, '', async () => {
        const changes = requestType === 'correction' ? corrections(form) : undefined;
        const ask = { restriction: 'restrict', erasure: 'erase' }[requestType];
        if (ask && !await confirmAction({ title: t(`account.privacy.${ask}_title`), text: t(`account.privacy.${ask}_confirm`), confirm: t(`account.privacy.${ask}_do`), danger: true })) return;
        const password = form.elements.current?.value;
        feedback(form, t('public.forgot.progress'));
        try {
          const recorded = await withIdentity(() => api('/api/privacy/requests', { method: 'POST', body: jsonBody({ requestType, idempotencyKey: privacyKey(root, requestType), confirmation: PRIVACY_PHRASES[requestType], password, changes }) }), '/account/privacy');
          if (!recorded) return feedback(form, '');
        } catch (error) {
          if (error.code === 'privacy_password_incorrect') return codeRefused(form, form.elements.current, error);
          throw error;
        }
        reopen('account.privacy.recorded');
      });
    });

    $$('[data-consent]', root).forEach((input) => onSwitch(input, async (on) => {
      const saved = await api(`/api/privacy/consents/${encodeURIComponent(input.dataset.consent)}`, { method: 'PUT', body: jsonBody({ status: on ? 'granted' : 'withdrawn', policyVersion, expectedVersion: Number(input.dataset.version), confirmed: on }) });
      input.dataset.version = saved.version;
      $('small', input.closest('label')).textContent = t(on ? 'account.privacy.given' : 'account.privacy.not_given', { date: privacyDate(saved.collectedAtUnix) });
    }));
    $$('[data-message]', root).forEach((input) => onSwitch(input, async (on) => {
      const [channel, category] = input.dataset.message.split(':');
      const saved = await api(`/api/privacy/communications/${encodeURIComponent(channel)}/${encodeURIComponent(category)}`, { method: 'PUT', body: jsonBody({ enabled: on, expectedVersion: Number(input.dataset.version) }) });
      input.dataset.version = saved.version;
    }));
  }

