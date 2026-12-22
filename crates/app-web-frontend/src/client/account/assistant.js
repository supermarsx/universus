  /** An app asks to read the player's game. See pages/assistant.rs. */
  async function loadAssistant(root) {
    const { request } = root.dataset;
    const text = (key, values) => escapeHtml(t(key, values));
    if (!request) {
      root.innerHTML = `<p class="callout" role="note">${text('assistant.nothing')}</p>`;
      return finish(root);
    }
    loading(root, t('assistant.loading'));
    let asked;
    try { asked = await api('/api/mcp/oauth/check', { method: 'POST', body: jsonBody({ request }) }); }
    catch (error) { return failure(root, error, () => loadAssistant(root)); }
    const { returnsTo, cancelUrl } = asked;
    /** Only by a press of a button, and only to a page or program, never a script. */
    const leave = (url) => {
      if (!/^https?:\/\//.test(url)) throw new Error(t('assistant.invalid'));
      window.location.assign(url);
    };
    if (asked.problem) {
      root.innerHTML = `<section class="panel"><p class="callout" role="alert">${text('assistant.invalid')}</p>
        <div class="button-row"><button type="button" class="secondary" data-cancel>${text('assistant.back', { host: returnsTo })}</button></div></section>`;
      finish(root);
      $('[data-cancel]', root).addEventListener('click', () => leave(cancelUrl));
      return;
    }
    const { client, scopes, local } = asked;
    const box = ({ scope, description }, index) => `<div class="field field-check"><input id="scope-${index}" type="checkbox" name="scope" value="${escapeHtml(scope)}" checked><label for="scope-${index}">${escapeHtml(description)}</label></div>`;
    root.innerHTML = `<form class="panel stacked-form" novalidate>
      <h2>${text('assistant.ask', { name: client.name })}</h2>
      <p class="callout" role="note">${text('assistant.unverified')}${client.publishedBy ? ` ${text('assistant.published_by', { host: client.publishedBy })}` : ''}</p>
      <p>${text('assistant.returns_to')} <strong>${escapeHtml(returnsTo)}</strong></p>
      ${local ? `<p class="callout" role="note">${text('assistant.local')}</p>` : ''}
      <fieldset><legend>${text('assistant.scopes')}</legend>${scopes.map(box).join('')}</fieldset>
      <p>${text('assistant.data_leaves')}</p>
      <p>${text('assistant.read_only')} ${text('assistant.ends')}</p>
      <div class="button-row"><button type="submit">${text('assistant.allow')}</button><button type="button" class="secondary" data-cancel>${text('assistant.refuse')}</button></div>
      <p class="form-feedback" role="status" aria-live="polite"></p></form>`;
    finish(root);
    const form = $('form', root);
    $('[data-cancel]', root).addEventListener('click', () => leave(cancelUrl));

    const agree = (chosen) => api('/api/mcp/oauth/approve', {
      method: 'POST', body: jsonBody({ request, clientName: client.name, scopes: chosen })
    });
    form.addEventListener('submit', (event) => {
      event.preventDefault();
      const chosen = $$('input[name="scope"]', form).filter((input) => input.checked).map((input) => input.value);
      if (!chosen.length) return feedback(form, t('assistant.choose'), true);
      submitForm(form, t('assistant.sending'), async () => {
        const answer = await withIdentity(() => agree(chosen), window.location.pathname);
        if (answer) leave(answer.redirectUrl);
        else feedback(form, '');
      });
    });
  }
  registerView('assistant', loadAssistant);
