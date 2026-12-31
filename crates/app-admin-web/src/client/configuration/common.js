  // --- Changing something on the configuration pages --------------------------

  const NOTICE_LOCALES = ['en-US', 'de-DE', 'es-ES', 'fr-FR', 'it-IT', 'pt-PT'];
  const languageName = (locale) => new Intl.DisplayNames([language], { type: 'language' }).of(locale);

  /** Somebody else was faster. The server saved nothing. */
  const CHANGED_MEANWHILE = new Set(['changed_meanwhile', 'policy_changed', 'rule_changed']);

  /** The state of the data. Read it before the data that a change starts from. */
  const readRevision = async (headers = {}) => (await staffApi('/api/admin/revision', { headers })).revision;
  /** Rows from several shards name theirs. A change goes to the same one. */
  const shardOf = (row) => row?.shardId === undefined || row.shardId === null ? {} : { 'X-Universus-Shard': String(row.shardId) };
  /** Something about one universe goes to the shard that holds it now. */
  const universeOf = (row) => row?.universeId ? { 'X-Universus-Universe': String(row.universeId) } : {};
  /** All shards and their universes, for a form that has to ask which one. */
  const readPlaces = () => staffApi('/api/admin/places');
  /** The shard for something new: the one that still takes universes and has the fewest players. */
  const suggestedShard = (shards) => shards.filter((shard) => shard.takesUniverses).sort((a, b) => a.players - b.players)[0]?.shardId;

  // Amounts are whole numbers of the smallest unit. Text is turned into them
  // digit by digit, because 0.29 * 100 is not 29.
  function toUnits(text, digits) {
    const match = /^(\d{1,15})(?:[.,](\d+))?$/.exec(String(text).trim());
    if (!match || (match[2] || '').length > digits) return null;
    const units = Number(match[1] + (match[2] || '').padEnd(digits, '0'));
    return Number.isSafeInteger(units) ? units : null;
  }
  function fromUnits(units, digits, trim = false) {
    if (!digits) return String(units);
    const text = String(units).padStart(digits + 1, '0');
    const whole = `${text.slice(0, -digits)}.${text.slice(-digits)}`;
    return trim ? whole.replace(/\.?0+$/, '') : whole;
  }
  // The minor units of ISO 4217 as the server counts them. Browsers have a table
  // of their own that differs for some currencies.
  const NO_DECIMALS = 'BIF CLP DJF GNF ISK JPY KMF KRW PYG RWF UGX VND VUV XAF XOF XPF';
  const THREE_DECIMALS = 'BHD IQD JOD KWD LYD OMR TND';
  const currencyDigits = (currency) => NO_DECIMALS.includes(currency) ? 0 : THREE_DECIMALS.includes(currency) ? 3 : 2;
  const formatMoney = (minor, currency) => {
    const sign = minor < 0 ? '-' : '';
    const digits = currencyDigits(currency);
    return new Intl.NumberFormat(language, { style: 'currency', currency, minimumFractionDigits: digits, maximumFractionDigits: digits }).format(`${sign}${fromUnits(Math.abs(minor), digits)}`);
  };

  const twoDigits = (value) => String(value).padStart(2, '0');
  /** Unix seconds as the value of a `datetime-local` field, in local time. */
  function localTime(seconds) {
    if (seconds === null || seconds === undefined) return '';
    const at = new Date(seconds * 1000);
    return `${at.getFullYear()}-${twoDigits(at.getMonth() + 1)}-${twoDigits(at.getDate())}T${twoDigits(at.getHours())}:${twoDigits(at.getMinutes())}`;
  }

  /**
   * One kind of field: how it looks, what it holds and how to show its value.
   * A field is `{ name, label, type, hint, optional, ... }`; its value is what
   * the API takes, `null` for an empty optional one.
   */
  const FIELD_TYPES = {
    fundingUtc: {
      input: (field, value, attributes) => {
        const utc = value ? new Date(Number(value) * 1000).toISOString().slice(0, 19) : '';
        return `<input ${attributes} type="datetime-local" step="1" min="1970-01-01T00:00" max="9999-12-31T23:59:59" value="${utc}">`;
      },
      read: (field, input) => input.value ? String(Date.parse(input.value + 'Z') / 1000) : '',
      show: (field, value) => new Date(Number(value) * 1000).toISOString().replace('T', ' ').slice(0, 19) + ' UTC'
    },
    text: {
      input: (field, value, attributes) => `<input ${attributes} maxlength="${field.max || 200}" value="${escapeHtml(value ?? '')}"${field.placeholder ? ` placeholder="${escapeHtml(field.placeholder)}"` : ''} autocomplete="off">`,
      read: (field, input) => input.value.trim()
    },
    area: {
      input: (field, value, attributes) => `<textarea ${attributes} rows="${field.rows || 3}" maxlength="${field.max || 2000}">${escapeHtml(value ?? '')}</textarea>`,
      read: (field, input) => input.value.trim()
    },
    whole: {
      input: (field, value, attributes) => `<input ${attributes} type="number" step="1"${field.min === undefined ? '' : ` min="${field.min}"`}${field.max === undefined ? '' : ` max="${field.max}"`} value="${escapeHtml(value ?? '')}">`,
      read: (field, input) => input.value === '' ? null : Number(input.value),
      show: (field, value) => formatNumber(value)
    },
    /** A decimal that the API takes as a whole number of its last digit. */
    units: {
      input: (field, value, attributes) => `<input ${attributes} inputmode="decimal" autocomplete="off" value="${value === null || value === undefined ? '' : escapeHtml(fromUnits(value, field.digits, field.trim))}">`,
      read: (field, input) => input.value.trim() === '' ? null : toUnits(input.value, field.digits),
      problem: (field, input, value) => {
        if (input.value.trim() === '') return '';
        if (value === null) return t('configuration.field.decimal', { count: field.digits });
        if (field.min !== undefined && value < field.min) return t('configuration.field.at_least', { min: fromUnits(field.min, field.digits, field.trim) });
        if (field.max !== undefined && value > field.max) return t('configuration.field.at_most', { max: fromUnits(field.max, field.digits, field.trim) });
        return '';
      },
      show: (field, value) => field.currency ? formatMoney(value, field.currency) : fromUnits(value, field.digits, field.trim)
    },
    /** Never starts with an answer that nobody gave. */
    choice: {
      input: (field, value, attributes) => `<select ${attributes}>${field.optional ? `<option value="">${escapeHtml(field.none || t('configuration.none'))}</option>` : field.options.some(([key]) => String(key) === String(value ?? '')) ? '' : `<option value="" selected disabled>${escapeHtml(t('configuration.choose'))}</option>`}${field.options.map(([key, label]) => `<option value="${escapeHtml(key)}"${String(key) === String(value ?? '') ? ' selected' : ''}>${escapeHtml(label)}</option>`).join('')}</select>`,
      read: (field, input) => {
        const found = field.options.find(([key]) => String(key) === input.value);
        return found ? found[0] : null;
      },
      show: (field, value) => field.options.find(([key]) => key === value)?.[1] ?? String(value)
    },
    check: {
      read: (field, input) => input.checked,
      show: (field, value) => t(value ? 'configuration.on' : 'configuration.off')
    },
    time: {
      input: (field, value, attributes) => {
        field.value = value;
        return `<input ${attributes} type="datetime-local" value="${escapeHtml(localTime(value))}">`;
      },
      read: (field, input) => {
        if (!input.value) return null;
        // The field has no seconds; an untouched one keeps its own.
        if (input.value === localTime(field.value)) return field.value;
        return Math.floor(new Date(input.value).getTime() / 1000);
      },
      show: (field, value) => formatDateTime(value * 1000)
    },
    /** A day of the calendar as `YYYY-MM-DD`, from `min` to `max`. */
    day: {
      input: (field, value, attributes) => `<input ${attributes} type="date" value="${escapeHtml(value ?? '')}">`,
      read: (field, input) => input.value || null,
      problem: (field, input, value) => value && (value < field.min || value > field.max) ? t('configuration.field.day', { min: showDay(field.min), max: showDay(field.max) }) : '',
      show: (field, value) => showDay(value)
    },
    lines: {
      input: (field, value, attributes) => `<textarea ${attributes} rows="${field.rows || 3}" spellcheck="false">${escapeHtml((value || []).join('\n'))}</textarea>`,
      read: (field, input) => [...new Set(input.value.split(/[\n,]+/).map((line) => line.trim()).filter(Boolean))],
      show: (field, value) => value.length ? value.join(', ') : t('configuration.none')
    },
    several: {
      group: true,
      input: (field, value, attributes, id) => `<div class="check-list">${field.options.map(([key, label], index) => `<div class="field field-check"><input type="checkbox" id="${id}-${index}" value="${escapeHtml(key)}"${(value || []).includes(key) ? ' checked' : ''}><label for="${id}-${index}">${escapeHtml(label)}</label></div>`).join('')}</div>`,
      read: (field, node) => {
        const chosen = $$('input:checked', node).map((input) => input.value);
        return field.options.map(([key]) => key).filter((key) => chosen.includes(String(key)));
      },
      show: (field, value) => value.length ? value.map((key) => field.options.find(([known]) => known === key)?.[1] ?? key).join(', ') : t('configuration.none')
    },
    /** Rows of `columns`, each a small field. With `fixed` their number stays. `summary(rows)` is one more line when they are shown. */
    table: {
      group: true,
      input: (field, value, attributes, id) => `<div class="field-rows" data-rows>${(value || []).map((row, index) => tableRow(field, row, `${id}-${index}`)).join('')}</div>${field.fixed ? '' : `<button type="button" class="secondary compact-button" data-add-row="${escapeHtml(field.name)}">${icon('plus')}${escapeHtml(field.add || t('configuration.field.add_row'))}</button>`}`,
      read: (field, node) => $$('[data-row]', node).map((row) => {
        const old = JSON.parse(row.dataset.row);
        return field.columns.reduce((values, column) => {
          const value = FIELD_TYPES[column.type || 'text'].read(column, $(`[name="${column.name}"]`, row));
          return { ...values, [column.name]: value === '' && column.optional ? null : value };
        }, old);
      }),
      problem: (field, node) => {
        for (const row of $$('[data-row]', node)) {
          for (const column of field.columns) {
            const input = $(`[name="${column.name}"]`, row);
            const type = FIELD_TYPES[column.type || 'text'];
            const problem = fieldProblem(input) || type.problem?.(column, input, type.read(column, input));
            if (problem) { input.focus(); return `${column.label}: ${problem}`; }
          }
        }
        return '';
      },
      show: (field, value) => value.length ? value.map((row) => field.showRow ? field.showRow(row) : field.columns.filter(({ name }) => row[name] !== null && row[name] !== undefined && row[name] !== '').map((column) => `${column.label}: ${showValue(column, row[column.name])}`).join(', ')).concat(field.summary?.(value) || []).join('\n') : t('configuration.none')
    },
    /** One text per language. English is what everybody else gets. */
    texts: {
      group: true,
      input: (field, value, attributes, id) => NOTICE_LOCALES.map((locale, index) => `<div class="field"><label for="${id}-${index}">${escapeHtml(languageName(locale))}${index ? ` ${escapeHtml(t('configuration.optional'))}` : ''}</label><textarea id="${id}-${index}" rows="2" maxlength="${field.max || 500}" lang="${locale}" data-locale="${locale}">${escapeHtml(value?.[locale] ?? '')}</textarea></div>`).join(''),
      read: (field, node) => Object.fromEntries($$('[data-locale]', node).map((input) => [input.dataset.locale, input.value.trim()]).filter(([, text]) => text)),
      problem: (field, node, value) => {
        const filled = Object.keys(value).length > 0;
        return (filled && !value['en-US']) || (!field.optional && !filled) ? t('configuration.field.english') : '';
      },
      show: (field, value) => Object.keys(value).length ? Object.entries(value).map(([locale, text]) => `${languageName(locale)}: ${text}`).join('\n') : t('configuration.none')
    }
  };

  /** What a row holds beside its columns stays in it. */
  function tableRow(field, row, id) {
    return `<div class="field-row" data-row="${escapeHtml(JSON.stringify(row))}">${field.rowTitle ? `<strong>${escapeHtml(field.rowTitle(row))}</strong>` : ''}${field.columns.map((column) => {
      const name = `${id}-${column.name}`;
      const type = FIELD_TYPES[column.type || 'text'];
      return `<div class="field"><label for="${name}">${escapeHtml(column.label)}</label>${type.input(column, row[column.name], `id="${name}" name="${column.name}"${column.optional ? '' : ' required'}`)}</div>`;
    }).join('')}${field.fixed ? '' : `<button type="button" class="secondary compact-button" data-remove-row>${icon('close')}<span class="sr-only">${escapeHtml(t('configuration.field.remove_row'))}</span></button>`}</div>`;
  }
  let addedRows = 0;
  /** The buttons of `table` fields inside a dialog, and fields that only some answers need. */
  function wireRows(node, fields) {
    node.addEventListener('change', (event) => {
      for (const { name, onlyIf } of fields) {
        if (onlyIf?.[0] === event.target.name) $(`.field:has(> [name="${name}"])`, node).hidden = event.target.value !== onlyIf[1];
      }
    });
    node.addEventListener('click', (event) => {
      const remove = event.target.closest('[data-remove-row]');
      const add = event.target.closest('[data-add-row]');
      if (remove) {
        const list = remove.closest('fieldset');
        remove.closest('[data-row]').remove();
        $('[data-add-row]', list).focus();
      }
      if (add) {
        const field = fields.find(({ name }) => name === add.dataset.addRow);
        const list = $('[data-rows]', add.closest('fieldset'));
        addedRows += 1;
        list.insertAdjacentHTML('beforeend', tableRow(field, field.blank || {}, `added-${addedRows}`));
        $('input, select', list.lastElementChild).focus();
      }
    });
  }

  function showValue(field, value) {
    if (value === null || value === undefined || value === '') return field.none || t('configuration.none');
    const { show } = FIELD_TYPES[field.type || 'text'];
    return show ? show(field, value) : String(value);
  }

  /** `YYYY-MM-DD` as people write it. Noon is the same day in every zone. */
  const showDay = (day) => new Intl.DateTimeFormat(language, { dateStyle: 'medium' }).format(new Date(`${day}T12:00:00`));

  function fieldHtml(field, value, prefix) {
    const id = `${prefix}-${field.name}`;
    const type = FIELD_TYPES[field.type || 'text'];
    const hint = field.hint ? `<p class="field-hint" id="${id}-hint">${escapeHtml(field.hint)}</p>` : '';
    const error = `<p class="field-error" id="${id}-error" hidden></p>`;
    const described = `aria-describedby="${field.hint ? `${id}-hint ` : ''}${id}-error"`;
    const attributes = `id="${id}" name="${escapeHtml(field.name)}" ${described}${field.optional ? '' : ' required'}${field.fixed ? ' disabled' : ''}`;
    if (field.type === 'check') {
      return `<div class="field field-check"><input type="checkbox" id="${id}" name="${escapeHtml(field.name)}" ${described}${value ? ' checked' : ''}${field.fixed ? refusal(field.hint) : ''}><label for="${id}">${escapeHtml(field.label)}</label>${hint}${error}</div>`;
    }
    if (type.group) {
      return `<fieldset id="${id}" class="field-group" tabindex="-1" ${described}><legend>${escapeHtml(field.label)}</legend>${hint}${type.input(field, value, '', id)}${error}</fieldset>`;
    }
    return `<div class="field"${field.onlyIf ? ' hidden' : ''}><label for="${id}">${escapeHtml(field.label)}${field.optional ? ` ${escapeHtml(t('configuration.optional'))}` : ''}</label>${type.input(field, value, attributes, id)}${hint}${error}</div>`;
  }

  /** `onlyIf: [name, answer]` asks a field only after that answer to a choice above it. */
  const isAsked = ({ onlyIf: [name, answer] }, values) => values[name] === answer;

  /** What the fields hold now, or `null` after showing what is wrong. */
  function readFields(fields, prefix) {
    const values = {};
    let first = null;
    for (const field of fields) {
      const input = document.getElementById(`${prefix}-${field.name}`);
      if (field.onlyIf && !isAsked(field, values)) { fieldError(input, ''); values[field.name] = null; continue; }
      const type = FIELD_TYPES[field.type || 'text'];
      const value = type.read(field, input);
      const problem = (type.group ? '' : fieldProblem(input)) || type.problem?.(field, input, value) || field.check?.(value) || '';
      fieldError(input, problem);
      if (problem) first ||= input;
      values[field.name] = value === '' && field.optional ? null : value;
    }
    first?.focus();
    return first ? null : values;
  }

  const same = (left, right) => JSON.stringify(left ?? null) === JSON.stringify(right ?? null);

  function comparison(caption, headings, rows) {
    return `<div class="table-scroll" tabindex="0" role="region" aria-label="${escapeHtml(caption)}"><table class="comparison"><caption>${escapeHtml(caption)}</caption><thead><tr>${headings.map((heading) => `<th scope="col">${escapeHtml(heading)}</th>`).join('')}</tr></thead><tbody>${rows.map(([name, ...cells]) => `<tr><th scope="row">${escapeHtml(name)}</th>${cells.map((cell) => `<td>${escapeHtml(cell)}</td>`).join('')}</tr>`).join('')}</tbody></table></div>`;
  }

  /**
   * Edits something in a dialog: first the fields, then every old value beside
   * its new one with the reason, then the request. Without `fields` it starts
   * at the second step with `rows` of `[name, old, new]`.
   *
   * - `values`: what the fields start with, and what counts as the old state.
   * - `request(values)`: `{ path, method, body }`, and `on`, the headers of
   *   `shardOf`, if the values say which shard. The reason is added.
   * - `command`: the route wants a `commandId`, the same for every retry.
   * - `seen`: the revision the page was built on.
   * - `shard`: the headers of `shardOf`.
   * - `reasonCodes`: `[code, label]`s, where the route takes no free text.
   * - `reasonLength(values)`: how many characters the route wants at least.
   * - `current()`: reads the values anew, to show them after a conflict.
   * - `wrong(error)`: the name of the field that an error code belongs to.
   * - `preview(values)`: HTML beside the comparison, for what others will see.
   *
   * Resolves to the answer of the API, or `null` if nothing was changed.
   */
  function openEditor({ mount = null, title, text = '', fields = [], values = {}, rows = null, isNew = false, request, command = false, seen = null, current = null, shard = {}, reasonCodes = null, reasonLength = null, wrong = (error) => error.code, confirm = t('configuration.save'), danger = false, wire = null, preview = () => '' }) {
    return new Promise((resolve) => {
      // A dedicated page uses the same revision, review and retry path as a modal.
      const dialog = document.createElement(mount ? 'section' : 'dialog');
      dialog.className = mount ? 'panel editor page-editor' : 'editor';
      const closeEditor = () => mount ? dialog.dispatchEvent(new Event('close')) : dialog.close();
      dialog.setAttribute('aria-labelledby', 'editor-title');
      dialog.innerHTML = `<h2 id="editor-title" tabindex="-1">${escapeHtml(title)}</h2>${text ? `<p class="lead">${escapeHtml(text)}</p>` : ''}
        ${fields.length ? `<form class="stacked-form" method="post" novalidate data-edit>${fields.map((field) => fieldHtml(field, values[field.name], 'edit')).join('')}<p class="form-feedback" role="status"></p><div class="dialog-actions"><button type="button" class="secondary" data-close>${escapeHtml(t('shell.cancel'))}</button><button type="submit">${escapeHtml(t('configuration.review'))}</button></div></form>` : ''}
        <form class="stacked-form" method="post" novalidate data-review hidden><div data-comparison></div>${reasonCodes ? fieldHtml({ name: 'reason', label: t('admin.field.reason'), type: 'choice', options: reasonCodes }, null, 'edit') : reasonField('edit-reason')}<p class="form-feedback" role="status"></p><div class="dialog-actions">${fields.length ? `<button type="button" class="secondary" data-back>${escapeHtml(t('configuration.back'))}</button>` : `<button type="button" class="secondary" data-close>${escapeHtml(t('shell.cancel'))}</button>`}<button type="submit"${danger ? ' class="danger"' : ''}>${escapeHtml(confirm)}</button></div></form>
        <div data-conflict hidden></div>`;
      (mount || document.body).append(dialog);
      const edit = $('[data-edit]', dialog);
      const review = $('[data-review]', dialog);
      const conflict = $('[data-conflict]', dialog);
      const showStep = (step) => {
        [edit, review, conflict].forEach((part) => { if (part) part.hidden = part !== step; });
        dialog.scrollTop = 0;
      };
      let result = null;
      let chosen = values;
      let commandId = null;
      let revision = seen;

      const compare = () => {
        const changes = [...(rows || []), ...fields.filter((field) => isNew ? !field.onlyIf || isAsked(field, chosen) : !same(values[field.name], chosen[field.name]))
          .map((field) => isNew ? [field.label, showValue(field, chosen[field.name])] : [field.label, showValue(field, values[field.name]), showValue(field, chosen[field.name])])];
        if (!changes.length) return false;
        if (reasonLength) {
          const least = reasonLength(chosen);
          $('#edit-reason', review).minLength = least;
          $('#edit-reason-hint', review).textContent = t('configuration.reason_length', { count: least });
        }
        const headings = isNew && !rows
          ? [t('configuration.compare.what'), t('configuration.compare.value')]
          : [t('configuration.compare.what'), t('configuration.compare.old'), t('configuration.compare.new')];
        $('[data-comparison]', review).innerHTML = comparison(t(isNew ? 'configuration.compare.create' : 'configuration.compare.caption'), headings, changes) + preview(chosen);
        return true;
      };

      const showConflict = async () => {
        conflict.innerHTML = `<div class="callout" role="alert"><strong>${escapeHtml(t('configuration.conflict.title'))}</strong><p>${escapeHtml(t('configuration.conflict.text'))}</p></div><div data-now></div><p class="form-feedback" role="status"></p><div class="dialog-actions"><button type="button" class="secondary" data-reload-page>${escapeHtml(t('configuration.conflict.reload'))}</button>${current ? `<button type="button" data-mine>${escapeHtml(t('configuration.conflict.mine'))}</button>` : ''}</div>`;
        showStep(conflict);
        $('[data-reload-page]', conflict).addEventListener('click', () => { closeEditor(); restartView(page.root); });
        $('[data-reload-page]', conflict).focus();
        if (!current) return;
        const mine = $('[data-mine]', conflict);
        mine.hidden = true;
        let now;
        try {
          revision = await readRevision(shard);
          now = await current();
        } catch (error) { return feedback(conflict, error.message, true); }
        const lines = [
          ...(rows || []).map(([name, old, wanted]) => [name, old, now[name] ?? '', wanted]),
          ...fields.filter((field) => !same(values[field.name], now[field.name]) || !same(values[field.name], chosen[field.name]))
            .map((field) => [field.label, showValue(field, values[field.name]), showValue(field, now[field.name]), showValue(field, chosen[field.name])])
        ];
        $('[data-now]', conflict).innerHTML = comparison(t('configuration.conflict.caption'), [t('configuration.compare.what'), t('configuration.conflict.saw'), t('configuration.conflict.now'), t('configuration.conflict.yours')], lines);
        mine.hidden = false;
        mine.addEventListener('click', () => {
          // The person has seen the new state; the request is a new one.
          commandId = null;
          rows?.forEach((row) => { row[1] = now[row[0]] ?? row[1]; });
          // Only what this person changed goes on top of it.
          chosen = Object.fromEntries(fields.map(({ name }) => [name, same(values[name], chosen[name]) ? now[name] : chosen[name]]));
          values = now;
          $('[data-back]', review)?.remove();
          if (compare()) { showStep(review); $('#edit-reason').focus(); }
          else closeEditor();
        }, { once: true });
      };

      edit?.addEventListener('submit', async (event) => {
        event.preventDefault();
        if (edit.inert) return;
        const read = readFields(fields, 'edit');
        if (!read) return;
        // Resolve references once for review. Confirmation and retries use the
        // reviewed identifiers even if a name changes in the meantime.
        for (const field of fields) {
          if (!field.resolve || read[field.name] == null) continue;
          const pending = field.resolve(read[field.name]);
          if (!pending) continue;
          edit.inert = true;
          feedback(edit, t('configuration.loading'));
          try {
            read[field.name] = await pending;
          } catch (error) {
            edit.inert = false;
            if (!dialog.isConnected) return;
            feedback(edit, '');
            const input = $(`#edit-${field.name}`, edit);
            fieldError(input, error.message);
            input.focus();
            return;
          } finally {
            edit.inert = false;
          }
          if (!dialog.isConnected) return;
        }
        chosen = read;
        if (!compare()) return feedback(edit, t('configuration.unchanged'), true);
        feedback(edit, '');
        commandId = null;
        showStep(review);
        $('#edit-reason').focus();
      });
      $('[data-back]', dialog)?.addEventListener('click', () => {
        feedback(review, '');
        showStep(edit);
        $('input, select, textarea', edit)?.focus();
      });
      review.addEventListener('submit', (event) => {
        event.preventDefault();
        if (!validateForm(review)) return;
        submitForm(review, t('admin.saving'), async () => {
          commandId ||= crypto.randomUUID();
          // Something new may go to a shard that was chosen in the form. The page
          // knows no revision of that one, and there is nothing to overwrite.
          const { path, method = 'POST', body = {}, on = null } = request(chosen);
          try {
            result = await staffApi(path, {
              method,
              headers: on || { ...shard, ...(revision ? { 'X-Universus-Seen-Revision': revision } : {}) },
              body: jsonBody({ ...body, [reasonCodes ? 'reasonCode' : 'reason']: review.elements.reason.value.trim(), ...(command ? { commandId } : {}) })
            }) ?? {};
          } catch (error) {
            if (CHANGED_MEANWHILE.has(error.code)) return showConflict();
            // A refused request was not carried out, so the next one is new.
            if (error.status && error.status < 500) commandId = null;
            const input = edit && document.getElementById(`edit-${wrong(error)}`);
            if (!input) throw Object.prototype.hasOwnProperty.call(texts, `shell.error.${error.code}`) || !error.status || error.status >= 500 ? error : new Error(t('configuration.refused', { code: pretty(error.code) }));
            // The reason stands in the second step.
            showStep(edit.contains(input) ? edit : review);
            fieldError(input, Object.prototype.hasOwnProperty.call(texts, `shell.error.${error.code}`) ? error.message : t('configuration.field.refused'));
            input.focus();
            return;
          }
          closeEditor();
        });
      });
      dialog.addEventListener('close', () => { dialog.remove(); resolve(result); }, { once: true });
      if (fields.length) showStep(edit); else { compare(); showStep(review); }
      wireRows(dialog, fields);
      wire?.(dialog);
      if (mount) {
        $('[data-close]', dialog)?.addEventListener('click', closeEditor);
        $('#editor-title', dialog).focus();
        return;
      }
      openDialog(dialog);
      (fields.length ? $('input:not([disabled], [aria-disabled]), select:not([disabled]), textarea', edit) : $('#edit-reason'))?.focus();
    });
  }

  /** Asks for one of `[key, label]`, for a form that depends on it. */
  function choose(title, label, options) {
    return new Promise((resolve) => {
      const dialog = document.createElement('dialog');
      dialog.setAttribute('aria-labelledby', 'choose-title');
      dialog.innerHTML = `<h2 id="choose-title">${escapeHtml(title)}</h2><form class="stacked-form" method="post" novalidate>${fieldHtml({ name: 'key', label, type: 'choice', options }, null, 'choose')}<div class="dialog-actions"><button type="button" class="secondary" data-close>${escapeHtml(t('shell.cancel'))}</button><button type="submit">${escapeHtml(t('configuration.next'))}</button></div></form>`;
      document.body.append(dialog);
      let chosen = null;
      $('form', dialog).addEventListener('submit', (event) => {
        event.preventDefault();
        if (!validateForm(event.target)) return;
        chosen = $('#choose-key', dialog).value;
        dialog.close();
      });
      dialog.addEventListener('close', () => { dialog.remove(); resolve(chosen); }, { once: true });
      openDialog(dialog);
      $('#choose-key', dialog).focus();
    });
  }

  /** Fields that are only kept by the page. Resolves to their values or `null`. */
  function askFields({ title, text = '', fields, values, confirm, wire, check = () => '' }) {
    return new Promise((resolve) => {
      const dialog = document.createElement('dialog');
      dialog.className = 'editor';
      dialog.setAttribute('aria-labelledby', 'ask-title');
      dialog.innerHTML = `<h2 id="ask-title">${escapeHtml(title)}</h2>${text ? `<p class="lead">${escapeHtml(text)}</p>` : ''}<form class="stacked-form" method="post" novalidate>${fields.map((field) => fieldHtml(field, values[field.name], 'ask')).join('')}<p class="form-feedback" role="status"></p><div class="dialog-actions"><button type="button" class="secondary" data-close>${escapeHtml(t('shell.cancel'))}</button><button type="submit">${escapeHtml(confirm)}</button></div></form>`;
      document.body.append(dialog);
      let result = null;
      $('form', dialog).addEventListener('submit', (event) => {
        event.preventDefault();
        const read = readFields(fields, 'ask');
        if (!read) return;
        const problem = check(read);
        if (problem) return feedback($('form', dialog), problem, true);
        result = read;
        dialog.close();
      });
      dialog.addEventListener('close', () => { dialog.remove(); resolve(result); }, { once: true });
      wireRows(dialog, fields);
      wire?.(dialog);
      openDialog(dialog);
      $('input, select, textarea', dialog)?.focus();
    });
  }

  /** `openEditor`, then a message and the page anew. */
  async function changeSomething(options, saved = t('configuration.saved')) {
    if (options.shard && Object.keys(options.shard).length && !options.seenOnShard) {
      // Unless the panel read this shard, it knows the revision of the first shard only.
      try { options.seen = await readRevision(options.shard); }
      catch (error) { return notify({ tone: 'danger', text: error.message }); }
    }
    const answer = await openEditor(options);
    if (!answer) return null;
    notify(answer.waiting === true ? { tone: 'warn', text: t('shell.grant_waiting') } : { tone: 'good', text: saved });
    if (options.reload) {
      // Until the page is read anew it holds the state before this change. A
      // second one from there would look like the change of somebody else.
      const { root } = page;
      root.setAttribute('aria-busy', 'true');
      try { await options.reload(answer); }
      finally { root.setAttribute('aria-busy', 'false'); }
    }
    return answer;
  }

  /** Tabs that load their panel when it is first opened. `?tab=` names one. */
  function tabbedView(root, label, entries, query = {}) {
    const allowed = entries.filter(({ needs = [] }) => !needs.length || needs.some(can));
    const wanted = staffAddress().searchParams.get('tab');
    const first = Math.max(0, allowed.findIndex(({ name }) => name === wanted));
    root.innerHTML = `<div class="tabs" role="tablist" aria-label="${escapeHtml(label)}">${allowed.map(({ name, title }, index) => `<button type="button" class="tab" role="tab" id="tab-${name}" aria-controls="panel-${name}" aria-selected="${index === first}">${escapeHtml(title)}</button>`).join('')}</div>${allowed.map(({ name }, index) => `<div role="tabpanel" id="panel-${name}" aria-labelledby="tab-${name}" tabindex="-1"${index === first ? '' : ' hidden'}></div>`).join('')}`;
    const loaded = new Set();
    const open = (name) => {
      const entry = allowed.find((one) => one.name === name);
      const panel = $(`#panel-${name}`, root);
      if (loaded.has(name)) return;
      loaded.add(name);
      entry.load(panel);
    };
    wireTabs($('[role="tablist"]', root), (tab) => {
      const name = tab.id.slice(4);
      const address = staffAddress();
      address.search = new URLSearchParams(query);
      address.searchParams.set('tab', name);
      replaceStaffAddress(address);
      open(name);
    });
    if (allowed.length) open(allowed[first].name);
    finish(root);
  }

  /**
   * Loads a panel: what it reads, then what it shows. Every load starts with
   * the revision, so changes made from it can be told from later ones.
   */
  async function loadPanel(target, read, show, headers = {}, shared) {
    // Paired panels may share one revision and its subsequent reads. A retry
    // deliberately starts a new revision and never reuses a failed snapshot.
    const again = () => loadPanel(target, read, show, headers);
    // `loading` keeps what forms say as a notice. "Saving" is over by then.
    $$('form:has([data-pending="true"]) .form-feedback', target).forEach((node) => { node.textContent = ''; });
    loading(target, t('configuration.loading'));
    let data;
    let seen;
    try {
      seen = await (shared?.revision ?? readRevision(headers));
      data = shared ? await read(shared) : await read();
    } catch (error) { return failure(target, error, again); }
    target.onclick = null;
    show(data, seen, again);
    finish(target);
  }

  /** Below a page of `shardPages`: back to the first one and on to the next. */
  const pageButtons = (number, more) => number || more ? `<div class="dialog-actions">${number ? `<button type="button" class="secondary" data-act="first">${escapeHtml(t('configuration.first_page'))}</button>` : ''}${more ? `<button type="button" class="secondary" data-act="next">${escapeHtml(t('configuration.next_page'))}</button>` : ''}</div>` : '';

  /** Buttons with `data-act="name"` and `data-id` inside a panel. */
  function wireActions(target, actions) {
    target.onclick = (event) => {
      const button = event.target.closest('[data-act]');
      if (button && actions[button.dataset.act] && page.root.getAttribute('aria-busy') !== 'true') withButtonLock(button, () => actions[button.dataset.act](button.dataset.id, button));
    };
  }

  const actButton = (act, id, label, about = '', tone = 'secondary') => `<button type="button" class="${tone} compact-button" data-act="${act}" data-id="${escapeHtml(id)}">${escapeHtml(label)}${about ? `<span class="sr-only"> ${escapeHtml(about)}</span>` : ''}</button>`;
  const actions = (...buttons) => `<div class="row-actions">${buttons.filter(Boolean).join('')}</div>`;
  const section = (title, body, { text = '', action = '' } = {}) => `<section class="panel"><div class="panel-heading"><h2>${escapeHtml(title)}</h2>${action}</div>${text ? `<p class="lead">${escapeHtml(text)}</p>` : ''}${body}</section>`;
  const facts = (entries) => `<dl class="figures">${entries.map(([label, value]) => `<div><dt>${escapeHtml(label)}</dt><dd>${value}</dd></div>`).join('')}</dl>`;
  /** A name from the API in words, or as it is if nobody has written them yet. */
  const wordFor = (prefix, value) => {
    const key = `${prefix}.${value}`;
    return Object.prototype.hasOwnProperty.call(texts, key) ? t(key) : String(value).replaceAll('_', ' ');
  };

  /** Something to read in a dialog. `html` is escaped by the caller. */
  function showDetails(title, html) {
    const dialog = document.createElement('dialog');
    dialog.className = 'editor';
    dialog.setAttribute('aria-labelledby', 'details-title');
    dialog.innerHTML = `<h2 id="details-title">${escapeHtml(title)}</h2>${html}<div class="dialog-actions"><button type="button" class="secondary" data-close>${escapeHtml(t('configuration.close'))}</button></div>`;
    document.body.append(dialog);
    dialog.addEventListener('close', () => dialog.remove(), { once: true });
    openDialog(dialog);
    return dialog;
  }

