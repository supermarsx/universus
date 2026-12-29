  // --- Social and shop pages: shared parts -----------------------------------

  /** A key for one order. `randomUUID` is missing on pages without https. */
  function newCommandId() {
    if (globalThis.crypto.randomUUID) return globalThis.crypto.randomUUID();
    const bytes = globalThis.crypto.getRandomValues(new Uint8Array(16));
    return Array.from(bytes, (byte) => byte.toString(16).padStart(2, '0')).join('');
  }

  /**
   * Gives an order its key. The same order sent again after an error keeps the
   * key, so the server carries it out once; `done` ends that.
   */
  function orderKeys() {
    let last = null;
    return {
      sign(order) {
        const written = jsonBody(order);
        if (last?.written !== written) last = { written, commandId: newCommandId() };
        return { ...order, commandId: last.commandId };
      },
      done() { last = null; }
    };
  }

  /** What a refusal means, in the language of the player if its code is known. */
  function reasonOf(error) {
    if (texts[`commerce.error.${error.code}`]) return t(`commerce.error.${error.code}`);
    if (texts[`social.error.${error.code}`]) return t(`social.error.${error.code}`);
    return error.message;
  }

  /** Says what went wrong, with a way out if the address is not confirmed. */
  function tellRefusal(error, topic = 'order') {
    notify({
      tone: 'danger', id: topic, text: reasonOf(error),
      action: error.code === 'email_unverified' ? { label: t('social.confirm_email'), run: () => openPage('/account/email') } : null
    });
  }

  /** `task(fields)` runs once per press; what it throws stands under the form. */
  function whenSent(form, task) {
    // What is corrected is no longer marked as wrong.
    form.addEventListener('change', ({ target }) => { if (target.hasAttribute('aria-invalid')) fieldError(target, fieldProblem(target)); });
    form.addEventListener('submit', (event) => {
      event.preventDefault();
      feedback(form, '');
      if (!validateForm(form)) return;
      withButtonLock(event.submitter || $('[type="submit"]', form), async () => {
        try { await task(form.elements); } catch (error) { feedback(form, reasonOf(error), true); }
      });
    });
  }

  /** Buttons that do one thing. `deed` gives the text of the success, or nothing if the player went back. */
  function wireDeeds(root, selector, deed, reload = () => {}) {
    $$(selector, root).forEach((button) => button.addEventListener('click', () => withButtonLock(button, async () => {
      let text;
      try { text = await deed(button); } catch (error) { return tellRefusal(error); }
      if (!text) return;
      notify({ tone: 'good', id: 'order', text });
      reload();
    })));
  }

  /**
   * A labelled input. `kind` is the type of the input, or `textarea`.
   * `fieldId` must be unique in the page.
   */
  function fieldHtml({ fieldId, name, label, kind = 'text', value = '', max = 0, min = 0, required = true, hint = '', rows = 5, more = '' }) {
    const notes = [hint && `${fieldId}-hint`, `${fieldId}-error`].filter(Boolean).join(' ');
    const shared = `id="${fieldId}" name="${name}"${max ? ` maxlength="${max}"` : ''}${min ? ` minlength="${min}"` : ''}${required ? ' required' : ''} aria-describedby="${notes}" ${more}`;
    const input = kind === 'textarea' ? `<textarea ${shared} rows="${rows}">${escapeHtml(value)}</textarea>` : `<input type="${kind}" ${shared} value="${escapeHtml(value)}">`;
    return `<div class="field"><label for="${fieldId}">${escapeHtml(label)}</label>${input}${hint ? `<p class="field-hint" id="${fieldId}-hint">${escapeHtml(hint)}</p>` : ''}<p class="field-error" id="${fieldId}-error" hidden></p></div>`;
  }

  // A leading line break immediately after <textarea> is consumed by the HTML
  // parser. Supply one ourselves so even the first line of an artwork survives.
  function bioToolbar() {
    const tool = (tag, label, symbol) => {
      const title = escapeHtml(t(label));
      return `<button type="button" class="secondary compact-button" data-bio-tool="${tag}" aria-label="${title}" data-tip="${title}"><span aria-hidden="true">${symbol}</span></button>`;
    };
    return `<div class="bio-toolbar" role="group" aria-label="${escapeHtml(t('social.community.format'))}">
      <div>${tool('b', 'social.community.bold', '<strong>B</strong>')}${tool('i', 'social.community.italic', '<em>I</em>')}${tool('u', 'social.community.underline', '<u>U</u>')}${tool('s', 'social.community.strike', '<s>S</s>')}</div>
      <div>${tool('h', 'social.community.heading', 'H')}${tool('center', 'social.community.center', '≡')}${tool('quote', 'social.community.quote', '❝')}${tool('code', 'social.community.code', '&lt;/&gt;')}</div>
      <div>${tool('ul', 'social.community.bullets', '• ≡')}${tool('ol', 'social.community.numbers', '1 ≡')}${tool('hr', 'social.community.divider', '─')}${tool('clear', 'social.community.clear', 'T×')}</div>
    </div>`;
  }

  function wireBioToolbar(editor, field) {
    const apply = tag => {
      let start = field.selectionStart, end = field.selectionEnd;
      const value = field.value;
      const open = '[' + tag + ']', close = '[/' + tag + ']';
      let before = open, after = close;
      let text = value.slice(start, end);
      if (tag === 'hr') {
        start = end;
        before = '[hr]';
        text = after = '';
      } else if (tag === 'clear') {
        if (start === end) { start = 0; end = value.length; text = value; }
        // Formatting leaves the original selection inside its tags. Include
        // all enclosing pairs so clearing immediately after a click works.
        while (start > 0) {
          const outer = /\[(b|i|u|s|h|center|quote|code|ul|ol|li)\]$/.exec(value.slice(0, start));
          if (!outer || !value.startsWith('[/' + outer[1] + ']', end)) break;
          start -= outer[0].length;
          end += outer[0].length + 1;
        }
        before = after = '';
        text = text.replace(/\[\/li\]\[li\]/g, '\n').replace(/\[\/?(?:b|i|u|s|h|center|quote|code|ul|ol|li|hr)\]/g, '');
      } else if (value.slice(0, start).endsWith(open) && value.slice(end).startsWith(close)) {
        start -= open.length;
        end += close.length;
        before = after = '';
      } else if (tag === 'ul' || tag === 'ol') {
        before += '[li]';
        after = '[/li]' + after;
        text = text.replaceAll('\n', '[/li][li]');
      }
      field.setRangeText(before + text + after, start, end, 'end');
      field.focus({ preventScroll: true });
      field.setSelectionRange(start + before.length, start + before.length + text.length);
      field.dispatchEvent(new Event('input', { bubbles: true }));
    };
    for (const button of $$('[data-bio-tool]', editor)) {
      button.addEventListener('click', () => apply(button.dataset.bioTool));
    }
    field.addEventListener('keydown', event => {
      if (!(event.ctrlKey || event.metaKey) || event.altKey || event.shiftKey || event.isComposing) return;
      const tag = event.key.toLowerCase();
      if (!['b', 'i', 'u'].includes(tag)) return;
      event.preventDefault();
      apply(tag);
    });
  }

  function communityEditor(fieldId, name, label, value = '') {
    const bio = name === 'bio';
    const button = (kind, title) => `<button type="button" class="secondary compact-button" data-insert-ref="${kind}" aria-controls="${fieldId}-picker" aria-expanded="false">${escapeHtml(title)}</button>`;
    return `<div class="community-editor" data-community-editor>
      <div class="field"><label for="${fieldId}">${escapeHtml(label)}</label>
        ${bio ? bioToolbar() : ''}
        <textarea id="${fieldId}" name="${name}" rows="${bio ? 13 : 8}" wrap="off" spellcheck="false" autocapitalize="off" aria-describedby="${fieldId}-hint ${fieldId}-count ${fieldId}-error">
${escapeHtml(value ?? '')}</textarea>
        <p class="field-error" id="${fieldId}-error" hidden></p>
      </div>
      <div class="community-tools">
        ${bio ? `<span class="field-hint">${escapeHtml(t('social.community.insert'))}</span>` : ''}
        ${button('player', t('social.community.player'))}${button('alliance', t('social.community.alliance'))}
        <button type="button" class="secondary compact-button" data-community-preview aria-expanded="false" aria-controls="${fieldId}-preview">${escapeHtml(t('social.community.preview'))}</button>
        <span class="field-hint" data-community-count id="${fieldId}-count"></span>
      </div>
      <div class="reference-picker" id="${fieldId}-picker" data-ref-picker hidden>
        <label for="${fieldId}-search"></label>
        <div><input id="${fieldId}-search" type="search" role="combobox" aria-autocomplete="list" aria-expanded="false" aria-controls="${fieldId}-options" aria-describedby="${fieldId}-instructions" autocomplete="off" spellcheck="false" maxlength="64">
          <button type="button" class="secondary compact-button" data-ref-close>${escapeHtml(t('shell.cancel'))}</button></div>
        <span class="field-hint" id="${fieldId}-instructions">${escapeHtml(t('social.community.instructions'))}</span>
        <span class="field-hint" role="status"></span>
        <ul role="listbox" id="${fieldId}-options" hidden></ul>
      </div>
      <p class="field-hint" id="${fieldId}-hint">${bio ? escapeHtml(t('social.community.formatting_hint')) + ' ' : ''}${escapeHtml(t('social.community.hint'))}</p>
      <div class="community-output" id="${fieldId}-preview" data-community-output hidden></div>
    </div>`;
  }

  function wireCommunityEditors(root) {
    for (const editor of $$('[data-community-editor]', root)) {
      const field = $('textarea', editor);
      const count = $('[data-community-count]', editor);
      const preview = $('[data-community-preview]', editor);
      const output = $('[data-community-output]', editor);
      const update = () => {
        // Count Unicode scalar values like the server, not UTF-16 code units.
        const size = Array.from(field.value).length;
        count.textContent = formatNumber(size) + ' / ' + formatNumber(5000);
        count.classList.toggle('field-error', size > 5000);
        field.setCustomValidity(size > 5000 ? count.textContent : '');
        preview.disabled = size > 5000 || !field.value.trim();
        preview.setAttribute('aria-expanded', 'false');
        output.hidden = true;
        output.replaceChildren();
      };
      if (field.name === 'bio') wireBioToolbar(editor, field);
      field.addEventListener('input', update);
      update();
      wireReferencePicker(editor, field);
      preview.addEventListener('click', () => {
        output.hidden = !output.hidden;
        preview.setAttribute('aria-expanded', String(!output.hidden));
        if (output.hidden) return;
        output.innerHTML = communityText(field.value, field.name === 'bio');
        wireCommunityText(output);
      });
    }
  }

  /** Nothing is chosen until the player chooses: the first option is empty unless there is a `value`. */
  function choiceHtml({ fieldId, name, label, options, value = '', empty = '', required = true }) {
    const items = options.map(([key, text]) => `<option value="${escapeHtml(key)}"${String(key) === String(value) ? ' selected' : ''}>${escapeHtml(text)}</option>`);
    return `<div class="field"><label for="${fieldId}">${escapeHtml(label)}</label><select id="${fieldId}" name="${name}"${required ? ' required' : ''} aria-describedby="${fieldId}-error">${empty ? `<option value="">${escapeHtml(empty)}</option>` : ''}${items.join('')}</select><p class="field-error" id="${fieldId}-error" hidden></p></div>`;
  }

  /** A form in a dialog. `fields` is HTML; `task(fields, form)` gives the text of the success. */
  function formDialog({ title, text = '', fields, submit, danger = false, task, opened = () => {} }) {
    const dialog = document.createElement('dialog');
    dialog.className = 'wide-dialog';
    dialog.setAttribute('aria-labelledby', 'form-dialog-title');
    dialog.innerHTML = `<h2 id="form-dialog-title">${escapeHtml(title)}</h2>${text ? `<p>${escapeHtml(text)}</p>` : ''}<form method="post" novalidate>${fields}<p class="form-feedback" role="status"></p><div class="dialog-actions"><button type="button" class="secondary" data-close>${escapeHtml(t('shell.cancel'))}</button><button type="submit"${danger ? ' class="danger"' : ''}>${escapeHtml(submit)}</button></div></form>`;
    document.body.append(dialog);
    const form = $('form', dialog);
    whenSent(form, async (inputs) => {
      const done = await task(inputs, form);
      if (done === false) return;
      dialog.close();
      if (done) notify({ tone: 'good', id: 'order', text: done });
    });
    dialog.addEventListener('close', () => dialog.remove(), { once: true });
    openDialog(dialog);
    opened(form);
  }

  /** Hears of live events while `root` is in the page. A topic is the first part of a type, or all of it. */
  function follow(root, topics, run) {
    const stop = realtime.on((event) => {
      if (!root.isConnected) return stop();
      const type = event.data?.eventType || '';
      if (event.type === 'resync' || topics.includes(type) || topics.includes(type.split('.')[0])) run(event.data?.payload || {}, event.type === 'resync' ? 'resync' : type);
    });
  }

  const tabStrip = (label, tabs, chosen) => `<div class="tabs" role="tablist" aria-label="${escapeHtml(label)}">${tabs.map(([name, text, count = 0]) => `<button type="button" class="tab" role="tab" id="tab-${name}" aria-controls="panel-${name}" aria-selected="${name === chosen}" data-tab="${name}">${escapeHtml(text)}${count ? ` <span class="count-badge">${formatNumber(count)}</span>` : ''}</button>`).join('')}</div>`;
  const tabPanel = (name, chosen, contents) => `<div id="panel-${name}" role="tabpanel" aria-labelledby="tab-${name}"${name === chosen ? '' : ' hidden'}>${contents}</div>`;
  /** The tab chosen before, else the one in the address, else the first. */
  const wantedTab = (root, tabs) => [root.dataset.tab, query().get('tab')].find((name) => tabs.some(([known]) => known === name)) || tabs[0][0];
  /** Keeps the choice, also in the address, so that a reload shows the same. */
  const keepTab = (root) => wireTabs($('.tabs', root), (tab) => {
    root.dataset.tab = tab.dataset.tab;
    playerPaths.select('tab', tab.dataset.tab);
  });

  const panelHead = (title, count = null, action = '') => `<div class="panel-heading"><h2>${escapeHtml(title)}</h2>${count === null ? '' : `<span class="count-badge">${formatNumber(count)}</span>`}${action}</div>`;

  /** A player whose account is gone has no name and no page. */
  const playerLink = (player, name) => (name ? `<a class="player-link" href="/players?id=${id(player)}">${playerName(name)}</a>` : `<span class="idle">${escapeHtml(t('social.deleted_player'))}</span>`);
  const allianceLink = (alliance, tag, name = '') => `<a href="/alliance?id=${id(alliance)}"><bdi>[${escapeHtml(tag)}]${name ? ` ${escapeHtml(name)}` : ''}</bdi></a>`;
  const amountOf = ({ resource, amount }) => `<span class="amount resource-${escapeHtml(resource)}">${icon(resource)}<span class="sr-only">${escapeHtml(RESOURCE_LABELS[resource]?.() ?? pretty(resource))}</span>${formatNumber(amount)}</span>`;
  const amountText = ({ resource, amount }) => t('gameplay.amount_of', { amount: numeric(amount), name: resourceName(resource) });
  const countdown = (unix) => `<time class="queue-time" data-ends="${numeric(unix) * 1000}">${escapeHtml(formatDuration(numeric(unix) - serverNow() / 1000))}</time>`;

  /** `older(last)` loads the page before `last`; the button goes when there is no more. */
  function wireOlder(root, selector, list, older, row, size, wire = () => {}) {
    const button = $(selector, root);
    button?.addEventListener('click', () => withButtonLock(button, async () => {
      try {
        const items = await older(button.dataset.before);
        list().insertAdjacentHTML('beforeend', items.map(row).join(''));
        wire();
        if (items.length < size) button.remove(); else button.dataset.before = items.at(-1).id;
      } catch (error) { tellRefusal(error); }
    }));
  }
  const olderButton = (items, size) => (items.length === size ? `<button type="button" class="secondary compact-button" data-older data-before="${escapeHtml(items.at(-1).id)}">${escapeHtml(t('social.older'))}</button>` : '');

  /** The way to the pages beside this one, which `data-page` names. */
  function pager(current, pages) {
    const step = (to, label, why) => `<button type="button" class="secondary compact-button" data-page="${to}"${refusal(why)}>${escapeHtml(label)}</button>`;
    return `<nav class="pager" aria-label="${escapeHtml(t('social.rank.pages'))}">${step(current - 1, t('social.previous'), current <= 1 && t('tooltips.first_page'))}<span>${escapeHtml(t('social.page_of', { page: current, pages }))}</span>${step(current + 1, t('social.next'), current >= pages && t('tooltips.last_page'))}</nav>`;
  }

  // --- Blocking and reporting, from wherever a player is met ---

  const REPORT_REASONS = ['insult', 'harassment', 'spam', 'illegal', 'real_money', 'other'];
  /** `address` takes `{ reason, note }` and what is in `target`. */
  function reportFlag(label, attribute = 'data-report') {
    return `<button type="button" class="tool report-flag" ${attribute} aria-label="${escapeHtml(label)}"${tipText(label)}>${icon('flag')}</button>`;
  }

  function openReport({ title, address, target = {}, subjects = [] }) {
    const subject = subjects.length ? choiceHtml({
      fieldId: 'report-subject', name: 'kind', label: t('social.report.subject'),
      options: subjects, value: target.kind
    }) : '';
    formDialog({
      title, text: t('social.report.text'), submit: t('social.report.send'), danger: true,
      fields: subject + choiceHtml({ fieldId: 'report-reason', name: 'reason', label: t('social.report.reason'), empty: t('social.choose'), options: REPORT_REASONS.map((reason) => [reason, t(`social.report.reason_${reason}`)]) })
        + fieldHtml({ fieldId: 'report-note', name: 'note', label: t('social.report.note'), kind: 'textarea', rows: 3, max: 500, required: false }),
      task: async (inputs) => {
        await send(address, { ...target, ...(subjects.length ? { kind: inputs.kind.value } : {}), reason: inputs.reason.value, ...(inputs.note.value.trim() ? { note: inputs.note.value.trim() } : {}) });
        return t('social.report.done');
      }
    });
  }

  const BLOCK_SCOPES = () => [['all', t('social.block.scope_all')], ['chat', t('social.block.scope_chat')], ['messages', t('social.block.scope_messages')]];
  function blockChanged(playerId, scope, previousScope) {
    document.dispatchEvent(new CustomEvent('playerblockchange', { detail: { playerId, scope, previousScope } }));
  }
  async function openBlock(username, done = () => {}, target) {
    let existing = target && typeof target === 'object' ? target : null;
    if (!existing) {
      try {
        const blocks = await api('/api/player-blocks');
        existing = blocks.find(block => target ? String(block.blockedUserId) === String(target)
          : block.username.toLowerCase() === username.trim().toLowerCase());
      } catch (error) { return tellRefusal(error); }
    }
    const playerId = existing?.blockedUserId ?? target;
    const name = existing?.username ?? username;
    const options = BLOCK_SCOPES();
    if (existing) options.push(['none', t('social.block.undo')]);
    formDialog({
      title: t('social.block.title', { name }), text: t('social.block.text'), submit: t('social.block.confirm'),
      fields: `<fieldset class="stacked-form" id="block-scope"><legend>${escapeHtml(t('social.block.scope'))}</legend>
        ${options.map(([value, label]) => `<label class="check-line"><input type="radio" name="scope" value="${value}"${value === (existing?.scope ?? 'all') ? ' checked' : ''}><span>${escapeHtml(label)}</span></label>`).join('')}</fieldset>`,
      task: async (inputs) => {
        const scope = inputs.scope.value;
        if (scope === 'none') {
          await unblock(playerId, existing.scope);
          done(null);
          return t('social.block.undone', { name });
        }
        if (scope === existing?.scope) return;
        // The API replaces the whole record, including the player's private note.
        const block = await send('/api/player-blocks', {
          ...(playerId ? { blockedUserId: Number(playerId) } : { username }), scope,
          ...(existing?.reason != null ? { reason: existing.reason } : {})
        });
        blockChanged(block.blockedUserId, block.scope, existing?.scope);
        done(block);
        return t('social.block.done', { name: block.username });
      }
    });
  }
  async function unblock(player, previousScope) {
    const answer = await api(`/api/player-blocks/${id(player)}`, { method: 'DELETE' });
    blockChanged(player, null, previousScope);
    return answer;
  }

  /** Seconds since 1970 of `unix:1700000000`, a number or an ISO date. */
  function unixOf(value) {
    const seconds = Number(String(value).replace(/^unix:/, ''));
    return Number.isFinite(seconds) ? seconds : Date.parse(value) / 1000;
  }
  const isMoment = (value) => value !== null && value !== undefined && value !== '' && Number.isFinite(unixOf(value));
  const momentOf = (value) => (isMoment(value) ? moment(unixOf(value)) : '–');
  const shortOf = (value) => (isMoment(value) ? shortMoment(unixOf(value)) : '');

