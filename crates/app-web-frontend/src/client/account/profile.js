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
    const alternatives = pictures.filter(item => !item.worn);
    panel.innerHTML = `${panelHead(t('shell.avatar.title'), pictures.length, `<a class="button secondary compact-button" href="/matrix-shop?kind=avatar">${escapeHtml(t('shell.avatar.browse'))}</a>`)}
      <p class="field-hint">${escapeHtml(t('shell.avatar.hint'))}</p>
      <div class="account-portrait">${current ? shopArt(current.code, 'cosmetic') : icon('account')}<strong>${escapeHtml(current ? cosmeticName(current) : t('shell.avatar.default'))}</strong>${current ? wearControl(current) : ''}</div>
      ${alternatives.length ? `<ul class="picture-choices">${alternatives.map(collectionRow).join('')}</ul>` : ''}`;
    shell.setAvatar(current?.code);
    wireWearControls(panel, pictures, () => loadAccountAvatars(panel));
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
    root.innerHTML = `<div class="columns"><section class="panel"><h2>${text('account.profile.title')}</h2><dl class="detail-list">
        ${row(t('public.field.username'), profile.username, `<a href="/account/privacy#correct">${text('account.profile.correct')}</a>`)}
        ${row(t('public.field.email'), profile.email, `<a href="/account/email">${text('account.change')}</a>`)}
        ${row(t('page.alliance'), profile.allianceTag || t('account.profile.no_alliance'))}
        ${row(t('account.profile.rank'), profile.rank ? formatNumber(profile.rank) : t('account.profile.no_rank'))}
        ${row(t('account.profile.number'), String(profile.id), `<a href="/players">${text('social.profile.bio')}</a>`)}</dl></section>
      <section class="panel language-panel"><form method="post" class="stacked-form" data-language novalidate>
        <label for="language" title="${text('account.language.text')}">${text('account.language.label')}</label>
        <div class="language-choice"><span class="locale-flag" lang="${escapeHtml(language)}" aria-hidden="true"></span>
          <select id="language" name="language" aria-describedby="language-hint">${languages.map(({ tag, name }) => `<option class="locale-flag" value="${escapeHtml(tag)}" lang="${escapeHtml(tag)}"${tag === language ? ' selected' : ''}>${escapeHtml(name)}</option>`).join('')}</select>
        </div>
        <button type="submit">${text('account.save')}</button>${FORM_FEEDBACK}
        <span class="sr-only" id="language-hint">${text('account.language.text')}</span></form></section></div>
      <section class="panel tour-settings" data-tour-settings hidden><h2>${text('shell.tour.title')}</h2><button type="button" class="secondary compact-button" data-tour-replay>${text('shell.tour.replay')}</button></section>
      <section class="panel" id="keyboard-navigation" hidden></section>
      <section class="panel" data-account-avatars></section>
      <section class="panel"><h2>${text('account.household.title')}</h2><p>${text('account.household.text')}</p>
        ${household.length ? `<ul class="plain-list">${household.map((person) => `<li><span><strong dir="auto">${escapeHtml(person.name)}</strong> <small>${text('account.household.since', { date: formatDateTime(person.declaredAtUnix * 1000) })}</small></span><button type="button" class="secondary compact-button" data-withdraw="${escapeHtml(person.name)}" aria-label="${text('account.household.withdraw_name', { name: person.name })}">${text('account.household.withdraw')}</button></li>`).join('')}</ul>` : emptyState(t('account.household.none'))}
        <form method="post" class="stacked-form narrow-form" data-household novalidate>${accountField({ id: 'household-name', label: t('account.household.name'), hint: t('account.household.hint'), attributes: 'type="text" name="name" required maxlength="32" autocomplete="off" spellcheck="false"' })}<button type="submit" class="secondary">${text('account.household.add')}</button>${FORM_FEEDBACK}</form></section>`;
    finish(root);
    if (typeof quickStart !== 'undefined') quickStart.settings($('[data-tour-settings]', root));
    keyboardNavigation.settings($('#keyboard-navigation', root));
    loadAccountAvatars($('[data-account-avatars]', root));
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
      </section><p class="field-hint">${text('account.notify.email_hint')} <a href="/account/privacy#messages">${text('page.account.privacy')}</a></p>${groups.map((group) => `<section class="panel">${dataTable({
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
      const controls = $$('input, select', root).filter((control) => !control.disabled && !control.hasAttribute('data-popup'));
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
        apply.disabled = !selected() || selected() === active;
      }
    };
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

