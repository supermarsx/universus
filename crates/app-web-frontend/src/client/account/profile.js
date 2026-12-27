  // --- Settings: who the player is, language, household ---------------------

  // Keep the native field for submission and forced-colour mode.
  function accountPicker(select) {
    if (!select?.options || window.matchMedia('(forced-colors: active)').matches) return;
    const label = select.labels?.[0];
    const title = label?.textContent || select.getAttribute('aria-label');
    select.insertAdjacentHTML('afterend', `<div class="account-picker">
      <button type="button" class="secondary" aria-expanded="false" id="${select.id}-trigger" aria-controls="${select.id}-choices"></button>
      <div id="${select.id}-choices" role="group" aria-label="${escapeHtml(title)}" hidden></div></div>`);
    const host = select.nextElementSibling;
    const [toggle, choices] = host.children;
    if (label) label.htmlFor = toggle.id;
    if (select.hasAttribute('aria-describedby')) toggle.setAttribute('aria-describedby', select.getAttribute('aria-describedby'));
    select.hidden = true;
    const close = () => { choices.hidden = true; toggle.setAttribute('aria-expanded', 'false'); };
    const paint = () => {
      const current = select.selectedOptions[0]?.textContent || '';
      toggle.setAttribute('aria-label', title + ' · ' + current);
      toggle.innerHTML = escapeHtml(current) + icon('chevron');
      for (const button of choices.children) button.setAttribute('aria-pressed', String(button.value === select.value));
    };
    for (const option of select.options) {
      if (option.disabled) continue;
      const button = document.createElement('button');
      button.type = 'button';
      button.className = 'secondary';
      button.textContent = option.textContent;
      button.value = option.value;
      button.lang = option.lang || document.documentElement.lang;
      button.addEventListener('click', () => {
        if (select.disabled) return;
        select.value = option.value;
        paint();
        close();
        toggle.focus();
        select.dispatchEvent(new Event('change', { bubbles: true }));
      });
      choices.append(button);
    }
    toggle.addEventListener('click', () => {
      if (!choices.hidden) return close();
      if (select.disabled) return;
      choices.hidden = false;
      toggle.setAttribute('aria-expanded', 'true');
      (choices.querySelector('[aria-pressed="true"]') || choices.firstElementChild)?.focus();
    });
    host.addEventListener('focusout', event => { if (!host.contains(event.relatedTarget)) close(); });
    host.addEventListener('keydown', event => {
      if (event.key === 'Escape') { close(); toggle.focus(); event.preventDefault(); }
      if (!choices.hidden && ['ArrowDown','ArrowUp','Home','End'].includes(event.key)) {
        event.preventDefault();
        const index = [...choices.children].indexOf(event.target);
        const count = choices.children.length;
        choices.children[{ Home: 0, End: count - 1, ArrowDown: (index+1)%count, ArrowUp: (index+count-1)%count }[event.key]].focus();
      }
    });
    paint();
    return paint;
  }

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
    const languages = $$('.languages button[name="lang"]').map((button) => ({ tag: button.value, name: button.firstChild.textContent.trim() + ' · ' + button.value }));
    root.innerHTML = `<div class="columns"><section class="panel"><h2>${text('account.profile.title')}</h2><dl class="detail-list">
        ${row(t('public.field.username'), profile.username, `<a href="/account/privacy#correct">${text('account.profile.correct')}</a>`)}
        ${row(t('public.field.email'), profile.email, `<a href="/account/email">${text('account.change')}</a>`)}
        ${row(t('page.alliance'), profile.allianceTag || t('account.profile.no_alliance'))}
        ${row(t('account.profile.rank'), profile.rank ? formatNumber(profile.rank) : t('account.profile.no_rank'))}
        ${row(t('account.profile.number'), String(profile.id), `<a href="/players">${text('social.profile.bio')}</a>`)}</dl></section>
      <section class="panel"><h2>${text('account.language.title')}</h2><p>${text('account.language.text')}</p><form method="post" class="stacked-form" data-language novalidate>
        <div class="field"><label for="language">${text('account.language.label')}</label><select id="language" name="language">${languages.map(({ tag, name }) => `<option value="${escapeHtml(tag)}" lang="${escapeHtml(tag)}"${tag === language ? ' selected' : ''}>${escapeHtml(name)}</option>`).join('')}</select></div>
        <button type="submit">${text('account.save')}</button>${FORM_FEEDBACK}</form></section></div>
      <section class="panel" id="keyboard-navigation" hidden></section>
      <section class="panel" data-account-avatars></section>
      <section class="panel"><h2>${text('account.household.title')}</h2><p>${text('account.household.text')}</p>
        ${household.length ? `<ul class="plain-list">${household.map((person) => `<li><span><strong dir="auto">${escapeHtml(person.name)}</strong> <small>${text('account.household.since', { date: formatDateTime(person.declaredAtUnix * 1000) })}</small></span><button type="button" class="secondary compact-button" data-withdraw="${escapeHtml(person.name)}" aria-label="${text('account.household.withdraw_name', { name: person.name })}">${text('account.household.withdraw')}</button></li>`).join('')}</ul>` : emptyState(t('account.household.none'))}
        <form method="post" class="stacked-form narrow-form" data-household novalidate>${accountField({ id: 'household-name', label: t('account.household.name'), hint: t('account.household.hint'), attributes: 'type="text" name="name" required maxlength="32" autocomplete="off" spellcheck="false"' })}<button type="submit" class="secondary">${text('account.household.add')}</button>${FORM_FEEDBACK}</form></section>`;
    finish(root);
    keyboardNavigation.settings($('#keyboard-navigation', root));
    loadAccountAvatars($('[data-account-avatars]', root));
    accountPicker($('#language', root));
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
    const picker = $('#notice-preset', root);
    const apply = $('[data-apply-preset]', root);
    let active;
    const selected = () => picker.value;
    const refresh = () => {
      active = currentNotificationPreset(types);
      $('[data-current-preset]', root).textContent = `${t('account.notify.preset.current')}: ${presetLabel(active)}`;
      picker.value = active;
      picker.paintChoice?.();
      apply.disabled = true;
    };
    refresh();
    picker.addEventListener('change', () => { apply.disabled = selected() === active; });
    picker.paintChoice = accountPicker(picker);
    // Serialize bulk and individual edits. Keep the existing controls and focus.
    const save = async (type, change) => {
      const controls = $$('input, select', root).filter((control) => !control.disabled);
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

