  const canManagePlayerEvents = () => can('game:events') && can('admin:manage');
  const playerEventNow = () => Math.floor(clock.now() / 1000);
  const eventUtc = seconds => new Date(seconds * 1000).toISOString().slice(0, 19).replace('T', ' ') + ' UTC';

  // This editor uses UTC even if the administrator changes time zones.
  FIELD_TYPES.eventUtc = {
    input: (field, value, attributes) => `<input ${attributes} type="date">
      <label class="event-clock">${escapeHtml(t('configuration.timed.time'))}
        <input type="time" step="60" data-event-time${field.optional ? '' : ' required'}></label>`,
    read: (field, input) => {
      const time = input.closest?.('.field')?.querySelector('[data-event-time]');
      if (field.optional && !input.value && !time?.value && !time?.validity.badInput) return null;
      if (time && (!time.value || !input.value || !time.validity.valid)) return NaN;
      return Date.parse(input.value + (time ? 'T' + time.value : '') + 'Z') / 1000;
    },
    show: (field, value) => value == null ? t('configuration.none') : eventUtc(value)
  };

  function playerEventIds(text) {
    const parts = text.trim().split(/[,\s]+/);
    if (!parts.length || parts.length > 100 || parts.some(id => !/^[1-9]\d*$/.test(id) || Number(id) > 2147483647)) return null;
    return new Set(parts).size === parts.length ? parts.map(Number) : null;
  }

  function eventRecipients(text) {
    const parts = text.trim().split(/[,\s]+/).map(part => part.replace(/^#(?=\d+$)/, ''));
    if (parts.length > 100 || parts.some(part => !/^@[a-z0-9_-]{3,32}$/i.test(part) &&
        (!/^[1-9]\d*$/.test(part) || Number(part) > 2147483647))) return null;
    return parts;
  }

  async function eventDirectory(universeId, key, query) {
    const params = new URLSearchParams({ universeId, [key]: query });
    const answer = await staffApi('/api/admin/users?' + params, { headers: universeOf({ universeId }) });
    if (answer.unavailableShards?.length || !Array.isArray(answer.players) ||
        answer.players.some(row => Number(row.universeId) !== universeId ||
          !Number.isInteger(row.id) || row.id <= 0 || !/^[a-z0-9_-]{3,32}$/i.test(row.username))) {
      throw new Error(t('configuration.settings.unavailable'));
    }
    return answer.players;
  }

  async function resolveEventMentions(universeId, parts) {
    const names = parts.filter(part => part.startsWith('@')).map(part => part.slice(1));
    const players = await eventDirectory(universeId, 'eventMentions', names.join(','));
    const ids = [], labels = [], missing = [];
    for (const part of parts) {
      if (!part.startsWith('@')) {
        ids.push(Number(part));
        labels.push('#' + part);
        continue;
      }
      const matches = players.filter(row => row.username.toLowerCase() === part.slice(1).toLowerCase());
      if (matches.length !== 1) { missing.push(part); continue; }
      const { username, id } = matches[0];
      ids.push(id);
      labels.push('@' + username + ' (#' + id + ')');
    }
    if (missing.length) throw new Error(t('configuration.timed.unresolved') + ' ' + missing.join(', '));
    if (new Set(ids).size !== ids.length) throw new Error(t('configuration.timed.duplicate'));
    return { csv: ids.join(','), summary: labels.join(', ') };
  }

  FIELD_TYPES.eventRecipients = {
    ...FIELD_TYPES.area,
    show: (_, value) => value.summary || value
  };

  function wireEventMentions(dialog, universeId) {
    const input = $('#edit-playerIds', dialog);
    const audience = $('#edit-audience', dialog);
    const list = document.createElement('div');
    list.className = 'event-mentions';
    list.id = 'event-mentions';
    list.setAttribute('role', 'listbox');
    list.setAttribute('aria-label', t('configuration.timed.recipients'));
    input.after(list);
    input.setAttribute('aria-controls', list.id);
    input.setAttribute('aria-autocomplete', 'list');
    input.spellcheck = false;
    let timer, turn = 0, selected = -1;
    function close() {
      clearTimeout(timer);
      turn++;
      selected = -1;
      input.removeAttribute('aria-activedescendant');
      list.hidden = true;
      list.replaceChildren();
    }
    function token() {
      const cursor = input.selectionStart;
      if (cursor !== input.selectionEnd || audience.value !== 'ids') return null;
      const match = input.value.slice(0, cursor).match(/(?:^|[\s,])@([a-z0-9_-]{2,32})$/i);
      if (!match) return null;
      const end = cursor + input.value.slice(cursor).match(/^[a-z0-9_-]*/i)[0].length;
      return { prefix: match[1], start: cursor - match[1].length - 1, end };
    }
    function search() {
      close();
      const item = token();
      if (!item) return;
      const current = turn;
      timer = setTimeout(async () => {
        if (!input.isConnected || current !== turn) return;
        let players;
        try { players = await eventDirectory(universeId, 'eventPrefix', item.prefix); }
        catch { return; } // Review retries the exact lookup and reports any error.
        if (!input.isConnected || current !== turn || !players.length || token()?.start !== item.start) return;
        for (const { username, id } of players) {
          const option = document.createElement('button');
          option.type = 'button';
          option.className = 'secondary compact-button';
          option.tabIndex = -1;
          option.id = list.id + '-' + id;
          option.setAttribute('role', 'option');
          option.setAttribute('aria-selected', 'false');
          option.textContent = '@' + username + '  #' + id;
          option.addEventListener('mousedown', event => event.preventDefault());
          option.addEventListener('click', () => {
            const suffix = item.end === input.value.length ? ' ' : '';
            input.setRangeText('@' + username + suffix, item.start, item.end, 'end');
            input.focus();
            close();
            fieldError(input, '');
          });
          list.append(option);
        }
        list.hidden = false;
      }, 220);
    }
    input.addEventListener('input', event => {
      fieldError(input, '');
      if (event.isComposing) close(); else search();
    });
    input.addEventListener('click', search);
    audience.addEventListener('change', close);
    input.addEventListener('blur', event => { if (!list.contains(event.relatedTarget)) close(); });
    input.addEventListener('keydown', event => {
      if (event.isComposing || list.hidden) return;
      if (event.key === 'Escape') { event.preventDefault(); close(); return; }
      if (event.key === 'Enter' && selected >= 0) {
        event.preventDefault();
        list.children[selected].click();
        return;
      }
      if (event.key !== 'ArrowDown' && event.key !== 'ArrowUp') return;
      event.preventDefault();
      const count = list.children.length;
      selected = event.key === 'ArrowDown' ? (selected + 1) % count : (selected <= 0 ? count : selected) - 1;
      Array.from(list.children).forEach((option, i) => option.setAttribute('aria-selected', String(i === selected)));
      input.setAttribute('aria-activedescendant', list.children[selected].id);
      list.children[selected].scrollIntoView({ block: 'nearest' });
    });
    close();
  }

  function playerEventState(event, now = playerEventNow()) {
    if (event.cancelled) return 'cancelled';
    if (event.endsAt != null && now >= event.endsAt) return 'closed';
    if (event.enabled === false) return 'disabled';
    if (now < event.startsAt) return 'scheduled';
    return event.condition && !event.conditionMet ? 'waiting' : 'running';
  }

  const conditionMetrics = {
    population: 'configuration.timed.population', total: 'configuration.timed.total',
    economy: 'configuration.timed.economy', research: 'configuration.timed.research',
    military: 'configuration.timed.military', utcHour: 'configuration.timed.hour'
  };

  const scoreMetric = metric => ['total', 'economy', 'research', 'military'].includes(metric);

  function eventConditionText(condition) {
    if (!condition) return t('configuration.none');
    if (Array.isArray(condition.conditions)) {
      const mode = t(condition.mode === 'any' ? 'configuration.timed.any_of' : 'configuration.timed.all_of');
      return [mode, ...condition.conditions.map((leaf, index) => (index + 1) + '. ' + eventConditionText(leaf)),
        condition.latch && t('configuration.timed.latch')].filter(Boolean).join('\n');
    }
    const { metric, min, max } = condition;
    const value = n => metric === 'utcHour' ? String(n).padStart(2, '0') : formatNumber(n);
    const range = min == null ? '≤ ' + value(max) : max == null ? '≥ ' + value(min) : value(min) + ' – ' + value(max);
    return [
      t(conditionMetrics[metric]) + ' ' + range,
      scoreMetric(metric) && t('configuration.timed.players') + ' ≥ ' + formatNumber(condition.players ?? 1),
      condition.latch && t('configuration.timed.latch')
    ].filter(Boolean).join(' · ');
  }

  function conditionProblem(condition) {
    if (condition == null) return '';
    if (condition.conditions != null || condition.mode != null) {
      const leaves = condition.conditions;
      if (!['all','any'].includes(condition.mode) || !Array.isArray(leaves) || leaves.length < 2 || leaves.length > 8 ||
          (condition.latch != null && typeof condition.latch !== 'boolean') ||
          leaves.some(leaf => !leaf || (Object.hasOwn(leaf, 'latch') && leaf.latch !== false) || leaf.mode != null || leaf.conditions != null || conditionProblem(leaf))) {
        return t('configuration.timed.invalid_condition');
      }
      return '';
    }
    const { metric, min, max } = condition;
    if (condition.players != null && (!scoreMetric(metric) || !Number.isInteger(condition.players) ||
        condition.players < 1 || condition.players > 1000000000)) return t('configuration.timed.invalid_players');
    if (condition.latch != null && typeof condition.latch !== 'boolean') return t('configuration.timed.invalid_condition');
    const limit = metric === 'utcHour' ? 23 : 1000000000000;
    const valid = n => n == null || (Number.isInteger(n) && n >= 0 && n <= limit);
    if (!Object.hasOwn(conditionMetrics, metric) || (min == null && max == null) || !valid(min) || !valid(max) ||
        (min != null && max != null && min > max)) return t('configuration.timed.invalid_condition');
    return '';
  }

  function eventConditionRow() {
    return `<fieldset class="event-clause"><legend></legend>
      <label>${escapeHtml(t('configuration.timed.metric'))}
      <select data-event-metric><option value="">${escapeHtml(t('configuration.none'))}</option>
        ${Object.entries(conditionMetrics).map(([metric, key]) => `<option value="${metric}">${escapeHtml(t(key))}</option>`).join('')}
      </select></label>
      <div class="field-grid" data-event-bounds hidden>
        <label>${escapeHtml(t('configuration.timed.minimum'))}<input data-event-min type="number" step="1" min="0"></label>
        <label>${escapeHtml(t('configuration.timed.maximum'))}<input data-event-max type="number" step="1" min="0"></label>
        <label data-event-players hidden>${escapeHtml(t('configuration.timed.players'))}<input type="number" step="1" value="1" min="1" max="1000000000"></label>
      </div>
      <button type="button" class="secondary compact-button" data-drop-condition hidden>${escapeHtml(t('configuration.timed.drop'))}</button>
    </fieldset>`;
  }

  function wireEventConditions(node) {
    const list = $('[data-clauses]', node);
    const add = $('[data-add-condition]', node);
    const refresh = () => {
      const count = list.children.length;
      const active = count > 1 || !!$('[data-event-metric]', list).value;
      $('[data-event-mode]', node).closest('label').hidden = count < 2;
      $('[data-event-latch]', node).closest('label').hidden = !active;
      $('#event-latch-help', node).hidden = !active;
      $('#event-hour-help', node).hidden = !$$('[data-event-metric]', list).some(input => input.value === 'utcHour');
      add.hidden = !active || count >= 8;
      Array.from(list.children).forEach((row, index) => {
        $('legend', row).textContent = t('configuration.timed.condition') + ' ' + (index + 1);
        $('[data-drop-condition]', row).hidden = count < 2;
        $('[data-event-metric] option', row).disabled = count > 1;
      });
    };
    node.addEventListener('change', event => {
      const metric = event.target;
      if (!metric.matches('[data-event-metric]')) return;
      const bounds = $('[data-event-bounds]', metric.closest('.event-clause'));
      bounds.hidden = !metric.value;
      $('[data-event-players]', bounds).hidden = !scoreMetric(metric.value);
      $('[data-event-players] input', bounds).value = '1';
      if (!metric.value) $('[data-event-latch]', node).checked = false;
      for (const input of $$('[data-event-min],[data-event-max]', bounds)) {
        input.value = '';
        input.max = metric.value === 'utcHour' ? '23' : '1000000000000';
        if (metric.value === 'utcHour') input.setAttribute('aria-describedby', 'event-hour-help');
        else input.removeAttribute('aria-describedby');
      }
      refresh();
    });
    add.addEventListener('click', () => {
      if (list.children.length >= 8) return;
      list.insertAdjacentHTML('beforeend', eventConditionRow());
      refresh();
      $('[data-event-metric]', list.lastElementChild).focus();
    });
    list.addEventListener('click', event => {
      const remove = event.target.closest('[data-drop-condition]');
      if (!remove || list.children.length < 2) return;
      remove.closest('.event-clause').remove();
      refresh();
      $('[data-event-metric]', list.lastElementChild).focus();
    });
    refresh();
  }

  function eventConditionLeaf(node) {
    const metric = $('[data-event-metric]', node).value;
    const condition = { metric };
    for (const bound of ['min','max']) {
      const input = $(`[data-event-${bound}]`, node);
      if (input.value || input.validity.badInput) condition[bound] = input.valueAsNumber;
    }
    if (scoreMetric(metric)) {
      const players = $('[data-event-players] input', node);
      if (players.value || players.validity.badInput) condition.players = players.valueAsNumber;
    }
    return condition;
  }

  FIELD_TYPES.eventCondition = {
    group: true,
    input: () => `<label hidden>${escapeHtml(t('configuration.timed.combine'))}
        <select data-event-mode><option value="all">${escapeHtml(t('configuration.timed.all_of'))}</option>
          <option value="any">${escapeHtml(t('configuration.timed.any_of'))}</option></select></label>
      <div data-clauses>${eventConditionRow()}</div>
      <button type="button" class="secondary" data-add-condition hidden>${escapeHtml(t('configuration.timed.add'))}</button>
      <p class="field-hint" id="event-hour-help" hidden>${escapeHtml(t('configuration.timed.hour_example'))}</p>
      <label class="field-check" hidden><input type="checkbox" data-event-latch aria-describedby="event-latch-help">${escapeHtml(t('configuration.timed.latch'))}</label>
      <p class="field-hint" id="event-latch-help" hidden>${escapeHtml(t('configuration.timed.latch_help'))}</p>`,
    read: (_, node) => {
      const conditions = $$('.event-clause', node).map(eventConditionLeaf);
      if (conditions.length === 1 && !conditions[0].metric) return null;
      const condition = conditions.length === 1 ? conditions[0] : { mode: $('[data-event-mode]', node).value, conditions };
      if ($('[data-event-latch]', node).checked) condition.latch = true;
      return condition;
    },
    problem: (_, node, condition) => conditionProblem(condition),
    show: (_, condition) => eventConditionText(condition)
  };

  function eligibleEventRules(universeId, { settings = [], categories = [] }) {
    return settings.filter(item => item.eventEligible === true && !item.secret && Number(item.universeId) === universeId && mayChangeSetting(item))
      .map(item => ({ ...item, group: categories.find(c => c.category === item.category)?.displayName || item.category }));
  }

  function eventRuleSummary(overrides, rules = []) {
    return Object.entries(overrides || {}).map(([key, value]) => {
      const rule = rules.find(item => item.key === key);
      return rule ? `${rule.name} · ${settingValue(rule, rule.value)} → ${settingValue(rule, value)}` : `${key} → ${value}`;
    }).join('\n');
  }

  function eventEnd(start, duration, minutes, endsAt) {
    if (duration === 'until') return endsAt;
    return duration === 'open' ? null : start + Number(duration === 'custom' ? minutes : duration) * 60;
  }

  const eventDeadline = end => end == null ? t('configuration.timed.no_end') : eventUtc(end);

  function eventRuleConflict(events, overrides, start, end) {
    return events.find(event => event.enabled !== false && !event.cancelled && event.startsAt < (end ?? Infinity) && (event.endsAt ?? Infinity) > Math.max(start, playerEventNow()) &&
      Object.keys(overrides).some(key => Object.hasOwn(event.ruleOverrides || {}, key)));
  }

  function checkEventRules(rules, overrides) {
    if (Object.keys(overrides).length > 32) return t('configuration.timed.rules_hint');
    for (const [key, value] of Object.entries(overrides)) {
      const rule = rules.find(item => item.key === key);
      if (!rule || typeof value !== 'string') return t('configuration.field.refused');
      const field = settingField(rule);
      if (rule.key === 'gameplay.overall_multiplier' && !/^\d+(?:\.\d{1,3})?$/.test(value)) return rule.name + ' · ' + t('configuration.field.refused');
      if (field.options && !field.options.some(([option]) => value === option)) return rule.name + ' · ' + t('configuration.field.refused');
      const error = field.check?.(value);
      if (error) return rule.name + ' · ' + error;
    }
    return '';
  }

  FIELD_TYPES.eventRules = {
    group: true,
    input: () => `<div class="event-rules">
      <label>${escapeHtml(t('configuration.settings.find'))}<input type="search" data-rule-search autocomplete="off"></label>
      <div data-rule-picker></div><div data-rule-list></div></div>`,
    read: (field, node) => node.hidden ? {} : Object.fromEntries($$('[data-rule]', node).map(row => {
      const rule = field.rules[Number(row.dataset.rule)];
      const input = $('input,select,textarea', row);
      return [rule.key, input.value.trim()];
    })),
    problem: ({ rules, events }, node, overrides) => {
      const problem = checkEventRules(rules, overrides);
      if (problem || !Object.keys(overrides).length || !$('#edit-enabled').checked) return problem;
      const start = $('#edit-when').value === 'later' ? FIELD_TYPES.eventUtc.read({}, $('#edit-startsAt')) : playerEventNow();
      const duration = $('#edit-duration').value;
      const end = eventEnd(start, duration, $('#edit-minutes').value, FIELD_TYPES.eventUtc.read({}, $('#edit-endsAt')));
      const conflict = eventRuleConflict(events, overrides, start, end);
      return conflict ? t('shell.error.event_rule_overlap') + ' · ' + conflict.title : '';
    },
    show: ({ rules }, value) => eventRuleSummary(value, rules) || t('configuration.none')
  };

  function wireEventRules(dialog, rules) {
    const node = $('#edit-ruleOverrides', dialog);
    const audience = $('#edit-audience', dialog);
    const scope = () => { node.hidden = audience.value !== 'all'; };
    audience.addEventListener('change', scope);
    scope();
    const search = $('[data-rule-search]', node);
    const picker = $('[data-rule-picker]', node);
    const list = $('[data-rule-list]', node);
    // Keep this index local to the authorized settings snapshot. The enabled
    // audience and chosen rules can change without reformatting every result.
    const choices = rules.map((rule, index) => ({
      group: rule.group,
      terms: [rule.name, rule.key, rule.group, rule.description].join(' ').toLowerCase(),
      button: `<button type="button" class="secondary compact-button" data-pick-rule="${index}">+ ${escapeHtml(rule.name)} · ${escapeHtml(settingValue(rule, rule.value))}<code>${escapeHtml(rule.key)}</code></button>`
    }));
    let lastResults;
    const refresh = () => {
      const selected = new Set($$('[data-rule]', list).map(row => Number(row.dataset.rule)));
      const query = search.value.toLowerCase().trim();
      const groups = new Map();
      choices.forEach(({ group, terms, button }, index) => {
        if (selected.has(index) || !terms.includes(query)) return;
        if (!groups.has(group)) groups.set(group, []);
        groups.get(group).push(button);
      });
      const results = selected.size >= 32 ? escapeHtml(t('configuration.timed.rules_hint')) :
        [...groups].map(([group, buttons]) => `<details${query ? ' open' : ''}><summary>${escapeHtml(group)} (${buttons.length})</summary>${buttons.join('')}</details>`).join('') || escapeHtml(t('configuration.settings.no_matches'));
      if (results !== lastResults) {
        picker.innerHTML = results;
        lastResults = results;
      }
    };
    search.addEventListener('input', refresh);
    search.addEventListener('keydown', event => {
      if (event.key === 'Enter' && !event.isComposing) { event.preventDefault(); $('[data-pick-rule]', picker)?.click(); }
    });
    node.addEventListener('click', event => {
      const button = event.target.closest('button');
      if (!button) return;
      if (button.hasAttribute('data-pick-rule')) {
        const index = Number(button.dataset.pickRule);
        const rule = rules[index];
        const field = settingField(rule);
        const presets = rule.dataType === 'number' && rule.key.includes('multiplier') ? [1.5, 2, 3, 5]
          .filter(value => !field.check(String(value)))
          .map(value => `<button type="button" class="secondary compact-button" data-set-rule="${value}">${escapeHtml(settingValue(rule, value))}×</button>`).join('') : '';
        const label = `${rule.name} · ${t('configuration.timed.current')} ${settingValue(rule, rule.value)} → ${t('configuration.timed.temporary')}`;
        list.insertAdjacentHTML('beforeend', `<div data-rule="${index}"><code>${escapeHtml(rule.key)}</code>
          ${fieldHtml({ ...field, label, hint: [rule.description, field.hint].filter(Boolean).join(' ') }, rule.value, 'event-' + index)}
          <div class="button-row">${presets}<button type="button" class="secondary compact-button" data-drop-rule>${escapeHtml(t('configuration.field.remove_row'))}</button></div></div>`);
        refresh();
        $('input,select,textarea', list.lastElementChild).focus();
      } else if (button.hasAttribute('data-drop-rule')) {
        button.closest('[data-rule]').remove();
        refresh();
        search.focus();
      } else if (button.hasAttribute('data-set-rule')) {
        const input = $('input', button.closest('[data-rule]'));
        input.value = button.dataset.setRule;
        input.focus();
      }
    });
    refresh();
  }

  const validEventEnd = (end, start) => Number.isInteger(end) && end > start && end <= start + 30 * 86400;
  const validAnnouncement = (at, start) => Number.isInteger(at) && at >= playerEventNow() && at < start;

  function playerEventEditor(universe, rules = [], events = []) {
    const universeId = Number(universe.id);
    const mentions = can('user:read');
    const recipientLabel = t(mentions ? 'configuration.timed.recipients' : 'configuration.timed.ids');
    const recipientHint = t(mentions ? 'configuration.timed.mention_hint' : 'configuration.timed.id_hint');
    // A retry after a network error must keep the original start and command.
    let submitted;
    const required = value => value ? '' : t('shell.field.required');
    return {
      title: `${t('configuration.timed.create')} · ${universe.name} #${universeId}`,
      text: t('configuration.timed.help'), confirm: t('configuration.timed.create'), isNew: true,
      fields: [
        { name: 'enabled', label: t('configuration.timed.enabled'), type: 'check', hint: t('configuration.timed.toggle_hint') },
        { name: 'title', label: t('configuration.name'), max: 100, check: required },
        { name: 'message', label: t('configuration.universes.notice'), type: 'area', max: 2000, rows: 4, check: required },
        { name: 'when', label: t('configuration.starts'), type: 'choice', options: [['now', t('configuration.conflict.now')], ['later', t('configuration.timed.later')]] },
        { name: 'startsAt', label: t('configuration.starts') + ' (UTC)', type: 'eventUtc', onlyIf: ['when', 'later'],
          check: value => Number.isInteger(value) && value > playerEventNow() && value <= playerEventNow() + 365 * 86400 ? '' : t('configuration.timed.date') },
        { name: 'announceAt', label: t('configuration.timed.announce') + ' (UTC)', type: 'eventUtc', optional: true, onlyIf: ['when', 'later'],
          hint: t('configuration.timed.announce_hint'),
          check: value => value == null || validAnnouncement(value, FIELD_TYPES.eventUtc.read({}, $('#edit-startsAt'))) ? '' : t('configuration.timed.announce_invalid') },
        { name: 'duration', label: t('configuration.timed.duration'), type: 'choice',
          options: [...[15, 60, 360, 1440, 4320, 10080, 43200].map(minutes => [minutes, formatDuration(minutes * 60)]), ['custom', t('configuration.timed.custom')], ['until', t('configuration.timed.until')], ['open', t('configuration.timed.no_end')]] },
        { name: 'minutes', label: t('configuration.timed.minutes'), type: 'whole', min: 1, max: 43200, onlyIf: ['duration', 'custom'] },
        { name: 'endsAt', label: t('configuration.ends') + ' (UTC)', type: 'eventUtc', onlyIf: ['duration', 'until'],
          check: value => {
            const start = $('#edit-when').value === 'later' ? FIELD_TYPES.eventUtc.read({}, $('#edit-startsAt')) : playerEventNow();
            return validEventEnd(value, start) ? '' : t('configuration.timed.end_invalid');
          } },
        { name: 'condition', label: t('configuration.timed.condition'), type: 'eventCondition', hint: t('configuration.timed.condition_hint') },
        { name: 'audience', label: t('configuration.timed.audience'), type: 'choice', options: [['all', t('configuration.timed.all')], ['ids', recipientLabel]] },
        { name: 'playerIds', label: recipientLabel, type: 'eventRecipients', max: 3600, onlyIf: ['audience', 'ids'],
          hint: recipientHint,
          check: text => {
            const parts = eventRecipients(text);
            if (!parts || (!mentions && text.includes('@'))) return recipientHint;
            return new Set(parts.map(part => part.toLowerCase())).size === parts.length ? '' : t('configuration.timed.duplicate');
          },
          resolve: text => mentions && text.includes('@') ? resolveEventMentions(universeId, eventRecipients(text)) : null },
        ...(rules.length ? [{ name: 'ruleOverrides', label: t('configuration.timed.rules'), type: 'eventRules',
          hint: t('configuration.timed.rules_hint'), rules, events }] : []),
        { name: 'rewardDm', label: t('people.dark_matter'), type: 'whole', min: 0, max: 1000, hint: t('configuration.timed.reward') }
      ],
      values: { enabled: true, when: 'now', duration: 1440, rewardDm: 0 },
      wire: dialog => {
        if (mentions) wireEventMentions(dialog, universeId);
        if (rules.length) wireEventRules(dialog, rules);
        wireEventConditions($('#edit-condition', dialog));
      },
      preview: values => {
        submitted = null;
        const end = eventDeadline(eventEnd(values.startsAt || playerEventNow(), values.duration, values.minutes, values.endsAt));
        return `<p>${escapeHtml(values.duration === 'open' ? end : t('configuration.ends') + ' ' + end)}</p>`;
      },
      request: values => {
        const { title, message, rewardDm, duration, minutes, audience, playerIds } = values;
        const startsAt = values.when === 'later' ? values.startsAt : playerEventNow();
        const announceAt = values.when === 'later' ? values.announceAt : null;
        if (!submitted && announceAt != null && !validAnnouncement(announceAt, startsAt)) throw new Error(t('configuration.timed.announce_invalid'));
        const endsAt = eventEnd(startsAt, duration, minutes, values.endsAt);
        if (!submitted && duration === 'until' && !validEventEnd(endsAt, startsAt)) throw new Error(t('configuration.timed.end_invalid'));
        const rawIds = typeof playerIds === 'string' ? playerIds : playerIds?.csv;
        const ids = audience === 'ids' ? playerEventIds((rawIds || '').replace(/(^|[\s,])#(?=\d)/g, '$1')) : audience === 'all' ? [] : null;
        if (!ids) throw new Error(t('configuration.timed.id_hint'));
        const issue = conditionProblem(values.condition);
        if (issue) throw new Error(issue);
        const overrides = values.ruleOverrides || {};
        const hasRules = Object.keys(overrides).length > 0;
        if (hasRules && ids.length) throw new Error(t('configuration.timed.rules_hint'));
        const problem = checkEventRules(rules, overrides);
        if (problem) throw new Error(problem);
        if (hasRules && !submitted && values.enabled !== false && eventRuleConflict(events, overrides, startsAt, endsAt)) throw new Error(t('shell.error.event_rule_overlap'));
        submitted ||= { universeId, title, message, startsAt, endsAt, rewardDm, playerIds: ids, enabled: values.enabled !== false,
          ...(values.condition ? { condition: values.condition } : {}),
          ...(announceAt != null ? { announceAt } : {}), ...(hasRules ? { ruleOverrides: overrides } : {}) };
        return { path: '/api/admin/events', body: submitted };
      }
    };
  }

  function showNewPlayerEvent(root, wanted) {
    const heading = root.closest?.('#main')?.querySelector(':scope > h1');
    if (heading) {
      const title = t('configuration.timed.create');
      document.title = document.title.includes(heading.textContent.trim())
        ? document.title.replace(heading.textContent.trim(), title) : title;
      heading.textContent = title;
    }
    const unavailable = () => {
      root.innerHTML = section(t('configuration.timed.create'), `<p role="alert">${escapeHtml(t('configuration.settings.unavailable'))}</p>`);
      finish(root);
    };
    if (!canManagePlayerEvents() || !/^[1-9][0-9]*$/.test(wanted)) return unavailable();
    const universeId = Number(wanted);
    const shard = universeOf({ universeId });
    return loadPanel(root, async () => {
      const { universes } = await staffApi('/api/admin/places');
      const universe = universes.find(item => !item.mergedInto && String(item.id) === wanted);
      if (!universe) throw new Error(t('configuration.settings.unavailable'));
      const { events } = await staffApi(`/api/admin/events?universeId=${universeId}`, { headers: shard });
      if (events.some(event => Number(event.universeId) !== universeId)) throw new Error(t('configuration.settings.unavailable'));
      let rules = [];
      if (can('game:config')) {
        try { rules = eligibleEventRules(universeId, await readSettings({ universeId })); }
        catch (error) { notify({ tone: 'warn', text: error.message }); }
      }
      return { universe, events, rules };
    }, ({ universe, events, rules }, seen) => {
      const back = new URL(apiPrefix + '/seasons?universe=' + wanted + '&tab=events', location.href);
      root.innerHTML = `<a class="event-return" href="${escapeHtml(back.pathname + back.search)}">← ${escapeHtml(t('configuration.timed.title'))}</a>`;
      const mount = document.createElement('div');
      mount.className = 'event-draft';
      root.append(mount);
      changeSomething({ mount, seen, seenOnShard: true, shard, command: true, ...playerEventEditor(universe, rules, events) })
        .then(() => { if (mount.isConnected) visitStaffPage(back, 'replace'); });
    }, shard);
  }

  function showPlayerEvents(target, universe) {
    if (!canManagePlayerEvents()) return;
    const universeId = Number(universe.id);
    const shard = universeOf({ universeId });
    const read = async () => {
      const { events } = await staffApi(`/api/admin/events?universeId=${universeId}`, { headers: shard });
      if (events.some(event => Number(event.universeId) !== universeId)) throw new Error(t('configuration.settings.unavailable'));
      return events;
    };
    return loadPanel(target, read, (events, seen, reload) => {
      const options = { seen, seenOnShard: true, shard, command: true, reload };
      const state = event => playerEventState(event) === 'waiting' ? t('configuration.timed.waiting') : t(`configuration.seasons.state.${playerEventState(event)}`);
      const toggleLabel = event => t(event.enabled === false ? 'configuration.timed.enable' : 'configuration.timed.disable');
      const cancellable = event => !event.cancelled && (event.endsAt == null || event.endsAt > playerEventNow());
      const heading = `${t('configuration.timed.title')} · ${universe.name} #${universeId}`;
      const ruleRows = event => [
        ...(event.condition ? [[t('configuration.timed.condition'), '', eventConditionText(event.condition)]] : []),
        ...(eventRuleSummary(event.ruleOverrides) ? [[t('configuration.timed.rules'), '', eventRuleSummary(event.ruleOverrides)]] : [])
      ];
      const audience = event => event.playerIds.length ? event.playerIds.join(', ') : t('configuration.timed.all');
      target.innerHTML = section(heading, dataTable({
        caption: heading, rows: events, empty: t('configuration.timed.empty'), columns: [
          { label: t('configuration.name'), html: event => `<details class="long-text"><summary><bdi>${escapeHtml(event.title)}</bdi></summary><p dir="auto">${escapeHtml(event.message)}</p></details>` },
          { label: t('configuration.payments.state'), html: event => statusChip(state(event), SEASON_TONES[playerEventState(event)] || '') +
            (event.condition ? `<span class="row-note">${escapeHtml(eventConditionText(event.condition))}</span>` : '') },
          { label: t('configuration.shop.period') + ' (UTC)', html: event => `${eventUtc(event.startsAt)}<span class="row-note">${escapeHtml(eventDeadline(event.endsAt))}</span>${event.announceAt != null ? `<span class="row-note">${escapeHtml(t('configuration.timed.announce'))} · ${eventUtc(event.announceAt)}</span>` : ''}` },
          { label: t('configuration.timed.audience'), html: event => event.playerIds.length ? `<details><summary>${escapeHtml(t('configuration.timed.ids'))} (${event.playerIds.length})</summary><span class="long-text">${escapeHtml(audience(event))}</span></details>` : escapeHtml(audience(event)) },
          { label: t('configuration.timed.rules'), html: event => {
            const summary = eventRuleSummary(event.ruleOverrides);
            return summary ? `<details class="long-text"><summary>${escapeHtml(t('configuration.timed.rules'))} (${Object.keys(event.ruleOverrides).length})</summary><p>${escapeHtml(summary)}</p></details>` : '–';
          } },
          { label: t('people.dark_matter'), value: event => formatNumber(event.rewardDm), number: true },
          { label: t('configuration.timed.claims'), value: event => formatNumber(event.claims), number: true },
          { label: t('configuration.actions'), html: event => cancellable(event) ? actions(actButton('toggle-event', event.id, toggleLabel(event), event.title), actButton('cancel-event', event.id, t('configuration.timed.cancel'), event.title, 'danger')) : '-' }
        ]
      }), {
        text: t('configuration.timed.help'),
        action: actions(actButton('refresh-events', universeId, t('configuration.refresh')), `<a class="button compact-button" href="${escapeHtml(apiPrefix)}/seasons?universe=${universeId}&amp;tab=new-event">${escapeHtml(t('configuration.timed.create'))}</a>`)
      });
      wireActions(target, {
        'refresh-events': reload,
        'toggle-event': id => {
          const event = events.find(item => String(item.id) === id);
          if (!event || !cancellable(event)) return reload();
          const enabled = event.enabled === false;
          if (enabled && eventRuleConflict(events, event.ruleOverrides || {}, event.startsAt, event.endsAt)) {
            return notify({ tone: 'warn', text: t('shell.error.event_rule_overlap') });
          }
          return changeSomething({
            ...options, title: `${toggleLabel(event)} · ${universe.name} #${universeId} · ${event.title} #${event.id}`,
            text: t('configuration.timed.toggle_hint'), confirm: toggleLabel(event),
            rows: [[t('configuration.payments.state'), state(event), state({ ...event, enabled })],
              [t('configuration.timed.audience'), '', audience(event)],
              [t('people.dark_matter'), '', formatNumber(event.rewardDm)],
              [t('configuration.ends'), '', eventDeadline(event.endsAt)], ...ruleRows(event)],
            request: () => ({ path: `/api/admin/events/${event.id}/enabled`, body: { universeId, enabled } })
          });
        },
        'cancel-event': id => {
          const event = events.find(item => String(item.id) === id);
          if (!event || !cancellable(event)) return reload();
          return changeSomething({
            ...options, title: `${t('configuration.timed.cancel')} · ${universe.name} #${universeId} · ${event.title} #${event.id}`,
            text: t('configuration.timed.stop'), danger: true, confirm: t('configuration.timed.cancel'),
            rows: [[t('configuration.payments.state'), state(event), t('configuration.seasons.state.cancelled')], ...ruleRows(event)],
            request: () => ({ path: `/api/admin/events/${event.id}/cancel`, body: { universeId } })
          });
        }
      });
    }, shard);
  }
