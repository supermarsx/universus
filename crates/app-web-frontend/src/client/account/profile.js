  // --- Settings: who the player is, language, household ---------------------

  async function loadAccount(root) {
    loading(root, t('account.loading'));
    let profile;
    let household;
    try { [profile, { household }] = await Promise.all([api('/api/account/profile'), api('/api/account/household')]); }
    catch (error) { return failure(root, error, () => loadAccount(root)); }
    const text = (key, values) => escapeHtml(t(key, values));
    const row = (label, value, link = '') => `<div><dt>${escapeHtml(label)}</dt><dd><span dir="auto">${escapeHtml(value)}</span> ${link}</dd></div>`;
    // The menu of languages is on every page.
    const languages = $$('.languages button[name="lang"]').map((button) => ({ tag: button.value, name: button.textContent.trim() }));
    root.innerHTML = `<div class="columns"><section class="panel"><h2>${text('account.profile.title')}</h2><dl class="detail-list">
        ${row(t('public.field.username'), profile.username, `<a href="/account/privacy#correct">${text('account.profile.correct')}</a>`)}
        ${row(t('public.field.email'), profile.email, `<a href="/account/email">${text('account.change')}</a>`)}
        ${row(t('page.alliance'), profile.allianceTag || t('account.profile.no_alliance'))}
        ${row(t('account.profile.rank'), profile.rank ? formatNumber(profile.rank) : t('account.profile.no_rank'))}
        ${row(t('account.profile.number'), String(profile.id))}</dl></section>
      <section class="panel"><h2>${text('account.language.title')}</h2><p>${text('account.language.text')}</p><form method="post" class="stacked-form" data-language novalidate>
        <div class="field"><label for="language">${text('account.language.label')}</label><select id="language" name="language">${languages.map(({ tag, name }) => `<option value="${escapeHtml(tag)}" lang="${escapeHtml(tag)}"${tag === language ? ' selected' : ''}>${escapeHtml(name)}</option>`).join('')}</select></div>
        <button type="submit">${text('account.save')}</button>${FORM_FEEDBACK}</form></section></div>
      <section class="panel"><h2>${text('account.household.title')}</h2><p>${text('account.household.text')}</p>
        ${household.length ? `<ul class="plain-list">${household.map((person) => `<li><span><strong dir="auto">${escapeHtml(person.name)}</strong> <small>${text('account.household.since', { date: formatDateTime(person.declaredAtUnix * 1000) })}</small></span><button type="button" class="secondary compact-button" data-withdraw="${escapeHtml(person.name)}" aria-label="${text('account.household.withdraw_name', { name: person.name })}">${text('account.household.withdraw')}</button></li>`).join('')}</ul>` : emptyState(t('account.household.none'))}
        <form method="post" class="stacked-form narrow-form" data-household novalidate>${accountField({ id: 'household-name', label: t('account.household.name'), hint: t('account.household.hint'), attributes: 'type="text" name="name" required maxlength="32" autocomplete="off" spellcheck="false"' })}<button type="submit" class="secondary">${text('account.household.add')}</button>${FORM_FEEDBACK}</form></section>`;
    finish(root);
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
    root.innerHTML = `<p class="lead">${text('account.notify.text')}</p><p class="field-hint">${text('account.notify.email_hint')} <a href="/account/privacy#messages">${text('page.account.privacy')}</a></p>${groups.map((group) => `<section class="panel">${dataTable({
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
    const save = (type, change) => api(`/api/notifications/preferences/${encodeURIComponent(type)}`, { method: 'PUT', body: jsonBody(change) });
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

