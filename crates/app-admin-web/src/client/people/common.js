  (() => {
  // --- People and safety: shared parts -----------------------------------------
  // Everything a player wrote or chose goes through `escapeHtml` and `dir="auto"`.

  const DAY = 86400;
  const PAGE_SIZE = 25;
  const nothing = '&ndash;';
  const query = () => new URLSearchParams(window.location.search);
  const say = (key, values) => escapeHtml(t(key, values));
  const written = (text) => `<span dir="auto">${escapeHtml(text)}</span>`;
  /** A quotation of what somebody wrote: text, never HTML. */
  const quote = (text) => `<blockquote class="written" dir="auto">${escapeHtml(text)}</blockquote>`;
  const time = (unix) => unix === null || unix === undefined ? nothing
    : `<time datetime="${escapeHtml(new Date(unix * 1000).toISOString())}">${escapeHtml(formatDateTime(unix * 1000))}</time>`;
  const place = ({ galaxy, system, position }) => `[${numeric(galaxy)}:${numeric(system)}:${numeric(position)}]`;
  const pageLink = (path, text) => `<a href="${escapeHtml(`${apiPrefix}${path}`)}">${text}</a>`;
  /** A name for a code of the API, or the code in words. */
  const named = (prefix, code) => texts[`${prefix}.${code}`] ? t(`${prefix}.${code}`) : pretty(code);

  /** A player: their name, or the number where the API gives no name. */
  function player(id, name = '', shardId = pageShard()) {
    if (!id) return name ? written(name) : nothing;
    const shown = name ? written(name) : say('people.number', { id: String(id) });
    return can('user:read') ? pageLink(`/players${search({ id: Number(id), shard: shardId })}`, shown) : shown;
  }

  /** The shard of what this page shows. Links of lists carry it. */
  const pageShard = () => query().get('shard') || undefined;
  /**
   * A request about what this page shows, or about a row with `shardId`. If an
   * old link names no shard, the API finds it by the number.
   */
  const rowApi = (path, options = {}, shardId = pageShard()) => staffApi(path, { ...options, headers: { ...shardOf({ shardId }), ...options.headers } });

  let ownId = 0;
  const knowMyself = async () => { ownId = (await whatWaits()).userId; };
  // The detail endpoint checks the acting session, active role and home shard.
  // Never infer that exception from a wildcard permission or a matching local id.
  function mayGrantSelf(row) {
    return ownId > 0 && row.id === ownId && row.canSelfGrant === true
      && Array.isArray(row.roles) && row.roles.some(role => role === 'superadmin' || role === 'admin')
      && (!pageShard() || row.shardId == null || String(row.shardId) === pageShard());
  }
  /** Lists name staff by number. Nobody means that a rule or the system did it. */
  const staff = (id) => {
    if (!id) return say('people.system');
    return id === ownId ? say('people.you') : say('people.staff', { id: String(id) });
  };

  const facts = (entries) => `<dl class="figures facts">${entries.filter(Boolean).map(([label, html]) => `<div><dt>${escapeHtml(label)}</dt><dd>${html}</dd></div>`).join('')}</dl>`;
  const section = (title, html, tools = '') => `<section class="panel"><div class="panel-heading"><h2>${escapeHtml(title)}</h2>${tools}</div>${html}</section>`;
  const button = (action, label, { id = '', tone = 'secondary', about = '', value = '' } = {}) =>
    `<button type="button" class="${tone} compact-button" data-act="${action}"${id === '' ? '' : ` data-id="${escapeHtml(id)}"`}${value === '' ? '' : ` data-value="${escapeHtml(value)}"`}>${escapeHtml(label)}${about ? `<span class="sr-only"> ${escapeHtml(about)}</span>` : ''}</button>`;

  /** Any JSON as a list of names and values, for evidence and audit entries. */
  function details(value, depth = 0) {
    if (value === null || value === undefined || value === '') return nothing;
    if (typeof value === 'boolean') return say(value ? 'people.yes' : 'people.no');
    if (typeof value === 'number') return escapeHtml(formatNumber(value));
    if (typeof value !== 'object') return written(value);
    if (depth > 5) return `<code dir="ltr">${escapeHtml(JSON.stringify(value))}</code>`;
    if (Array.isArray(value)) {
      if (!value.length) return nothing;
      return `<ul class="plain-list">${value.map((item) => `<li>${details(item, depth + 1)}</li>`).join('')}</ul>`;
    }
    const entries = Object.entries(value);
    if (!entries.length) return nothing;
    // A ban or mute without an end is for good. A dash would hide what is decided.
    const forGood = (name, item) => name === 'endsAtUnix' && item === null && Object.entries(value).some(([other, set]) => other === 'userId' || other === 'reason' && set);
    return `<dl class="details">${entries.map(([name, item]) => `<div><dt>${escapeHtml(pretty(name.replace(/AtUnix$|Unix$/, '').replace(/([a-z])([A-Z])/g, '$1 $2').toLowerCase()))}</dt><dd>${forGood(name, item) ? say('people.lasts.for_good') : /Unix$/.test(name) && Number.isInteger(item) ? time(item) : /(Id|Ids|^id)$/.test(name) && typeof item === 'number' ? escapeHtml(String(item)) : details(item, depth + 1)}</dd></div>`).join('')}</dl>`;
  }

  /** A list in pages. `load`, `cursor` and `at` are those of `shardPages`. */
  function pagedList(target, { label, load, draw, cursor, at }) {
    const page = shardPages({ load, cursor, at, size: PAGE_SIZE });
    let number = 0;
    async function show() {
      const turn = target._turn = (target._turn || 0) + 1;
      loading(target, label);
      let found;
      try { found = await page(number); }
      catch (error) { if (turn === target._turn) failure(target, error, show); return; }
      // A slow answer of an earlier search must not replace a later one.
      if (turn !== target._turn) return;
      const { rows, more, missing } = found;
      const controls = number || more
        ? `<nav class="pages" aria-label="${escapeHtml(label)}"><button type="button" class="secondary compact-button" data-page="back"${number ? '' : refusal(t('tooltips.first_page'))}>${say('people.page.back')}</button><span>${say('people.page', { number: String(number + 1) })}</span><button type="button" class="secondary compact-button" data-page="next"${more ? '' : refusal(t('tooltips.last_page'))}>${say('people.page.next')}</button></nav>`
        : '';
      target.innerHTML = `${missingShards(missing)}${draw(rows)}${controls}`;
      $$('[data-page]', target).forEach((control) => control.addEventListener('click', () => withButtonLock(control, () => {
        number += control.dataset.page === 'back' ? -1 : 1;
        return show();
      })));
      finish(target);
    }
    return show();
  }

  /** The search part of an address, without what is empty. */
  function search(values) {
    const parts = new URLSearchParams();
    Object.entries(values).forEach(([name, value]) => {
      if (value !== undefined && value !== null && value !== '') parts.set(name, String(value));
    });
    const text = parts.toString();
    return text ? `?${text}` : '';
  }

  /** A labelled control. `options`: pairs of value and text make it a list. */
  function control({ name, label, hint = '', type = 'text', value = '', options = null, required = false, rows = 0, attributes = '' }) {
    const id = `field-${name}`;
    const described = `aria-describedby="${hint ? `${id}-hint ` : ''}${id}-error"`;
    const common = `id="${id}" name="${name}" ${described}${required ? ' required' : ''} ${attributes}`;
    if (type === 'checkbox') return `<div class="field-check"><label for="${id}"><input type="checkbox" ${common}${value ? ' checked' : ''}> ${escapeHtml(label)}</label>${hint ? `<p class="field-hint" id="${id}-hint">${escapeHtml(hint)}</p>` : ''}<p class="field-error" id="${id}-error" hidden></p></div>`;
    let input;
    if (options) input = `<select ${common}>${options.map(([key, text]) => `<option value="${escapeHtml(key)}"${String(key) === String(value) ? ' selected' : ''}>${escapeHtml(text)}</option>`).join('')}</select>`;
    else if (rows) input = `<textarea rows="${rows}" ${common}>${escapeHtml(value)}</textarea>`;
    else input = `<input type="${type}" value="${escapeHtml(value)}" ${common}>`;
    return `<div class="field" data-field="${name}"><label for="${id}">${escapeHtml(label)}</label>${input}${hint ? `<p class="field-hint" id="${id}-hint">${escapeHtml(hint)}</p>` : ''}<p class="field-error" id="${id}-error" hidden></p></div>`;
  }

  /**
   * Asks before a change and makes it. The dialog says whom it hits (`target`,
   * HTML) and what follows (`effect`, text or a function of the form). `send`
   * gets the form, the reason and a command id; the id belongs to the dialog,
   * so a second click, a repeated step-up or a new try after a lost answer
   * makes the change once. Resolves to the answer, or to `null` if it was
   * closed.
   */
  function act({ title, target = '', effect = '', fields = [], confirm, tone = 'danger', reason = true, reasonHint = '', wire = null, send }) {
    return new Promise((resolve) => {
      const commandId = crypto.randomUUID();
      const dialog = document.createElement('dialog');
      dialog.className = 'act';
      dialog.setAttribute('aria-labelledby', 'act-title');
      dialog.setAttribute('aria-describedby', 'act-about');
      const asked = reason ? reasonField('act-reason') : '';
      dialog.innerHTML = `<h2 id="act-title">${escapeHtml(title)}</h2><div id="act-about">${target ? `<div class="act-target">${target}</div>` : ''}<p data-effect></p></div>
        <form class="stacked-form" method="post" novalidate>${fields.map(control).join('')}${asked}<p class="form-feedback" role="status"></p>
        <div class="dialog-actions"><button type="button" class="secondary" data-close>${say('shell.cancel')}</button><button type="submit" class="${tone}">${escapeHtml(confirm)}</button></div></form>`;
      document.body.append(dialog);
      const form = $('form', dialog);
      if (reasonHint) $('#act-reason-hint').textContent = reasonHint;
      const node = $('[data-effect]', dialog);
      const refresh = () => {
        const text = typeof effect === 'function' ? effect(form) : effect;
        node.textContent = text;
        node.hidden = !text;
      };
      wire?.(form);
      refresh();
      form.addEventListener('input', () => { refresh(); });
      form.addEventListener('change', () => { refresh(); });
      let answer = null;
      form.addEventListener('submit', (event) => {
        event.preventDefault();
        if (!validateForm(form)) return;
        submitForm(form, t('admin.saving'), async () => {
          answer = await send({ form, values: form.elements, commandId, reason: reason ? form.elements.reason.value.trim() : undefined }) ?? {};
          dialog.close();
        });
      });
      dialog.addEventListener('close', () => { dialog.remove(); resolve(answer); }, { once: true });
      openDialog(dialog);
      ($('input, select, textarea', form) || $('[type="submit"]', form)).focus();
    });
  }

  /** `act` for one POST of the admin API, with `commandId` and `reason`. `shardId`: that of a row in a list. */
  const change = (path, options) => act({
    ...options,
    send: async (sent) => rowApi(path, { method: 'POST', body: jsonBody({ commandId: sent.commandId, reason: sent.reason, ...(options.body ? options.body(sent) : {}) }) }, options.shardId)
  });

  const done = (text) => notify({ tone: 'good', text });

  /** How long a ban or mute lasts: a choice, and a time for one of them. */
  function lasting(choices) {
    const ends = {};
    const now = Math.floor(Date.now() / 1000);
    const chosen = (form) => form.elements.lasts.value;
    const read = (form) => {
      const choice = chosen(form);
      if (choice === 'for_good') return null;
      if (choice === 'until') {
        const at = Math.floor(new Date(form.elements.until.value).getTime() / 1000);
        return Number.isFinite(at) ? at : undefined;
      }
      // Fixed when it is first chosen, so that a repeated request is the same.
      return choice ? (ends[choice] ||= now + Number(choice)) : undefined;
    };
    return {
      fields: [
        { name: 'lasts', label: t('people.lasts'), required: true, options: [['', t('people.lasts.choose')], ...choices.map((seconds) => [seconds, formatDuration(seconds)]), ['until', t('people.lasts.until')], ['for_good', t('people.lasts.for_good')]] },
        { name: 'until', label: t('people.lasts.until_label'), type: 'datetime-local', required: true, attributes: 'disabled' }
      ],
      wire(form) {
        const field = $('[data-field="until"]', form);
        const show = () => {
          const own = chosen(form) === 'until';
          field.hidden = !own;
          form.elements.until.disabled = !own;
        };
        form.elements.lasts.addEventListener('change', show);
        show();
      },
      read,
      /** Throws a problem at its field. */
      take(form) {
        const at = read(form);
        if (at !== null && !(at > Date.now() / 1000)) {
          fieldError(form.elements.until, t('people.lasts.past'));
          form.elements.until.focus();
          throw new Error('');
        }
        return at;
      },
      text(form, keys) {
        const at = read(form);
        if (at === undefined) return t(keys.open);
        return at === null ? t(keys.good) : t(keys.until, { until: formatDateTime(at * 1000) });
      }
    };
  }

  /** Handles clicks on `[data-act]` in `root`: `{ name: (button) => ... }`. */
  function wireActions(root, actions) {
    root._actions = actions;
    if (root._wired) return;
    root._wired = true;
    root.addEventListener('click', (event) => {
      const pressed = event.target.closest('[data-act]');
      const action = pressed && root.contains(pressed) && root._actions[pressed.dataset.act];
      if (action) withButtonLock(pressed, async () => {
        try { await action(pressed); }
        catch (error) { notify({ tone: 'danger', text: error.message }); }
      });
    });
  }

  /** Tabs. `entries`: `[key, label, html]`; empty ones are left out. */
  function tabbed(label, entries, chosen) {
    const shown = entries.filter(Boolean);
    const open = shown.some(([key]) => key === chosen) ? chosen : shown[0][0];
    return `<div class="tabs" role="tablist" aria-label="${escapeHtml(label)}">${shown.map(([key, text]) => `<button type="button" class="tab" role="tab" id="tab-${key}" data-tab="${key}" aria-controls="part-${key}" aria-selected="${key === open}">${escapeHtml(text)}</button>`).join('')}</div>
      ${shown.map(([key, , html]) => `<div role="tabpanel" id="part-${key}" aria-labelledby="tab-${key}" tabindex="0"${key === open ? '' : ' hidden'}>${html}</div>`).join('')}`;
  }

  const back = (path, text) => `<p class="back">${pageLink(path, escapeHtml(text))}</p>`;

  /** Number of a detail page from its address, or 0 for the list. */
  const chosenId = (name = 'id') => {
    const id = Number(query().get(name));
    return Number.isSafeInteger(id) && id > 0 ? id : 0;
  };

