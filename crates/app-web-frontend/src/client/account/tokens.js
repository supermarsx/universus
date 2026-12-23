  // --- Assistants and connected apps (MCP) ----------------------------------

  async function loadAssistants(root) {
    loading(root, t('account.loading'));
    let data;
    try { data = await api('/api/mcp/tokens'); }
    catch (error) { return failure(root, error, () => loadAssistants(root)); }
    const { tokens, scopes, defaultDays, maxDays, maxTokens, serverUrl } = data;
    const text = (key, values) => escapeHtml(t(key, values));
    const date = (unix) => formatDateTime(unix * 1000);
    const scopeName = (scope) => assistantScope(scope, scopes.find((entry) => entry.scope === scope)?.description);
    const box = ({ scope }, index) => `<div class="field field-check"><input id="token-scope-${index}" type="checkbox" name="scope" value="${escapeHtml(scope)}"><label for="token-scope-${index}">${escapeHtml(scopeName(scope))}</label></div>`;
    const boxes = scopes.map((entry) => [entry, box(entry, scopes.indexOf(entry))]);
    const reading = boxes.filter(([{ writes }]) => !writes).map(([, html]) => html).join('');
    const writing = boxes.filter(([{ writes }]) => writes).map(([, html]) => html).join('');
    const usable = tokens.filter((token) => token.usable);
    const card = (token) => `<li class="token"><div><strong dir="auto">${escapeHtml(token.name)}</strong> ${token.usable ? '' : statusChip(t(token.revokedAtUnix ? 'account.assistants.revoked' : 'account.assistants.expired'))}<small>${text('account.assistants.times', { created: date(token.createdAtUnix), expires: date(token.expiresAtUnix) })}</small><small>${token.lastUsedAtUnix ? text('account.assistants.used', { date: date(token.lastUsedAtUnix), client: token.lastClient || t('account.assistants.unknown_client') }) : text('account.assistants.unused')}</small><small>${escapeHtml(token.scopes.map(scopeName).join(' · '))}</small></div>${token.usable ? `<button type="button" class="danger compact-button" data-revoke="${escapeHtml(token.id)}" aria-label="${text('account.assistants.revoke_name', { name: token.name })}">${text('account.assistants.revoke')}</button>` : ''}</li>`;
    const list = (items, empty) => items.length ? `<ul class="plain-list">${items.map(card).join('')}</ul>` : emptyState(empty);
    // Usable ones first; the old ones explain what has happened.
    const sorted = [...usable, ...tokens.filter((token) => !token.usable).slice(0, 10)];
    root.innerHTML = `<p class="lead">${text('account.assistants.text')}</p><div data-secret></div>
      ${serverUrl ? '' : `<p class="callout" role="note">${text('account.assistants.off')}</p>`}
      <section class="panel"><h2>${text('account.assistants.apps')}</h2>${list(sorted.filter((token) => token.clientId), t('account.assistants.no_apps'))}</section>
      <section class="panel"><h2>${text('account.assistants.tokens')}</h2>${list(sorted.filter((token) => !token.clientId), t('account.assistants.no_tokens'))}${FORM_FEEDBACK}</section>
      <section class="panel"><h2>${text('account.assistants.create')}</h2>${usable.length >= maxTokens ? `<p>${text('account.assistants.full', { max: maxTokens })}</p>` : `<form method="post" class="stacked-form" novalidate>
        ${accountField({ id: 'token-name', label: t('account.assistants.name'), hint: t('account.assistants.name_hint'), attributes: 'type="text" name="name" required maxlength="60" autocomplete="off"' })}
        <fieldset><legend>${text('assistant.scopes')}</legend>${reading}</fieldset>
        ${writing ? `<fieldset><legend>${text('assistant.scopes_write')}</legend><p class="callout" role="note">${text('assistant.write_warning')}</p>${writing}</fieldset>` : ''}
        ${accountField({ id: 'token-days', label: t('account.assistants.days'), hint: t('account.assistants.days_hint', { max: maxDays }), attributes: `type="number" name="days" required min="1" max="${numeric(maxDays)}" value="${numeric(defaultDays)}"` })}
        <button type="submit">${text('account.assistants.create')}</button>${FORM_FEEDBACK}</form>`}</section>
      <section class="panel"><h2>${text('account.assistants.setup')}</h2><ol class="steps"><li>${text('account.assistants.setup_1')}</li><li>${text('account.assistants.setup_2')}${serverUrl ? ` <code>${escapeHtml(serverUrl)}</code>` : ''}</li><li>${text('account.assistants.setup_3')} <code>${escapeHtml('Authorization: Bearer …')}</code></li><li>${text('account.assistants.setup_4')}</li></ol><p>${text('account.assistants.setup_read')} ${text('assistant.data_leaves')}</p><p>${text('account.assistants.setup_end')}</p><p>${text('account.assistants.setup_care')}</p></section>`;
    finish(root);
    takeProviderResult();

    $$('[data-revoke]', root).forEach((button) => button.addEventListener('click', () => withButtonLock(button, async () => {
      const { name } = tokens.find((token) => String(token.id) === button.dataset.revoke);
      if (!await confirmAction({ title: t('account.assistants.revoke_title', { name }), text: t('account.assistants.revoke_text'), confirm: t('account.assistants.revoke'), danger: true })) return;
      try {
        await api(`/api/mcp/tokens/${encodeURIComponent(button.dataset.revoke)}`, { method: 'DELETE' });
        reopenView(root, loadAssistants, t('account.assistants.revoke_done', { name }));
      } catch (error) { feedback(root, error.message, true); }
    })));

    const form = $('form', root);
    if (form) onSubmit(form, t('public.email.progress'), async () => {
      const chosen = $$('input[name="scope"]', form).filter((input) => input.checked).map((input) => input.value);
      if (!chosen.length) throw new Error(t('account.assistants.choose'));
      const { name, days } = form.elements;
      const created = await withIdentity(() => api('/api/mcp/tokens', { method: 'POST', body: jsonBody({ name: name.value.trim(), scopes: chosen, days: Number(days.value) }) }), '/account/assistants');
      if (!created) return feedback(form, '');
      const { secret } = created;
      feedback(form, '');
      await loadAssistants(root);
      const box = $('[data-secret]', root);
      box.innerHTML = `<section class="panel secret-box"><h2 tabindex="-1">${text('account.assistants.secret_title')}</h2><p>${text('account.assistants.secret_text')}</p><p><code class="secret">${escapeHtml(secret)}</code></p><div class="button-row"><button type="button" data-copy>${text('account.copy')}</button><button type="button" class="secondary" data-hide>${text('account.assistants.secret_done')}</button></div></section>`;
      $('h2', box).focus();
      $('[data-copy]', box).addEventListener('click', () => copyText(secret));
      $('[data-hide]', box).addEventListener('click', () => { box.innerHTML = ''; root.tabIndex = -1; root.focus(); });
    });
  }
  registerView('assistants', loadAssistants);

