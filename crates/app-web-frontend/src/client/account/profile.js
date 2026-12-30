  // --- Settings: who the player is, language, household ---------------------

  async function loadAccountAvatars(panel) {
    const result = await captureApi('/api/shop-enhanced/my-cosmetics', { fresh: true });
    if (!panel.isConnected) return;
    if (!result.ok) {
      failure(panel, new Error(result.error), () => loadAccountAvatars(panel));
      return;
    }
    const pictures = result.value.filter(item => item.kind === 'avatar');
    const current = pictures.find(item => item.worn);
    const alternatives = pictures.filter(item => !item.worn)
      .sort((a, b) => cosmeticName(a).localeCompare(cosmeticName(b), language));
    const portrait = item => {
      const active = item === current;
      const name = escapeHtml(item ? cosmeticName(item) : t('shell.avatar.default'));
      const preview = item ? `<button type="button" class="thing-link" data-thing="p-${escapeHtml(item.code)}" aria-haspopup="dialog">${shopArt(item.code, 'cosmetic')}<strong>${name}</strong></button>
        <span class="order-about" hidden>${escapeHtml(cosmeticAbout(item))}</span>` : `<span class="default-portrait">${icon('account')}<strong>${name}</strong></span>`;
      return `<tr${active ? ' class="account-portrait"' : ''}>
        <th scope="row">${preview}${item ? `<span class="portrait-meta">${rarityChip(item.rarity)}${cosmeticStock(item)}${item.obtainedAt ? `<small>${momentOf(item.obtainedAt)}</small>` : ''}</span>` : ''}</th>
        <td>${item ? wearControl(item) : statusChip(t('commerce.wear.on'), 'good')}</td>
      </tr>`;
    };
    panel.innerHTML = `${panelHead(t('shell.avatar.title'), pictures.length, `<a class="button secondary compact-button" href="/matrix-shop?kind=avatar">${escapeHtml(t('shell.avatar.browse'))}</a>`)}
      <p class="field-hint">${escapeHtml(t('shell.avatar.hint'))}</p>
      <table class="portrait-table" aria-label="${escapeHtml(t('shell.avatar.title'))}">
        <thead><tr><th scope="col">${escapeHtml(t('shell.avatar.title'))}</th><th scope="col">${escapeHtml(t('social.manage.actions'))}</th></tr></thead>
        <tbody>${portrait(current)}${alternatives.map(portrait).join('')}</tbody>
      </table>`;
    shell.setAvatar(current?.code);
    wireWearControls(panel, pictures, () => loadAccountAvatars(panel));
  }

  // A verified, revocable support request, never a change of login ownership.
  async function loadHandovers(panel) {
    if (!panel || meta('staff-view')) return;
    const path = '/api/support/handovers';
    const result = await captureApi(path, { fresh: true });
    if (!panel.isConnected || signedOut) return;
    if (!result.ok) {
      panel.hidden = false;
      return failure(panel, new Error(result.error), () => loadHandovers(panel));
    }
    const { enabled, requests, recipientDays, cooldownDays } = result.value;
    panel.hidden = !enabled && !requests.length;
    if (panel.hidden) return;
    const label = (key, values) => escapeHtml(t(key, values));
    const active = row => !row.revoked && !row.expired && row.valid;
    const waiting = requests.some(row => active(row) && (row.outgoing || row.accepted));
    const item = row => {
      const state = row.revoked ? t('account.handover.withdrawn')
        : row.expired || !row.valid ? t('account.handover.expired')
        : row.accepted ? t('account.handover.submitted', { id: row.caseId })
        : t('account.handover.waiting');
      const status = row.caseId && texts['social.support.' + row.status] ? ' · ' + label('social.support.' + row.status) : '';
      const history = row.caseId && row.outgoing ? ` <a href="/support">${label('page.support')}</a>` : '';
      const actions = active(row) ? `<span class="actions">
        ${enabled && !row.outgoing && !row.accepted ? `<button type="button" class="compact-button" data-handover="accept">${label('account.handover.accept')}</button>` : ''}
        <button type="button" class="secondary compact-button" data-handover="revoke">${label('account.handover.revoke')}</button></span>` : '';
      return `<li data-review-id="${escapeHtml(row.id)}"><span><strong dir="auto">${label(row.outgoing ? 'account.handover.to' : 'account.handover.from', { name: row.player })}</strong>
        <small>${escapeHtml(state)}${status}${history}${active(row) ? ' · ' + label('account.handover.expires', { date: formatDateTime(row.expiresAt * 1000) }) : ''}</small></span>${actions}</li>`;
    };
    panel.innerHTML = `<div class="button-row"><h2>${label('account.handover.title')}</h2>
      <button type="button" class="secondary compact-button" data-refresh-handover>${label('shell.view.refresh')}</button></div>
      <p>${label('account.handover.explain')}</p>
      <p class="field-hint">${label('account.handover.rules', { days: recipientDays, cooldown: cooldownDays })}</p>
      ${requests.length ? `<ul class="plain-list">${requests.map(item).join('')}</ul>` : ''}
      ${enabled && !waiting ? `<form class="stacked-form narrow-form" method="post" novalidate>
        ${accountField({ id: 'handover-player', label: t('account.handover.player'), attributes: 'type="text" name="player" required maxlength="32" autocomplete="off" spellcheck="false"' })}
        <button class="secondary" type="submit">${label('account.handover.offer')}</button>${FORM_FEEDBACK}</form>` : ''}`;
    $('[data-refresh-handover]', panel)?.addEventListener('click', event => withButtonLock(event.currentTarget, () => loadHandovers(panel)));
    async function change(body, name, confirm) {
      const accepted = await confirmAction({ title: t('account.handover.title'), text: t(body.action === 'revoke' ? 'account.handover.confirm_revoke' : 'account.handover.confirm', { name }), confirm });
      if (!accepted) return;
      const done = await withIdentity(() => api(path, { method: 'POST', body: jsonBody(body) }), '/account/settings');
      if (done) await loadHandovers(panel);
    }
    const form = $('form', panel);
    if (form) onSubmit(form, t('public.reset.progress'), () => {
      const player = form.elements.player.value.trim();
      return change({ action: 'offer', player }, player, t('account.handover.offer'));
    });
    $$('[data-handover]', panel).forEach(button => button.addEventListener('click', () => withButtonLock(button, async () => {
      const row = requests.find(request => String(request.id) === button.closest('[data-review-id]').dataset.reviewId);
      if (!row) return;
      try { await change({ action: button.dataset.handover, id: row.id }, row.player, button.textContent); }
      catch (error) { notify({ tone: 'danger', id: 'account', text: error.message }); }
    })));
  }

  async function loadAccount(root) {
    loading(root, t('account.loading'));
    let profile;
    let household;
    try { [profile, { household }] = await Promise.all([api('/api/account/profile'), api('/api/account/household')]); }
    catch (error) { return failure(root, error, () => loadAccount(root)); }
    const text = (key, values) => escapeHtml(t(key, values));
    const row = (label, value, link = '') => `<div><dt>${escapeHtml(label)}</dt><dd><span dir="auto">${escapeHtml(value)}</span> ${link}</dd></div>`;
    // The menu of languages is on every page.
    const languages = $$('.languages button[name="lang"]').map((button) => ({ tag: button.value, name: button.firstChild.textContent.trim() }));
    root.innerHTML = `<div class="columns account-identity">
      <section class="panel account-facts"><h2>${icon('account')}${text('account.profile.title')}</h2>
      <dl class="detail-list">
        ${row(t('public.field.username'),profile.username,`<a href="/account/privacy#correct">${text('account.profile.correct')}</a>`)}
        ${row(t('public.field.email'), profile.email, `<a href="/account/email">${text('account.change')}</a>`)}
        ${row(t('page.alliance'), profile.allianceTag || t('account.profile.no_alliance'))}
        ${row(t('account.profile.rank'), profile.rank ? formatNumber(profile.rank) : t('account.profile.no_rank'))}
        ${row(t('account.profile.number'), String(profile.id))}</dl>
        <div class="account-links"><a href="/players">${text('social.profile.bio')}</a>
          <a href="/account/notifications#browser-notifications">${icon('alerts')}${text('account.browser.title')}</a></div>
      </section>
      <section class="panel" data-account-avatars></section>
    </div>
    <div class="columns account-tools">
      <section class="panel language-panel"><form method="post" class="stacked-form" data-language novalidate>
        <label for="language" title="${text('account.language.text')}">${text('account.language.label')}</label>
        <div class="language-choice"><span class="locale-flag" lang="${escapeHtml(language)}" aria-hidden="true"></span>
          <select id="language" name="language" aria-describedby="language-hint">${languages.map(({ tag, name }) => `<option class="locale-flag" value="${escapeHtml(tag)}" lang="${escapeHtml(tag)}"${tag === language ? ' selected' : ''}>${escapeHtml(name)}</option>`).join('')}</select>
        </div>
        <button type="submit">${text('account.save')}</button>${FORM_FEEDBACK}
        <span class="sr-only" id="language-hint">${text('account.language.text')}</span></form></section>
      <section class="panel tour-settings" data-tour-settings hidden><h2>${text('shell.tour.title')}</h2><button type="button" class="secondary compact-button" data-tour-replay>${text('shell.tour.replay')}</button></section>
    </div>
      <section class="panel" id="sidebar-settings" hidden></section>
      <section class="panel" id="keyboard-navigation" hidden></section>
      <section class="panel" id="handover-reviews" hidden></section>
      <section class="panel account-household"><h2>${text('account.household.title')}</h2><p>${text('account.household.text')}</p>
        ${household.length ? `<ul class="plain-list">${household.map((person) => `<li><span><strong dir="auto">${escapeHtml(person.name)}</strong> <small>${text('account.household.since', { date: formatDateTime(person.declaredAtUnix * 1000) })}</small></span><button type="button" class="secondary compact-button" data-withdraw="${escapeHtml(person.name)}" aria-label="${text('account.household.withdraw_name', { name: person.name })}">${text('account.household.withdraw')}</button></li>`).join('')}</ul>` : emptyState(t('account.household.none'))}
        <form method="post" class="stacked-form narrow-form" data-household novalidate>${accountField({ id: 'household-name', label: t('account.household.name'), hint: t('account.household.hint'), attributes: 'type="text" name="name" required maxlength="32" autocomplete="off" spellcheck="false"' })}<button type="submit" class="secondary">${text('account.household.add')}</button>${FORM_FEEDBACK}</form></section>`;
    finish(root);
    if (typeof quickStart !== 'undefined') quickStart.settings($('[data-tour-settings]', root));
    keyboardNavigation.settings($('#keyboard-navigation', root));
    loadAccountAvatars($('[data-account-avatars]', root));
    loadHandovers($('#handover-reviews', root));
    const locale = $('#language', root);
    locale.addEventListener('change', () => {
      $('.language-choice > .locale-flag', root).lang = locale.value;
    });
    onSubmit($('[data-language]', root), t('public.reset.progress'), async (form) => {
      const chosen = form.elements.language.value;
      await api('/api/account/language', { method: 'PUT', body: jsonBody({ language: chosen }) });
      if (chosen === language) return reopenView(root, loadAccount, t('account.saved'));
      // Then the site itself, whose menu reloads the page in the new language.
      return $$('.languages button[name="lang"]').find((button) => button.value === chosen).click();
    });
    onSubmit($('[data-household]', root), t('public.reset.progress'), async (form) => {
      await api('/api/account/household', { method: 'POST', body: jsonBody({ name: form.elements.name.value.trim() }) });
      reopenView(root, loadAccount, t('account.saved'));
    });
    $$('[data-withdraw]', root).forEach((button) => button.addEventListener('click', () => withButtonLock(button, async () => {
      try {
        await api('/api/account/household', { method: 'DELETE', body: jsonBody({ name: button.dataset.withdraw }) });
        reopenView(root, loadAccount, t('account.saved'));
      } catch (error) { notify({ tone: 'danger', id: 'account', text: error.message }); }
    })));
  }

  // --- How the player hears of what ------------------------------------------

  const CHANNELS = ['inApp', 'sound', 'browser', 'email', 'sms'];

  // Column choices are saved independently of this device's permission. Never
  // request it from a bulk action or include mandatory in-game rows in counts.
  function channelColumns(section = "", title = "") {
    return `<fieldset class="channel-columns${section ? ' is-section' : ''}" data-channel-section="${escapeHtml(section)}">
      <legend>${escapeHtml(title || t('account.notify.columns'))}</legend>
      <div>${CHANNELS.map(channel => `<label><input type="checkbox" data-column="${channel}" disabled>
        <span>${escapeHtml(t('account.notify.' + channel))}</span><small></small></label>`).join('')}</div>
      ${section ? '' : `<p class="field-hint">${escapeHtml(t('account.notify.columns_hint'))}</p>`}${FORM_FEEDBACK}
    </fieldset>`;
  }

  function wireChannelColumns(root, rows, locked, save) {
    const controls = $$('.channel-columns [data-column]',root);
    let pending = false;
    function sync() {
      for (const input of controls) {
        const channel = input.dataset.column;
        const section = input.closest('.channel-columns').dataset.channelSection;
        const eligible = rows().filter(row => (!section || section === row.group) && (channel !== 'inApp' || !row.mandatory));
        const selected = eligible.filter(row=>row[channel]).length;
        input.checked = !!selected && selected === eligible.length;
        input.indeterminate = !!selected && !input.checked;
        input.disabled = pending || !!meta('staff-view') || !eligible.length || locked(channel);
        $('small',input.parentElement).textContent = selected + '/' + eligible.length;
      }
    }
    for (const input of controls) input.addEventListener('change',async()=>{
      if (pending || input.disabled) return;
      const change = { channel:input.dataset.column, enabled:input.checked };
      const group = input.closest('.channel-columns');
      if (group.dataset.channelSection) change.group = group.dataset.channelSection;
      const focused = document.activeElement === input;
      pending = true;
      group.setAttribute('aria-busy','true');
      controls.forEach(other=>{other.disabled=true;});
      try {
        await save(change);
        feedback(group,t('account.saved'));
      } catch(error) { feedback(group,error.message,true); }
      finally {
        pending = false;
        group.removeAttribute('aria-busy');
        sync();
        if (focused && document.activeElement === document.body && !input.disabled) input.focus({preventScroll:true});
      }
    });
    sync();
    return sync;
  }

  const notificationPresets = ['default', 'standard', 'essentials', 'balanced', 'everything', 'quiet'];

  function currentNotificationPreset(rows) {
    if (!rows.length) return 'custom';
    if (rows.every((row) => row.inherited)) return 'default';
    if (rows.some((row) => row.inherited)) return 'custom';
    return notificationPresets.slice(1).find((key) => rows.every((row) => {
      const urgent = ['under_attack', 'order_failed'].includes(row.type);
      const essential = urgent || row.group === 'system' || ['combat_report', 'joint_attack_invitation', 'private_message'].includes(row.type);
      const inApp = row.mandatory || (key === 'essentials' ? essential : key !== 'quiet');
      const sound = key === 'everything' || (key === 'balanced' && urgent);
      return row.inApp === inApp && row.sound === sound;
    })) || 'custom';
  }

  async function popupPreference(panel) {
    if (meta('staff-view')) return;
    const path = '/api/themes/user/preferences';
    const result = await captureApi(path, { fresh: true });
    if (!panel.isConnected || signedOut) return;
    panel.hidden = false;
    if (!result.ok) return failure(panel, new Error(result.error), () => popupPreference(panel));
    panel.innerHTML = switchRow({ label: t('account.notify.popup.title'), detail: t('account.notify.popup.hint'),
      data: { popup: 'bell' } }) +
      `<p class="field-hint" data-popup-source></p><button class="secondary compact-button" type="button" data-popup-reset>${escapeHtml(t('account.notify.popup.reset'))}</button>${FORM_FEEDBACK}`;
    const toggle = $('[data-popup]', panel);
    const reset = $('[data-popup-reset]', panel);
    let current = result.value;
    function paint() {
      toggle.checked = current.notificationPopupAllowed && current.notificationPopup;
      toggle.disabled = !current.notificationPopupAllowed;
      reset.hidden = !current.notificationPopupAllowed || current.notificationPopupInherited;
      reset.disabled = false;
      $('[data-popup-source]', panel).textContent = !current.notificationPopupAllowed ? t('account.notify.popup.disabled')
        : current.notificationPopupInherited ? t('account.notify.preset.default') : t('account.notify.popup.personal');
    }
    keyboardNavigation.apply(current);
    paint();
    async function save(notificationPopup) {
      if (toggle.disabled) return;
      const focused = document.activeElement;
      toggle.disabled = reset.disabled = true;
      try {
        current = await api(path, { method: 'PUT', body: jsonBody({ notificationPopup }) });
        if (signedOut) return;
        keyboardNavigation.apply(current);
        feedback(panel, t('account.saved'));
      } catch (error) {
        feedback(panel, error.message, true);
      } finally {
        paint();
        if (document.activeElement === document.body && panel.contains(focused)) {
          (reset.hidden ? toggle : focused).focus({ preventScroll: true });
        }
      }
    }
    toggle.addEventListener('change', () => save(toggle.checked));
    reset.addEventListener('click', () => save(null));
  }

  async function browserPreference(panel, policyChanged = () => {}) {
    if (meta('staff-view')) return;
    const result = await captureApi('/api/notifications/browser', { fresh: true });
    if (!panel.isConnected || signedOut) return;
    panel.hidden = false;
    if (!result.ok) return failure(panel, new Error(result.error), () => browserPreference(panel, policyChanged));
    let current = result.value;
    const text = key => escapeHtml(t(key));
    const toggle = (name, label) => switchRow({ label: t(label), data: { alert: name } });
    const compact = panel.hasAttribute('data-browser-compact');
    panel.innerHTML = `<div class="browser-bar">
      <div class="browser-heading">
        <span class="browser-emblem">${icon('alerts')}</span>
        <div><h2>${text('account.browser.title')}</h2><p id="device-status" data-device-status role="status"></p></div>
      </div>
      <div class="browser-actions">
        <label class="browser-master"><input type="checkbox" role="switch" data-alert="enabled" aria-label="${text('account.browser.enable')}" aria-describedby="device-status"><span></span></label>
        <button type="button" class="compact-button" data-device-request>${text('account.browser.request')}</button>
        ${compact ? `<a class="button secondary compact-button" href="/account/notifications#browser-notifications">${icon('adjust-output')}${text('page.account.settings')}</a>`
          : `<button type="button" class="secondary compact-button" data-device-test aria-describedby="device-status">${icon('m-transport')}${text('account.browser.test')}</button>`}
      </div>
    </div>
    ${FORM_FEEDBACK}
    <details class="browser-details"${compact ? '' : ' open'}>
      <summary>${icon('adjust-output')}${text('account.browser.options')}${icon('chevron')}</summary>
      <div class="browser-options">
        <div class="browser-switches">
          ${toggle('backgroundOnly', 'account.browser.background')}
          ${toggle('showPreview', 'account.browser.preview')}
          ${toggle('silent', 'account.browser.silent')}
        </div>
        <div class="browser-frequency">
          <label>${text('account.notify.priority')}<select data-alert="minPriority">
            ${[1,2,3,4,5].map(n => `<option value="${n}">${text('account.notify.priority_' + n)}</option>`).join('')}
          </select></label>
          <label>${text('account.browser.cooldown')}<input data-alert="cooldownSeconds" type="number" max="3600" step="1" required></label>
        </div>
      </div>
      <p class="field-hint" data-alert-policy></p>
      <button type="button" class="link-button" data-prompt-reset>${text('account.browser.reset')}</button>
    </details>
    <div class="browser-type-link"><p class="field-hint">${text('account.browser.hint')}</p>
      <a href="/notifications?tab=choices">${text('account.browser.types')}${icon('chevron')}</a>
    </div>`;
    const controls = $$('[data-alert]', panel);
    const request = $('[data-device-request]', panel);
    const test = $('[data-device-test]', panel);
    const reset = $('[data-prompt-reset]', panel);
    let busy = false;
    function paint() {
      const permission = browserAlerts.permission();
      const ready = current.allowed && current.enabled && permission === 'granted';
      panel.dataset.alertStatus = !current.allowed || ['denied','unsupported'].includes(permission) ? 'blocked' : ready ? 'ready' : 'off';
      $('[data-device-status]', panel).textContent = !current.allowed ? t('account.browser.disabled')
        : !current.enabled && panel.dataset.alertStatus !== 'blocked' ? t('account.browser.off')
        : t(`account.browser.${permission}`);
      const policy = current.allowed ? [t('account.browser.policy', {
        priority: t('account.notify.priority_' + current.priorityFloor), seconds: current.minCooldownSeconds
      }), !current.previewAllowed && t('account.browser.private'), !current.promptAllowed && t('account.browser.no_prompt')] : [t('account.browser.disabled')];
      $('[data-alert-policy]', panel).textContent = policy.filter(Boolean).join(' ');
      for (const control of controls) {
        const name = control.dataset.alert;
        control.disabled = busy || !current.allowed;
        if (name === 'cooldownSeconds') {
          control.min = current.minCooldownSeconds;
          control.value = Math.max(current.minCooldownSeconds, current.cooldownSeconds);
        } else if (name === 'minPriority') {
          for (const option of control.options) option.disabled = Number(option.value) < current.priorityFloor;
          control.value = Math.max(current.priorityFloor, current.minPriority);
        } else {
          control.checked = current[name];
          if (name === 'enabled' && !current.enabled && ['denied','unsupported'].includes(permission)) control.disabled = true;
          if (name === 'showPreview' && !current.previewAllowed) {
            control.disabled = true;
            control.checked = false;
          }
        }
      }
      request.hidden = !current.enabled || permission !== 'default' || !current.allowed;
      if (test) test.hidden = !request.hidden;
      $('.browser-master span', panel).textContent = t(current.enabled ? 'account.browser.on' : 'account.browser.stopped');
      reset.hidden = !current.promptDismissed;
      request.disabled = busy || !current.allowed;
      reset.disabled = busy || !current.allowed || !current.promptAllowed;
      if (test) test.disabled = busy || !current.allowed || !current.enabled || permission !== 'granted';
    }
    function apply(settings) {
      current = settings;
      browserAlerts.apply(settings);
      policyChanged(settings.allowed);
      paint();
    }
    apply(current);
    async function change(control, body) {
      if (busy || control.disabled || signedOut) return;
      const focused = document.activeElement;
      busy = true;
      for (const input of [...controls, request, reset, test].filter(Boolean)) input.disabled = true;
      try {
        if (control === test) {
          test.dataset.pending = 'true';
          test.setAttribute('aria-busy','true');
          feedback(panel, t('account.loading'));
          const sent = await browserAlerts.test();
          return feedback(panel, t(sent ? 'account.browser.sent' : 'account.browser.failed'), !sent);
        }
        if (control === request || (body.enabled && browserAlerts.permission() !== 'granted')) {
          const allowed = await browserAlerts.request();
          if (!allowed || signedOut || !panel.isConnected) return feedback(panel, t('account.browser.failed'), true);
          if (control === request) return feedback(panel, t('account.browser.granted'));
        }
        if (body.enabled === false) body.promptDismissed = true;
        const saved = await api('/api/notifications/browser', { method: 'PUT', body: jsonBody(body) });
        if (signedOut) return;
        apply(saved);
        feedback(panel, t('account.saved'));
      } catch (error) {
        feedback(panel, error.message, true);
      } finally {
        if (control === test) {
          delete test.dataset.pending;
          test.removeAttribute('aria-busy');
        }
        busy = false;
        paint();
        if (document.activeElement === document.body && panel.contains(focused)) {
          (focused.hidden || focused.disabled ? panel : focused).focus({ preventScroll: true });
        }
      }
    }
    for (const input of controls) input.addEventListener('change', () => {
      if (!input.reportValidity()) return;
      change(input, { [input.dataset.alert]: input.type === 'checkbox' ? input.checked : Number(input.value) });
    });
    reset.addEventListener('click', () => change(reset, { promptDismissed: false }));
    request.addEventListener('click', () => change(request, {}));
    test?.addEventListener('click', () => change(test, {}));
  }

  async function loadChannels(root) {
    loading(root, t('account.loading'));
    let types;
    try { types = await api('/api/notifications/preferences'); }
    catch (error) { return failure(root, error, () => loadChannels(root)); }
    const text = (key, values) => escapeHtml(t(key, values));
    // A kind the site does not know yet has the server's own words.
    const nameOf = (type) => texts[`account.notify.type.${type.type}`] || type.description || pretty(type.type);
    const channelName = (channel) => t(`account.notify.${channel}`);
    const box = (type, channel) => {
      const fixed = type.mandatory && channel === 'inApp';
      return `<input type="checkbox" data-type="${escapeHtml(type.type)}" data-channel="${channel}"${type[channel] ? ' checked' : ''}${fixed ? refusal(t('tooltips.notice_fixed')) : ''} aria-label="${escapeHtml(`${nameOf(type)}: ${channelName(channel)}`)}">`;
    };
    const groups = [...new Set(types.map((type) => type.group))];
    const presetName = (key) => t(`account.notify.preset.${key}`);
    const presetLabel = (key) => key === 'default' ? `${presetName(key)} · ${presetName(types[0]?.defaultPreset || 'standard')}` : presetName(key);
    root.innerHTML = `<p class="lead">${text('account.notify.text')}</p>
      <section class="panel" id="notification-popup" tabindex="-1" hidden></section>
      <section class="panel" id="browser-notifications" tabindex="-1" hidden></section>
      <section class="panel">
        <fieldset aria-describedby="preset-hint">
          <legend>${text('account.notify.preset.title')}</legend>
          <p id="preset-hint" class="field-hint">${text('account.notify.preset.hint')}</p>
          <select id="notice-preset" aria-label="${text('account.notify.preset.title')}" aria-describedby="preset-hint">
            ${[...notificationPresets, 'custom'].map(key => `<option value="${key}"${key === 'custom' ? ' disabled' : ''}>${escapeHtml(presetLabel(key))}</option>`).join('')}
          </select>
        </fieldset>
        <p role="status" data-current-preset></p>
        <div class="button-row"><button type="button" class="primary" data-apply-preset disabled>${text('account.notify.preset.apply')}</button></div>
      </section><p class="field-hint">${text('account.notify.email_hint')} <a href="/account/privacy#messages">${text('page.account.privacy')}</a></p>${channelColumns()}${groups.map((group) => `<section class="panel">${channelColumns(group, texts[`account.notify.group.${group}`] || pretty(group))}${dataTable({
      caption: texts[`account.notify.group.${group}`] || pretty(group),
      columns: [
        { label: t('account.notify.kind'), html: (type) => `${escapeHtml(nameOf(type))}${type.mandatory ? ` <small>${text('account.notify.mandatory')}</small>` : ''}` },
        ...CHANNELS.map((channel) => ({ label: channelName(channel), html: (type) => box(type, channel) })),
        { label: t('account.notify.priority'), html: (type) => `<select data-type="${escapeHtml(type.type)}" data-priority aria-label="${escapeHtml(`${nameOf(type)}: ${t('account.notify.priority')}`)}">${[1, 2, 3, 4, 5].map((priority) => `<option value="${priority}"${priority === type.minPriority ? ' selected' : ''}>${text(`account.notify.priority_${priority}`)}</option>`).join('')}</select>` }
      ],
      rows: types.filter((type) => type.group === group)
    })}</section>`).join('')}`;
    $$('table', root).forEach((table) => table.classList.add('channel-table'));
    finish(root);
    popupPreference($('#notification-popup', root));
    let savingType = false;
    let browserAllowed = false;
    const browserTypes = $$('input[data-channel="browser"]', root);
    let syncColumns;
    function syncBrowserTypes() {
      syncColumns?.();
      for (const input of browserTypes) input.disabled = !browserAllowed || savingType;
    }
    syncBrowserTypes();
    browserPreference($('#browser-notifications', root), allowed => {
      browserAllowed = allowed;
      syncBrowserTypes();
    });
    const picker = $('#notice-preset', root);
    const apply = $('[data-apply-preset]', root);
    let active;
    const selected = () => picker.value;
    const refresh = () => {
      active = currentNotificationPreset(types);
      $('[data-current-preset]', root).textContent = `${t('account.notify.preset.current')}: ${presetLabel(active)}`;
      picker.value = active;
      apply.disabled = true;
    };
    refresh();
    picker.addEventListener('change', () => { apply.disabled = selected() === active; });
    // Serialize bulk and individual edits. Keep the existing controls and focus.
    const save = async (type, change) => {
      const controls = $$('input, select', root).filter((control) => !control.disabled && !control.hasAttribute('data-popup') && !control.hasAttribute('data-alert'));
      savingType = true;
      syncColumns();
      controls.forEach((control) => { control.disabled = true; });
      apply.disabled = true;
      try {
        const path = '/api/notifications/preferences' + (type ? '/' + encodeURIComponent(type) : '');
        const result = await api(path, { method: 'PUT', body: jsonBody(change) });
        if (type) Object.assign(types.find((row) => row.type === type), result);
        else types = result;
        for (const input of $$('input[data-channel]', root)) {
          const row = types.find((item) => item.type === input.dataset.type);
          if (row) input.checked = row[input.dataset.channel];
        }
        refresh();
      } finally {
        controls.forEach((control) => { control.disabled = false; });
        savingType = false;
        syncBrowserTypes();
        apply.disabled = !selected() || selected() === active;
      }
    };
    syncColumns = wireChannelColumns(root, () => types, channel => savingType || (channel === 'browser' && !browserAllowed), change => save(null,change));
    apply.addEventListener('click', () => withButtonLock(apply, async () => {
      const preset = selected();
      if (!preset || preset === active) return;
      try {
        await save(null, { preset });
        notify({ tone: 'good', id: 'account', text: t('account.saved') });
      } catch (error) {
        notify({ tone: 'danger', id: 'account', text: error.message });
      }
    }));
    $$('input[data-channel]', root).forEach((input) => onSwitch(input, (on) => save(input.dataset.type, { [input.dataset.channel]: on })));
    $$('select[data-priority]', root).forEach((select) => {
      let saved = select.value;
      select.addEventListener('change', () => withButtonLock(select, async () => {
        try {
          await save(select.dataset.type, { minPriority: Number(select.value) });
          saved = select.value;
          notify({ tone: 'good', id: 'account', text: t('account.saved') });
        } catch (error) {
          select.value = saved;
          notify({ tone: 'danger', id: 'account', text: error.message });
        }
      }));
    });
  }
  registerView('channels', loadChannels);

