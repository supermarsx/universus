  // --- Assistants and connected apps (MCP) ----------------------------------

  function assistantBridge(serverUrl) {
    return JSON.stringify({ mcpServers: { universus: {
      command: 'npx',
      args: ['-y', 'mcp-remote@0.19.1', serverUrl, '--transport', 'http-only', '--header', 'Authorization:${UNIVERSUS_AUTH}']
    } } }, null, 2);
  }

  function wireTokenChoices(form) {
    const groups = $$('[data-scope-group]', form);
    for (const group of groups) {
      const all = $('input[name="scope"]', group);
      const tools = $$('input[name="tool"]', group);
      all.addEventListener('change', () => {
        all.indeterminate = false;
        tools.forEach(input => { input.checked = all.checked; });
      });
      for (const tool of tools) tool.addEventListener('change', () => {
        all.checked = false;
        all.indeterminate = tools.some(input => input.checked);
      });
    }
    for (const preset of $$('[data-preset]', form)) preset.addEventListener('click', () => {
      for (const group of groups) {
        const all = $('input[name="scope"]', group);
        all.checked = preset.dataset.preset.split(' ').includes(all.value);
        all.dispatchEvent(new Event('change'));
      }
    });
  }

  async function loadAssistants(root) {
    loading(root, t('account.loading'));
    let data;
    try { data = await api('/api/mcp/tokens'); }
    catch (error) { return failure(root, error, () => loadAssistants(root)); }
    const { tokens, scopes, defaultDays, maxDays, maxTokens } = data;
    // The local relay accepts manually issued tokens even without OAuth.
    const serverUrl = data.serverUrl || (meta('mcp-relay') === '/mcp' && location.protocol === 'https:' ? location.origin + '/mcp' : '');
    const text = (key, values) => escapeHtml(t(key, values));
    const date = (unix) => formatDateTime(unix * 1000);
    const scopeName = (scope) => scope.startsWith('tool:') ? scope.slice(5) : assistantScope(scope, scopes.find((entry) => entry.scope === scope)?.description);
    const box = ({ scope, tools = [] }, index) => `<div data-scope-group><div class="field field-check"><input id="token-scope-${index}" type="checkbox" name="scope" value="${escapeHtml(scope)}"><label for="token-scope-${index}">${escapeHtml(scopeName(scope))}</label></div>
      ${tools.length ? `<details><summary>${text('assistant.tools')} · ${tools.length}</summary>${tools.map(({ name, description }, i) => `<div class="field field-check"><input type="checkbox" name="tool" id="tool-${index}-${i}" value="tool:${escapeHtml(name)}"><label for="tool-${index}-${i}"><code>${escapeHtml(name)}</code><small lang="en">${escapeHtml(description)}</small></label></div>`).join('')}</details>` : ''}</div>`;
    const endpoint = serverUrl || 'https://universus.example/mcp';
    const bridge = assistantBridge(endpoint);
    const boxes = scopes.map((entry) => [entry, box(entry, scopes.indexOf(entry))]);
    const reading = boxes.filter(([{ writes }]) => !writes).map(([, html]) => html).join('');
    const writing = boxes.filter(([{ writes }]) => writes).map(([, html]) => html).join('');
    const usable = tokens.filter((token) => token.usable);
    const card = (token) => `<li class="token"><div><strong dir="auto">${escapeHtml(token.name)}</strong> ${token.usable ? '' : statusChip(t(token.revokedAtUnix ? 'account.assistants.revoked' : 'account.assistants.expired'))}<small>${text('account.assistants.times', { created: date(token.createdAtUnix), expires: date(token.expiresAtUnix) })}</small><small>${token.lastUsedAtUnix ? text('account.assistants.used', { date: date(token.lastUsedAtUnix), client: token.lastClient || t('account.assistants.unknown_client') }) : text('account.assistants.unused')}</small><small>${escapeHtml(token.scopes.map(scopeName).join(' · '))}</small></div>${token.usable ? `<button type="button" class="danger compact-button" data-revoke="${escapeHtml(token.id)}" aria-label="${text('account.assistants.revoke_name', { name: token.name })}">${text('account.assistants.revoke')}</button>` : ''}</li>`;
    const list = (items, empty) => items.length ? `<ul class="plain-list">${items.map(card).join('')}</ul>` : emptyState(empty);
    // Usable ones first; the old ones explain what has happened.
    const sorted = [...usable, ...tokens.filter((token) => !token.usable).slice(0, 10)];
    root.innerHTML = `<p class="lead">${text('account.assistants.text')}</p><div data-secret></div><p class="callout" role="note">${text('shell.mcp_limits')}</p>
      ${serverUrl ? '' : `<p class="callout" role="note">${text('account.assistants.off')}</p>`}
      <section class="panel"><h2>${text('account.assistants.apps')}</h2>${list(sorted.filter((token) => token.clientId), t('account.assistants.no_apps'))}</section>
      <section class="panel"><h2>${text('account.assistants.tokens')}</h2>${list(sorted.filter((token) => !token.clientId), t('account.assistants.no_tokens'))}${FORM_FEEDBACK}</section>
      <section class="panel"><h2>${text('account.assistants.create')}</h2>${usable.length >= maxTokens ? `<p>${text('account.assistants.full', { max: maxTokens })}</p>` : `<form method="post" class="stacked-form" novalidate>
        ${accountField({ id: 'token-name', label: t('account.assistants.name'), hint: t('account.assistants.name_hint'), attributes: 'type="text" name="name" required maxlength="60" autocomplete="off"' })}
        <div class="button-row">
          <button type="button" class="secondary" data-preset="empire:read">${text('assistant.economy')}</button>
          <button type="button" class="secondary" data-preset="fleet:read reports:read galaxy:read">${text('assistant.watch')}</button>
          <button type="button" class="secondary" data-preset="${escapeHtml(scopes.filter(s => !s.writes).map(s => s.scope).join(' '))}">${text('assistant.read_only')}</button>
          <button type="button" class="secondary" data-preset="">${text('assistant.clear')}</button>
        </div><p class="field-hint">${text('assistant.custom')}</p>
        <fieldset><legend>${text('assistant.scopes')}</legend>${reading}</fieldset>
        ${writing ? `<fieldset><legend>${text('assistant.scopes_write')}</legend><p class="callout" role="note">${text('assistant.write_warning')}</p>${writing}</fieldset>` : ''}
        ${accountField({ id: 'token-days', label: t('account.assistants.days'), hint: t('account.assistants.days_hint', { max: maxDays }), attributes: `type="number" name="days" required min="1" max="${numeric(maxDays)}" value="${numeric(defaultDays)}"` })}
        <button type="submit">${text('account.assistants.create')}</button>${FORM_FEEDBACK}</form>`}</section>
      <section class="panel"><h2>${text('account.assistants.setup')}</h2><ol class="steps"><li>${text('account.assistants.setup_1')}</li><li>${text('account.assistants.setup_2')}${serverUrl ? ` <code>${escapeHtml(serverUrl)}</code>` : ''}</li><li>${text('account.assistants.setup_3')} <code>${escapeHtml('Authorization: Bearer …')}</code></li><li>${text('account.assistants.setup_4')}</li></ol><p>${text('account.assistants.setup_read')} ${text('assistant.data_leaves')}</p><p>${text('account.assistants.setup_end')}</p><p>${text('account.assistants.setup_care')}</p></section>`;
    {
      const guide = root.lastElementChild;
      guide.querySelector('ol').insertAdjacentHTML('beforebegin', `<h3>${text('assistant.oauth_title')}</h3><p>${data.serverUrl ? text('assistant.oauth_setup') : text('assistant.oauth_off')}</p><h3>${text('assistant.http_title')}</h3>`);
      guide.querySelector('ol').insertAdjacentHTML('afterend', `<h3>${text('assistant.stdio_title')}</h3><p>${text('assistant.stdio_setup')}</p>
        <pre class="assistant-config"><code>${escapeHtml(bridge)}</code></pre>
        <button type="button" class="secondary" data-bridge>${text('account.copy')}</button><p>${text('assistant.check')}</p>`);
      $('[data-bridge]', guide).disabled = !serverUrl;
      $('[data-bridge]', guide).addEventListener('click', () => copyText(bridge));
    }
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
    if (form) wireTokenChoices(form);
    if (form) onSubmit(form, t('public.email.progress'), async () => {
      const chosen = $$('[data-scope-group]', form).flatMap(group => {
        const all = $('input[name="scope"]', group);
        return all.checked ? [all.value] : $$('input[name="tool"]:checked', group).map(input => input.value);
      });
      if (chosen.length > 50) throw new Error(t('assistant.limit'));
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

