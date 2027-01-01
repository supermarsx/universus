  // --- Settings of the game ---------------------------------------------------

  // The server decides again. This only leaves out what it would refuse.
  const SETTING_RIGHTS = {
    economy: 'game:config:economy', resources: 'game:config:economy', buildings: 'game:config:economy', research: 'game:config:economy',
    combat: 'game:config:combat', defense: 'game:config:combat', ships: 'game:config:combat', acs: 'game:config:combat',
    universe: 'game:config:universe', planets: 'game:config:universe', fair_play: 'game:config:universe',
    alliances: 'game:config:features', events: 'game:config:features', gameplay: 'game:config:features', leaderboards: 'game:config:features', moderation: 'game:config:features',
    notifications: 'config:write', legal: 'config:write', funding: 'admin:manage', flex_shop: 'shop:config', branding: '*', content: '*', ai: 'security:manage', inactivity: 'security:manage', scanner_guard: 'security:manage'
  };
  const PROTECTIVE_SETTING = /^(gameplay[.])?(auth|security|login|captcha|bot_protection|anticheat)[._]/;
  const mayChangeCategory = (category) => can('game:config') && can(SETTING_RIGHTS[category] || 'game:config:write');
  const mayChangeSetting = (setting) => setting.editable && mayChangeCategory(setting.category)
    && (!(setting.secret || PROTECTIVE_SETTING.test(setting.key)) || can('security:manage'));

  const browserSettings = ['notifications.browser_enabled', 'notifications.browser_prompt_enabled',
    'notifications.browser_preview_allowed', 'notifications.browser_min_priority', 'notifications.browser_min_cooldown_seconds'];
  const browserPriorities = ['1', '2', '3', '4', '5'];
  const boostPolicies = ['none', 'officers', 'boosters', 'no_packs', 'all'];
  const boostPolicyLabel = (value) => boostPolicies.includes(value) ? t(`configuration.boosts.${value}`) : '–';

  const galaxyChoices = ['flocculent','spiral','barred','elliptical','irregular','lenticular','ring','interacting','polar','observed'];
  const fundingChoices = {
    'funding.profile': ['standard', 'personal', 'nonprofit'],
    'funding.membership_mode': ['off', 'optional', 'required']
  };
  const fundingDate = key => ['funding.starts_at', 'funding.ends_at'].includes(key);
  // The admin language is fixed for this document. Share the formatter across
  // current/default cells and temporary rule previews, never the values.
  let settingNumberFormat;
  const settingValue = (setting, value) => {
    if (['chat.filter_action', 'chat.floating_position'].includes(setting?.key) && ['hide','refuse','report','left','right'].includes(value)) return t('configuration.settings.chat_' + value);
    if (setting?.key === 'gameplay.galaxy_shape' && galaxyChoices.includes(value)) return t('configuration.galaxy.' + value);
    if (setting?.key === 'gameplay.paid_boosts') return boostPolicyLabel(value);
    if (value === null || value === undefined) return t('configuration.settings.hidden_value');
    if (setting?.key === 'notifications.browser_min_priority' && browserPriorities.includes(String(value))) {
      return `${value} · ${t('configuration.browser.priority_' + value)}`;
    }
    if (setting?.key === 'planets.relocation_cost') {
      return Number(value) === 0 ? t('configuration.relocation.free') : t('configuration.dark_matter', { count: Number(value) });
    }
    if (['planets.relocation_hours', 'planets.relocation_cooldown_hours'].includes(setting?.key)) {
      if (Number(value) > 0) return t('configuration.hours', { count: Number(value) });
      return t(setting.key === 'planets.relocation_hours' ? 'configuration.unlimited' : 'configuration.relocation.no_wait');
    }
    if (setting?.key === 'planets.relocation_limit' && Number(value) === 0) return t('configuration.unlimited');
    if (setting?.key === 'fleet.expedition_outcomes') return outcomeSummary(value);
    if (setting?.key === 'gameplay.multiplier_schedule') return multiplierSummary(value);
    if (setting?.key === 'navigation.keyboard_keys') return keyboardSummary(value);
    if (setting?.key === 'notifications.default_preset' && texts['configuration.preset.' + value]) return t('configuration.preset.' + value);
    if (setting?.key === 'buildings.order_end_time') return t(value === 'both' ? 'configuration.settings.order_both'
      : value === 'total' ? 'configuration.settings.order_total'
      : value === 'true' ? 'configuration.settings.order_finish' : 'configuration.settings.order_duration');
    if (setting?.dataType === 'boolean') return t(value === 'true' ? 'configuration.on' : 'configuration.off');
    if (value === '') return t('configuration.none');
    if (setting?.key === 'content.blocks') return contentDescription(value);
    if (setting?.key === 'branding.theme') return brandLabel(value);
    if (setting?.key === 'branding.logo') return brandLogoSummary(value);
    if (fundingDate(setting?.key)) return FIELD_TYPES.fundingUtc.show(null, value);
    if (fundingChoices[setting?.key]?.includes(value)) return t('configuration.funding.' + value);
    if (setting?.dataType === 'number' && String(Number(value)).length <= 15) {
      settingNumberFormat ??= new Intl.NumberFormat(language, { maximumFractionDigits: 12 });
      return settingNumberFormat.format(value);
    }
    return value;
  };

  const isLegalDocument = (setting) => ['legal.terms_text', 'legal.privacy_text', 'legal.returns_text'].includes(setting.key);
  function settingSummary(setting) {
    if (setting.secret) return t('configuration.settings.hidden_value');
    const text = settingValue(setting, setting.value);
    // Keep the table readable. Editing and confirmation use the full document.
    return (isLegalDocument(setting) || setting.category === 'branding' || setting.key === 'content.blocks') && text.length > 200 ? Array.from(text).slice(0, 200).join('') + '…' : text;
  }

  // Keep input limits numeric even when zero is displayed as unlimited.
  const settingBound = (setting, value) => setting.category === 'planets' ? String(value) : settingValue(setting, value);

  function settingField(setting) {
    const base = { name: 'value', label: setting.name };
    if (setting.secret) return { ...base, type: 'text', max: 2000, hint: t('configuration.settings.secret_hint') };
    const bound = value => settingBound(setting, value);
    const range = setting.minValue !== null && setting.maxValue !== null
      ? t('configuration.settings.range', { min: bound(setting.minValue), max: bound(setting.maxValue) })
      : setting.minValue !== null ? t('configuration.settings.from', { min: bound(setting.minValue) })
        : setting.maxValue !== null ? t('configuration.settings.up_to', { max: bound(setting.maxValue) }) : '';
    const hint = [range, t(setting.universeId ? 'configuration.settings.global_is' : 'configuration.settings.default_is', { value: settingValue(setting, setting.defaultValue) })].filter(Boolean).join(' ');
    if (setting.key === 'content.blocks') return { ...base, type: 'contentBlocks', original: setting.value, hint: contentText('limit') };
    if (['ai.help_model', 'ai.review_model'].includes(setting.key)) return {
      ...base, type: 'text', max: 120, optional: true, hint: setting.description,
      check: value => /^[A-Za-z0-9._:/-]{0,120}$/.test(value) ? '' : t('configuration.ai.identifier')
    };
    if (setting.key === 'gameplay.galaxy_shape') return { ...base, type: 'choice', hint,
      options: galaxyChoices.map(value => [value, settingValue(setting, value)]) };
    if (setting.category === 'branding') return brandField(setting, base, hint);
    if (['chat.filter_action', 'chat.floating_position'].includes(setting.key)) return { ...base, type: 'choice', hint,
      options: (setting.key === 'chat.filter_action' ? ['hide', 'refuse', 'report'] : ['left', 'right']).map(value => [value, settingValue(setting, value)]) };
    if (fundingChoices[setting.key]) return { ...base, type: 'choice', hint,
      options: fundingChoices[setting.key].map(value => [value, settingValue(setting, value)]) };
    if (fundingDate(setting.key)) return { ...base, type: 'fundingUtc', optional: true, hint };
    if (['funding.currencies','funding.price_rates'].includes(setting.key)) return {
      ...base, type: 'text', max: 200, optional: setting.key === 'funding.price_rates', hint
    };
    if (setting.key === 'funding.title') return { ...base, type: 'text', max: 100, optional: true, hint };
    if (setting.key === 'funding.message') return { ...base, type: 'area', max: 500, optional: true, hint };
    if (setting.key === 'funding.links') return { ...base, type: 'area', max: 5000, rows: 6, optional: true, hint };
    if (setting.key === 'funding.suggested_cents') return { ...base, type: 'text', max: 100, hint,
      check: value => {
        const parts = value.split(',').map(part => part.trim());
        return parts.length <= 8 && parts.every(part => /^\d+$/.test(part) && Number(part) >= 100 && Number(part) <= 100000)
          && new Set(parts.map(Number)).size === parts.length ? '' : setting.description;
      } };
    if (setting.key === 'fleet.expedition_outcomes') return { ...base, type: 'expeditionChances', original: setting.value, hint };
    if (setting.key === 'gameplay.multiplier_schedule') return multiplierField(base, setting, hint);
    if (setting.key === 'navigation.keyboard_keys') return { ...base, type: 'keyboard', hint, original: setting.value };
    if (setting.key === 'gameplay.paid_boosts') return { ...base, type: 'choice', hint,
      options: boostPolicies.map(value => [value, boostPolicyLabel(value)]) };
    if (setting.key === 'fair_play.language') return { ...base, type: 'choice', hint,
      options: ['', 'en', 'de', 'es', 'fr', 'it', 'pt'].map((code, i) => [String(i), code ? new Intl.DisplayNames(document.documentElement.lang || undefined, { type: 'language' }).of(code) : t('configuration.off')]) };
    if (setting.key === 'notifications.browser_min_priority') return { ...base, type: 'choice', hint,
      options: browserPriorities.map(value => [value, settingValue(setting, value)]) };
    if (setting.key === 'notifications.default_preset') return { ...base, type: 'choice', hint,
      options: ['standard', 'balanced', 'essentials', 'everything', 'quiet'].map(value => [value, settingValue(setting, value)]) };
    if (setting.key === 'buildings.order_end_time') return { ...base, type: 'choice', hint,
      options: ['false', 'total', 'both', 'true'].map(value => [value, settingValue(setting, value)]) };
    if (setting.dataType === 'boolean') return { ...base, type: 'choice', hint, options: [['true', t('configuration.on')], ['false', t('configuration.off')]] };
    if (isLegalDocument(setting)) {
      return { ...base, type: 'area', max: 50000, rows: 16, optional: true, hint };
    }
    if (setting.dataType !== 'number') return { ...base, type: 'area', max: 20000, rows: setting.value.length > 200 ? 10 : 3, optional: true, hint };
    return {
      ...base,
      type: 'text',
      hint,
      check: (value) => {
        // Stays text on its way, so no digit is lost.
        if (!(setting.integer ? /^-?\d+$/ : /^-?\d+(\.\d+)?$/).test(value)) return t(setting.integer ? 'configuration.settings.whole' : 'configuration.settings.number');
        if (setting.minValue !== null && Number(value) < Number(setting.minValue)) return range;
        if (setting.maxValue !== null && Number(value) > Number(setting.maxValue)) return range;
        return '';
      }
    };
  }

  /** Scope travels with the data, including retries, never with the current tab. */
  async function readSettings(scope, category) {
    const query = new URLSearchParams(scope);
    if (category) query.set('category', category);
    const answer = await staffApi(`/api/admin/settings${query.size ? '?' + query : ''}`, { headers: universeOf(scope) });
    if (scope.universeId && answer.settings.some((setting) => Number(setting.universeId) !== scope.universeId)) {
      throw new Error(t('configuration.settings.unavailable'));
    }
    for (const group of answer.categories || []) {
      if (!['acs', 'account_age', 'inactivity', 'navigation', 'funding', 'branding', 'content', 'ai', 'notifications', 'planets', 'vacation'].includes(group.category)) continue;
      group.displayName = t(`configuration.settings.${group.category}`);
      group.description = t(`configuration.settings.${group.category}_hint`);
    }
    for (const setting of answer.settings) {
      if (setting.category === 'branding') setting.jsAllowed = answer.brandingJsAllowed === true;
      if (['funding','branding','content','vacation'].includes(setting.category) || setting.key.startsWith('ai.')) {
        const label = 'configuration.' + setting.key;
        setting.name = t(label);
        setting.description = t(label + '_hint');
      }
      if (['gameplay.player_classes','gameplay.alliance_classes','gameplay.auctioneer'].includes(setting.key) || setting.key.startsWith('gameplay.scrap_') || setting.key === 'gameplay.precise_queue_timing' || setting.key === 'gameplay.queue_interval_ms' || setting.key.startsWith('fleet.expedition_') || setting.key === 'gameplay.multiplier_schedule' || setting.key === 'gameplay.galaxy_shape' || browserSettings.includes(setting.key) || ['acs', 'account_age', 'inactivity', 'navigation', 'planets'].includes(setting.category) || setting.key.startsWith('gameplay.overall_') || setting.key.startsWith('gameplay.daily_') || setting.key === 'gameplay.gift_code_days') {
        const label = `configuration.settings.${setting.key.split('.').pop()}`;
        if (texts[label]) {
          setting.name = t(label);
          setting.description = t(`${label}_hint`);
        }
      }
      if (setting.key === 'bots.in_leaderboard') {
        setting.name = t('configuration.settings.bot_standings');
        setting.description = t('configuration.settings.bot_standings_hint');
      }
      if (setting.key === 'bots.enabled') setting.description = t('configuration.settings.bot_stop');
      if (setting.key === 'gameplay.paid_boosts') {
        setting.name = t('configuration.boosts.name');
        setting.description = t('configuration.boosts.hint');
      }
      if (setting.key === 'gameplay.achievement_points_multiplier') {
        setting.name = t('configuration.settings.achievement_points_multiplier');
        setting.description = t('configuration.settings.achievement_points_multiplier_hint');
      }
      if (setting.key === 'gameplay.season_prize_transfers_enabled') {
        setting.name = t('configuration.settings.season_prize_transfers_enabled');
        setting.description = t('configuration.settings.season_prize_transfers_enabled_hint');
      }
      if (setting.key === 'gameplay.helpbot_enabled') {
        setting.name = t('configuration.settings.helpbot_enabled');
        setting.description = t('configuration.settings.helpbot_enabled_hint');
      }
      if (setting.key === 'gameplay.helpbot_questions_per_hour') {
        setting.name = t('configuration.settings.helpbot_questions_per_hour');
        setting.description = t('configuration.settings.helpbot_questions_per_hour_hint');
      }
      if (setting.key === 'gameplay.helpbot_max_chars') {
        setting.name = t('configuration.settings.helpbot_max_chars');
        setting.description = t('configuration.settings.helpbot_max_chars_hint');
      }
      if (setting.key === 'notifications.default_preset') {
        setting.name = t('configuration.preset.name');
        setting.description = t('configuration.preset.hint');
      }
      if (setting.key === 'buildings.forecast_notice') {
        setting.name = t('configuration.settings.forecast_notice');
        setting.description = t('configuration.settings.forecast_notice_hint');
      }
      if (setting.key === 'buildings.confirm_queue_payment') {
        setting.name = t('configuration.settings.confirm_queue_payment');
        setting.description = t('configuration.settings.confirm_queue_payment_hint');
      }
      if (setting.key === 'buildings.order_end_time') {
        setting.name = t('configuration.settings.order_end_time');
        setting.description = t('configuration.settings.order_end_time_hint');
      }
      if (setting.key === 'buildings.queue_forecasts') {
        setting.name = t('configuration.settings.queue_forecasts');
        setting.description = t('configuration.settings.queue_forecasts_hint');
      }
      if (setting.key === 'buildings.compare_forecasts') {
        setting.name = t('configuration.settings.compare_forecasts');
        setting.description = t('configuration.settings.compare_forecasts_hint');
      }
      if (setting.key === 'buildings.demolition_enabled') {
        setting.name = t('configuration.settings.demolition');
        setting.description = t('configuration.settings.demolition_hint');
      } else if (setting.key === 'auth.require_2fa_for_purchases') {
        setting.name = t('configuration.settings.purchase_factor');
        setting.description = t('configuration.settings.purchase_factor_hint');
      }
    }
    return answer;
  }
  const readSetting = async (key, category, scope = {}) => (await readSettings(scope, category)).settings.find((setting) => setting.key === key);

  function screeningPanel(settings, table) {
    const key = name => 'security.scanner_' + name;
    const value = name => settings.find(row => row.key === key(name))?.value;
    const limits = ['enabled','observe','threshold','window','hold'].map(name => settings.find(row => row.key === key(name))).filter(Boolean);
    const checks = settings.filter(row => !limits.includes(row));
    const mode = value('enabled') !== 'true' ? 'disabled' : value('observe') === 'true' ? 'monitor' : 'enforce';
    const detail = mode === 'enforce' && limits.length === 5
      ? escapeHtml(t('configuration.guard.policy', {hits:value('threshold'), window:value('window'), hold:value('hold')})) : '';
    return `<p><strong>${escapeHtml(t('configuration.guard.' + mode))}</strong> ${detail}</p>`
      + table(limits, t('configuration.guard.limits')) + table(checks, t('configuration.guard.checks'));
  }

  function queueTimingSummary(toggle, interval, preview = false) {
    const enabled = toggle.value === 'true';
    const ms = Number(interval.value);
    if (!/^\d+$/.test(interval.value) || ms < 10 || ms > 250) return escapeHtml(t('configuration.settings.range', {min:10, max:250}));
    const actual = enabled ? ms : 250;
    // Every 250 ms full pass checks this universe and resets its next deadline.
    const rate = new Intl.NumberFormat(language).format(4 * Math.ceil(250 / actual));
    const label = t(preview ? 'configuration.settings.queue_preview' : 'configuration.settings.queue_current');
    const detail = enabled ? t('configuration.settings.queue_rate', {rate}) : t('configuration.settings.queue_paused', {ms});
    return `<strong>${escapeHtml(label)} · ${escapeHtml(t('configuration.settings.queue_ms', {ms:actual}))}</strong> <span class="field-hint">${escapeHtml(detail)}</span>`;
  }

  function wireQueueTiming(dialog, key, toggle, interval) {
    const input = $('#edit-value', dialog);
    const numeric = key === interval.key;
    const presets = [10, 25, 50, 100, 250];
    if (numeric) {
      // Keep the normal string-based settings validation, diff and PATCH payload.
      Object.assign(input, {type:'number', min:'10', max:'250', step:'1'});
      input.insertAdjacentHTML('afterend', `<div class="queue-presets" role="group" aria-label="${escapeHtml(interval.name)}">${presets.map(ms =>
        `<button type="button" class="secondary compact-button" data-interval="${ms}">${escapeHtml(t('configuration.settings.queue_ms', {ms}))}</button>`).join('')}</div>`);
    }
    const field = input.closest('.field');
    field.insertAdjacentHTML('beforeend', `<div class="queue-timing">${queueTimingSummary(toggle, interval)}<div role="status" data-queue-preview></div></div>`);
    const buttons = $$('[data-interval]', field);
    const render = () => {
      for (const button of buttons) button.setAttribute('aria-pressed', String(Number(input.value) === Number(button.dataset.interval)));
      $('[data-queue-preview]', field).innerHTML = numeric
        ? queueTimingSummary(toggle, {...interval, value:input.value}, true)
        : queueTimingSummary({...toggle, value:input.value}, interval, true);
    };
    for (const button of buttons) button.addEventListener('click', () => {
      input.value = button.dataset.interval;
      input.dispatchEvent(new Event('input', {bubbles:true}));
    });
    input.addEventListener(numeric ? 'input' : 'change', render);
    render();
  }

  function showSettings(target, category, universe, scope, catalog) {
    const shard = universeOf(scope);
    const reset = t(universe ? 'configuration.settings.use_global' : 'configuration.settings.use_default');
    const resetAll = t(universe ? 'configuration.settings.clear_category' : 'configuration.settings.reset_all');
    const named = (label) => universe ? `${label} · ${universe.name} (#${universe.id})` : label;
    const source = (setting) => universe
      ? statusChip(t(setting.inherited ? 'configuration.settings.inherited' : 'configuration.settings.override'), setting.inherited ? '' : 'warn')
      : setting.modified ? statusChip(t('configuration.settings.changed'), 'warn') : '';
    return loadPanel(target, () => readSettings(scope, category.category), ({ settings, scanner, loginLimits }, seen, reload) => {
      const options = { seen, command: true, reload, shard, seenOnShard: true };
      const find = (key) => settings.find((setting) => setting.key === key);
      const timing = find('gameplay.precise_queue_timing');
      const interval = find('gameplay.queue_interval_ms');
      const modified = settings.filter((setting) => setting.modified && !setting.secret);
      const limits = loginLimits ? `<dl class="facts">${['accounts','addresses'].map(key =>
        `<div><dt>${escapeHtml(t('configuration.guard.' + key))}</dt><dd>${formatNumber(loginLimits[key])}</dd></div>`).join('')}</dl>` : '';
      const counts = limits + (scanner === undefined ? '' : scanner === null
        ? `<p class="field-hint">${escapeHtml(t('configuration.settings.unavailable'))}</p>`
        : `<dl class="facts">${['path','agent','anonymous','unusual','geo','blocks','denied'].map(key =>
          `<div><dt>${escapeHtml(t(`configuration.guard.${key}`))}</dt><dd>${formatNumber(scanner[key] ?? 0)}</dd></div>`).join('')}</dl>
          <p class="field-hint">${escapeHtml(t('configuration.guard.proxy'))} · ${escapeHtml(t(scanner.trusted ? 'configuration.on' : 'configuration.off'))}</p>`);
      const table = (rows, caption = t('configuration.settings.caption')) => dataTable({
        caption, rows,
        empty: t('configuration.settings.none'),
        columns: [
          { label: t('configuration.settings.setting'), html: (setting) => `<span class="row-title">${escapeHtml(setting.name)}</span><span class="row-note">${escapeHtml(setting.description)}</span><code>${escapeHtml(setting.key)}</code>` },
          { label: t('configuration.settings.value'), html: (setting) => `<strong class="long-text">${escapeHtml(settingSummary(setting))}</strong> ${source(setting)}` },
          { label: t(universe ? 'configuration.settings.global' : 'configuration.settings.default'), html: (setting) => `<span class="long-text">${escapeHtml(setting.secret ? '–' : settingValue(setting, setting.defaultValue))}</span>` },
          { label: t('configuration.settings.limits'), value: (setting) => setting.minValue === null && setting.maxValue === null ? '–' : `${setting.minValue === null ? '' : settingBound(setting, setting.minValue)} – ${setting.maxValue === null ? '' : settingBound(setting, setting.maxValue)}` },
          { label: t('configuration.actions'), html: (setting) => actions(
            mayChangeSetting(setting) && actButton('edit', setting.key, t('configuration.change'), setting.name),
            mayChangeSetting(setting) && setting.modified && actButton('reset', setting.key, reset, setting.name),
            !universe && actButton('history', setting.key, t('configuration.history'), setting.name)
          ) }
        ]
      });
      const browser = browserSettings.map(find).filter(Boolean);
      let body;
      if (category.category === 'branding') {
        body = '<div data-brand-sample></div><p class="field-hint">' + escapeHtml(brandText('preview')) + '</p>'
          + '<p class="callout warn">' + escapeHtml(brandText(find('branding.js')?.jsAllowed ? 'enabled' : 'locked')) + '</p>'
          + table(settings);
      } else if (category.category === 'ai') {
        const help = settings.filter(row => row.key.startsWith('gameplay.helpbot_') || row.key.startsWith('ai.help_'));
        const reviews = settings.filter(row => !help.includes(row));
        body = '';
        for (const [rows, title] of [[help, t('configuration.ai.guide')], [reviews, t('configuration.anticheat.opinions')]]) {
          if (rows.length) body += '<h3>' + escapeHtml(title) + '</h3>' + table(rows, title);
        }
      } else if (browser.length) {
        const heading = t('configuration.browser.title');
        const intro = t(universe ? 'configuration.browser.universe' : 'configuration.browser.global');
        const other = settings.filter(row => !browser.includes(row));
        body = `<h3>${escapeHtml(heading)}</h3><p class="field-hint">${escapeHtml(intro)}</p>`
          + table(browser, heading);
        if (other.length) {
          const title = t('configuration.browser.other');
          body += `<h3>${escapeHtml(title)}</h3>` + table(other, title);
        }
      } else if (category.category === 'scanner_guard') {
        body = screeningPanel(settings, table);
      } else if (timing && interval) {
        const rest = settings.filter(row => row !== timing && row !== interval);
        body = `<div class="queue-timing">${queueTimingSummary(timing, interval)}</div>`
          + table([timing, interval], timing.name) + (rest.length ? table(rest) : '');
      } else body = table(settings);
      target.innerHTML = section(category.displayName, counts + body, {
        text: category.description,
        action: modified.length && mayChangeCategory(category.category) ? `<button type="button" class="secondary compact-button" data-act="reset-all">${escapeHtml(resetAll)}</button>` : ''
      });
      if (category.category === 'branding') brandSample($('[data-brand-sample]', target), settings);
      wireActions(target, {
        edit: async (key) => {
          const setting = find(key);
          let worlds;
          if (key === 'content.blocks') {
            try { worlds = (await readPlaces()).universes.filter(world => !world.mergedInto); }
            catch (error) { notify({ tone: 'danger', text: error.message }); return; }
            if (!target.isConnected) return;
          }
          const field = settingField(key === 'gameplay.multiplier_schedule' ? { ...setting, catalog } : setting);
          return changeSomething({
            ...options, title: named(setting.name), text: setting.description,
            fields: [field],
            ...(timing && interval && [timing, interval].includes(setting) ? { wire: dialog => wireQueueTiming(dialog, key, timing, interval) } : {}),
            ...(key === 'fleet.expedition_outcomes' ? { wire: dialog => wireExpeditionChances(dialog, field) } : {}),
            ...(key === 'gameplay.multiplier_schedule' ? { wire: dialog => wireMultiplierSchedule(dialog, field) } : {}),
            ...(key === 'content.blocks' ? { wire: dialog => wireContent(dialog,setting.value,worlds) } : {}),
            ...(setting.category === 'branding' ? { wire: dialog => wireBrand(dialog, setting, settings) } : {}),
            ...(key === 'branding.js' ? { danger: true, preview: ({value}) => brandReview(value) } : {}),
            // Pinning today's global value is a change even when no digit changes.
            rows: universe && setting.inherited ? [[t('configuration.settings.source'), t('configuration.settings.inherited'), t('configuration.settings.override')]] : null,
            values: { value: setting.secret ? '' : setting.value },
            request: ({ value }) => ({ path: '/api/admin/settings', method: 'PATCH', body: { ...scope, key, value: value ?? '' } }),
            current: async () => {
              const now = await readSetting(key, setting.category, scope);
              return { value: now.value ?? '', [t('configuration.settings.source')]: t(now.inherited ? 'configuration.settings.inherited' : 'configuration.settings.override') };
            },
            wrong: (error) => error.code === 'value_not_accepted' ? 'value' : null
          });
        },
        reset: (key) => {
          const setting = find(key);
          return changeSomething({
            ...options, title: named(reset), text: setting.name,
            confirm: reset,
            rows: [[setting.name, settingValue(setting, setting.value), settingValue(setting, setting.defaultValue)]],
            request: () => ({ path: '/api/admin/settings/reset', body: { ...scope, key } }),
            // A new global value changes the reset target as well. Reload before confirming it.
            current: universe ? null : async () => ({ [setting.name]: settingValue(setting, (await readSetting(key, setting.category)).value) })
          });
        },
        'reset-all': () => changeSomething({
          ...options, title: named(resetAll), text: universe ? category.displayName : t('configuration.settings.reset_all_text', { count: modified.length }),
          confirm: resetAll, danger: true,
          rows: modified.map((setting) => [setting.name, settingValue(setting, setting.value), settingValue(setting, setting.defaultValue)]),
          request: () => ({ path: '/api/admin/settings/reset', body: { ...scope, category: category.category } })
        }),
        history: (key) => !universe && showSettingHistory(find(key), seen, reload)
      });
    }, shard);
  }

  async function showSettingHistory(setting, seen, reload) {
    let changes;
    try { ({ changes } = await staffApi(`/api/admin/settings/history?key=${encodeURIComponent(setting.key)}&limit=50`)); }
    catch (error) { return notify({ tone: 'danger', text: error.message }); }
    const dialog = document.createElement('dialog');
    dialog.className = 'editor';
    dialog.setAttribute('aria-labelledby', 'history-title');
    dialog.innerHTML = `<h2 id="history-title">${escapeHtml(t('configuration.settings.history_of', { name: setting.name }))}</h2>${dataTable({
      caption: t('configuration.settings.history_caption'),
      rows: changes,
      empty: t('configuration.settings.no_history'),
      columns: [
        { label: t('configuration.when'), value: (change) => formatDateTime(change.changedAtUnix * 1000) },
        { label: t('configuration.compare.old'), html: (change) => `<span class="long-text">${escapeHtml(settingValue(setting, change.oldValue))}</span>` },
        { label: t('configuration.compare.new'), html: (change) => `<span class="long-text">${escapeHtml(settingValue(setting, change.newValue))}</span>` },
        { label: t('configuration.who'), value: (change) => change.changedByUsername || t('configuration.system') },
        { label: t('admin.field.reason'), value: (change) => change.reason || '–' },
        { label: t('configuration.actions'), html: (change) => mayChangeSetting(setting) && change.oldValue !== null && change.oldValue !== setting.value && (setting.key !== 'branding.js' || !change.oldValue || setting.jsAllowed) ? actButton('restore', change.changeId, t('configuration.settings.restore'), settingValue(setting, change.oldValue)) : '–' }
      ]
    })}<div class="dialog-actions"><button type="button" class="secondary" data-close>${escapeHtml(t('configuration.close'))}</button></div>`;
    document.body.append(dialog);
    dialog.addEventListener('close', () => dialog.remove(), { once: true });
    dialog.addEventListener('click', (event) => {
      const button = event.target.closest('[data-act="restore"]');
      if (!button) return;
      const change = changes.find(({ changeId }) => String(changeId) === button.dataset.id);
      dialog.close();
      changeSomething({
        title: t('configuration.settings.restore'), text: setting.name, seen, command: true, reload,
        ...(setting.key === 'branding.js' ? { danger: true, preview: () => brandReview(change.oldValue) } : {}),
        rows: [[setting.name, settingValue(setting, setting.value), settingValue(setting, change.oldValue)]],
        request: () => ({ path: `/api/admin/settings/history/${change.changeId}/restore` }),
        current: async () => ({ [setting.name]: settingValue(setting, (await readSetting(setting.key, setting.category)).value) })
      });
    });
    openDialog(dialog);
  }

  // Keep the search index confined to the active scope. Values, including
  // secrets, never participate in a match or appear in the results.
  function settingGroups(categories) {
    const groups = [
      ['growth', ['resources', 'economy', 'buildings', 'research']],
      ['conflict', ['ships', 'fleet', 'combat', 'defense', 'acs']],
      ['world', ['universe', 'planets', 'fair_play', 'gameplay', 'alliances', 'events', 'leaderboards']],
      ['people', ['navigation', 'account_age', 'inactivity', 'security', 'scanner_guard', 'moderation', 'notifications', 'chat', 'legal', 'funding', 'branding', 'content', 'ai', 'flex_shop']],
      ['other', []]
    ];
    return groups.map(([name, keys]) => ({
      name, areas: categories.filter(area => keys.includes(area.category)
        || (!keys.length && !groups.some(([, known]) => known.includes(area.category))))
    })).filter(group => group.areas.length);
  }

  const settingTerms = value => String(value || '').normalize('NFD').replace(/\p{M}/gu, '')
    .toLowerCase().replace(/[._-]/g, ' ').trim();

  function settingMatches(index, query) {
    const words = settingTerms(query).split(/\s+/);
    return index.filter(item => words.every(word => item.terms.includes(word)))
      .sort((a, b) => Number(b.label.startsWith(words[0])) - Number(a.label.startsWith(words[0])));
  }

  function browseSettings(target, categories, settings, universe, scope) {
    const groups = settingGroups(categories.filter(area => area.settings > 0));
    if (!groups.length) {
      target.textContent = t('configuration.settings.none');
      return finish(target);
    }
    const label = key => escapeHtml(t('configuration.settings.' + key));
    const requested = staffAddress().searchParams.get('tab');
    let current = groups.find(group => group.areas.some(area => area.category === requested)) || groups[0];
    const index = [];
    for (const group of groups) for (const area of group.areas) {
      for (const { category, key, name, description } of settings) {
        if (category !== area.category) continue;
        const topic = browserSettings.includes(key) ? t('configuration.browser.title') : '';
        const terms = settingTerms([name, key, description, topic, area.displayName].join(' '));
        index.push({ group, area, name, key, terms, label: settingTerms(name) });
      }
    }
    target.innerHTML = `<div class="toolbar">
      <label>${label('group')}<select id="settings-group">${groups.map(group =>
        `<option value="${group.name}">${label('group_' + group.name)}</option>`).join('')}</select></label>
      <label>${label('find')}<input type="search" id="settings-search" aria-describedby="settings-search-help" aria-controls="settings-results" autocomplete="off"></label>
      <span class="field-hint" id="settings-search-help">${label('find_hint')}</span></div>
      <p class="field-hint" role="status" data-result-count></p>
      <div id="settings-results" hidden></div><div data-areas></div>`;
    const groupPicker = $('#settings-group', target);
    const search = $('#settings-search', target);
    const results = $('#settings-results', target);
    const count = $('[data-result-count]', target);
    const areas = $('[data-areas]', target);
    let matches = [];

    function openGroup(group, selected, key) {
      current = group;
      groupPicker.value = current.name;
      if (selected) {
        const address = staffAddress();
        address.searchParams.set('tab', selected);
        replaceStaffAddress(address);
      }
      const tabs = group.areas.map(area => ({
        name: area.category,
        title: area.displayName,
        load: async panel => {
          await showSettings(panel, area, universe, scope, settings);
          if (!key || selected !== area.category || !panel.isConnected || panel.hidden || areas.hidden) return;
          const row = $$('code', panel).find(code => code.textContent === key)?.closest('tr');
          if (row) {
            row.tabIndex = -1;
            row.focus({ preventScroll: true });
            row.scrollIntoView({ block: 'center' });
          }
        }
      }));
      if (!universe) tabs.push({ name: 'recent', title: t('configuration.settings.recent'), load: showRecentChanges });
      tabbedView(areas, t('configuration.settings.categories'), tabs, universe ? { universe: universe.id } : {});
    }

    function filter() {
      const term = settingTerms(search.value);
      areas.hidden = Boolean(term);
      results.hidden = !term;
      matches = term ? settingMatches(index, term) : [];
      count.textContent = !term ? '' : matches.length
        ? t('configuration.settings.found', { count: matches.length }) : t('configuration.settings.no_matches');
      results.innerHTML = matches.map(({ name, key, area }, i) =>
        `<p><button class="secondary compact-button" type="button" data-result="${i}">${escapeHtml(name)}</button> <span class="row-note">${escapeHtml(area.displayName)} · <code>${escapeHtml(key)}</code></span></p>`).join('');
    }
    function choose(item) {
      if (!item) return;
      search.value = '';
      filter();
      openGroup(item.group, item.area.category, item.key);
    }
    search.addEventListener('input', filter);
    search.addEventListener('keydown', event => {
      if (event.key === 'Enter' && !event.isComposing) { event.preventDefault(); choose(matches[0]); }
    });
    results.addEventListener('click', event => {
      const button = event.target.closest('[data-result]');
      if (button) choose(matches[Number(button.dataset.result)]);
    });
    groupPicker.addEventListener('change', () => {
      const group = groups.find(one => one.name === groupPicker.value);
      search.value = '';
      filter();
      openGroup(group, group.areas[0].category);
    });
    const focus = staffAddress().searchParams.get('setting');
    if (requested === 'gameplay' && focus === 'gameplay.multiplier_schedule') openGroup(current, requested, focus);
    else openGroup(current);
    finish(target);
  }

  registerView('settings', async (root) => {
    loading(root, t('configuration.loading'));
    let universes;
    try { ({ universes } = await readPlaces()); }
    catch (error) { return failure(root, error); }
    const choices = universes.filter(({ mergedInto }) => !mergedInto);
    const wanted = staffAddress().searchParams.get('universe');
    const unknown = wanted !== null && !choices.some(({ id }) => String(id) === wanted);
    root.innerHTML = `<div class="toolbar"><label for="settings-scope">${escapeHtml(t('configuration.settings.scope'))}
      <select id="settings-scope" aria-describedby="settings-hint">
        ${unknown ? `<option value="missing" selected disabled>${escapeHtml(t('configuration.settings.unavailable'))}</option>` : ''}
        <option value="">${escapeHtml(t('configuration.settings.global'))}</option>
        ${choices.map(({ id, name }) => `<option value="${escapeHtml(id)}"${String(id) === wanted ? ' selected' : ''}>${escapeHtml(name)} (#${escapeHtml(id)})</option>`).join('')}
      </select></label><p class="field-hint" id="settings-hint"></p></div><div data-settings></div>`;
    const select = $('#settings-scope', root);
    async function show() {
      // Remove the previous scope's controls immediately. A slower response
      // can never put them back under a different universe's name.
      const target = document.createElement('div');
      $('[data-settings]', root).replaceChildren(target);
      const universe = choices.find(({ id }) => String(id) === select.value);
      const hint = $('#settings-hint', root);
      if (select.value && !universe) {
        hint.textContent = t('configuration.settings.unavailable');
        return;
      }
      const scope = universe ? { universeId: Number(universe.id) } : {};
      hint.textContent = universe ? t('configuration.settings.universe_hint', { name: universe.name }) : t('configuration.settings.global_hint');
      loading(target, t('configuration.loading'));
      let categories, settings;
      try { ({ categories, settings } = await readSettings(scope)); }
      catch (error) { if (root.contains(target)) failure(target, error, show); return; }
      if (!root.contains(target)) return;
      browseSettings(target, categories, settings, universe, scope);
    }
    select.addEventListener('change', () => {
      const address = staffAddress();
      if (select.value) address.searchParams.set('universe', select.value);
      else address.searchParams.delete('universe');
      replaceStaffAddress(address);
      show();
    });
    await show();
    finish(root);
  });

  function showRecentChanges(target) {
    return loadPanel(target, () => staffApi('/api/admin/settings/history?limit=100'), ({ changes }) => {
      target.innerHTML = section(t('configuration.settings.recent'), dataTable({
        caption: t('configuration.settings.recent_caption'),
        rows: changes,
        empty: t('configuration.settings.no_history'),
        columns: [
          { label: t('configuration.settings.setting'), html: (change) => `<code>${escapeHtml(change.key)}</code>` },
          { label: t('configuration.compare.old'), html: (change) => `<span class="long-text">${escapeHtml(settingValue(change, change.oldValue))}</span>` },
          { label: t('configuration.compare.new'), html: (change) => `<span class="long-text">${escapeHtml(settingValue(change, change.newValue))}</span>` },
          { label: t('configuration.when'), value: (change) => formatDateTime(change.changedAtUnix * 1000) },
          { label: t('configuration.who'), value: (change) => change.changedByUsername || t('configuration.system') },
          { label: t('admin.field.reason'), value: (change) => change.reason || '–' }
        ]
      }));
    });
  }

  // --- Universes ----------------------------------------------------------------

  const UNIVERSE_TONES = { online: 'good', maintenance: 'warn', closed: 'danger', creating: '' };
  const NEXT_STATES = { creating: ['online', 'maintenance'], online: ['maintenance', 'closed'], maintenance: ['online', 'closed'], closed: ['online', 'maintenance'] };
  const readUniverses = async () => (await staffApi('/api/admin/universes')).universes;

  registerView('universes', (root) => {
    const selected = staffAddress().searchParams.get('id');
    if (selected !== null) return showUniverses(root, selected);
    return tabbedView(root, t('configuration.universes.title'), [
      { name: 'list', title: t('configuration.universes.title'), load: showUniverses },
      { name: 'merge', title: t('configuration.merge.title'), needs: ['*'], load: showMerge },
      { name: 'stuck', title: t('configuration.stuck.title'), needs: ['fleet:manage'], load: showStuckFleets }
    ]);
  });

  registerView('player-notices', root => {
    const wanted = staffAddress().searchParams.get('universe');
    return loadPanel(root, readUniverses, (worlds, seen, reload) => {
      const rows = worlds.filter(row => !row.mergedInto);
      const selected = wanted === null && rows.length === 1 ? rows[0] : rows.find(row => String(row.id) === wanted);
      if (!selected) {
        root.innerHTML = (wanted === null ? '' : `<p class="callout" role="alert">${escapeHtml(t('configuration.settings.unavailable'))}</p>`) + noticeDirectory(rows);
        return;
      }
      const id = String(selected.id);
      const find = key => key === id ? selected : undefined;
      const now = key => async () => (await readUniverses()).find(row => String(row.id) === key && !row.mergedInto);
      const change = (key, options) => {
        if (!find(key)) return;
        return changeSomething({ seen, shard: shardOf(selected), command: true, reload, ...options,
          title: `${options.title}: ${selected.name} (#${id})`,
          request: values => ({ path: `/api/admin/universes/${id}`, method: 'PATCH', body: options.body(values) }) });
      };
      root.innerHTML = `<div class="notice-workspace">${noticeWorkspace(selected, rows.length > 1)}</div>`;
      wireActions(root, {
        publish: id => {
          const row = find(id);
          if (row && !row.mergedInto && (row.notices?.length || 0) < 20) return change(id, publishNotice(row));
        },
        withdraw: key => {
          const [id, noticeId] = key.split(':');
          const row = find(id);
          const notice = row?.notices?.find(item => String(item.id) === noticeId);
          if (!notice || row.mergedInto) return;
          return change(id, {
            title: t('configuration.notices.withdraw'), confirm: t('configuration.notices.withdraw'), danger: true,
            rows: [[`#${noticeId}`, notice.text[language] || notice.text['en-US'], t('configuration.none')]],
            body: () => ({ change: 'withdraw', noticeId: notice.id })
          });
        },
        announce: (id) => find(id) && change(id, {
          title: t('configuration.universes.announce'), text: t('configuration.universes.announce_text'),
          fields: [{ name: 'text', label: t('configuration.universes.announcement'), type: 'texts', optional: true, hint: t('configuration.universes.notice_hint') }],
          values: { text: find(id).announcement || {} },
          current: async () => ({ text: (await now(id)())?.announcement || {} }),
          body: ({ text }) => ({ change: 'announcement', text })
        }),
      });
    });
  });

  // Registration decisions belong to a single universe and its current shard.
  registerView('registrations', (root) => {
    const wanted = staffAddress().searchParams.get('universe');
    return loadPanel(root, readUniverses, (worlds) => {
      const available = worlds.filter(row => !row.mergedInto);
      const selected = available.find(row => String(row.id) === wanted);
      if (!selected) {
        root.innerHTML = (wanted === null ? '' : `<p class="callout" role="alert">${escapeHtml(t('configuration.settings.unavailable'))}</p>`) +
          section(t('configuration.universes.title'), dataTable({
            caption: t('configuration.access.registrations'), rows: available, empty: t('configuration.none'),
            columns: [
              { label: t('configuration.name'), html: row => `<a href="${escapeHtml(apiPrefix)}/registrations?universe=${Number(row.id)}"><bdi>${escapeHtml(row.name)}</bdi> · #${Number(row.id)}</a>` },
              { label: t('configuration.universes.state'), html: universeState },
              { label: t('configuration.universes.registration'), value: row => universeRegistration(row.registrationOpen) }
            ]
          }));
        return;
      }
      root.innerHTML = `<div class="toolbar"><a href="${escapeHtml(apiPrefix)}/registrations">← ${escapeHtml(t('configuration.access.registrations'))}</a>
        <a href="${universeAddress(selected.id)}">${escapeHtml(t('configuration.universes.access'))}</a></div><div data-registration-panel></div>`;
      showRegistrations($('[data-registration-panel]', root), selected);
    });
  });

  function showRegistrations(panel, world) {
    const headers = shardOf(world);
    const read = () => staffApi(`/api/admin/universes/${world.id}/registrations`, { headers });
    const states = {
      pending: t('configuration.given.state.waiting'),
      approved: t('configuration.given.state.approved'),
      rejected: t('configuration.given.state.refused')
    };
    const settings = row => ({
      registrationOpen: row.registrationOpen, preregistrationOpen: row.preregistrationOpen,
      approvalRequired: row.approvalRequired, announcement: row.announcement || ''
    });
    return loadPanel(panel, read, (row, seen, reload) => {
      const fields = [
        { name: 'registrationOpen', label: t('configuration.universes.registration_field'), type: 'check' },
        { name: 'preregistrationOpen', label: t('configuration.universes.early'), type: 'check',
          fixed: !row.launchAt, hint: row.launchAt ? '' : t('configuration.universes.need_launch') },
        { name: 'approvalRequired', label: t('configuration.access.review'), type: 'check' },
        { name: 'announcement', label: t('configuration.access.notice'), type: 'area', max: 1000, optional: true }
      ];
      const values = settings(row);
      const requests = row.requests;
      const decide = (request, action, label, tone) => actButton(action, request.id, t(label), request.username, tone);
      panel.innerHTML = section(`${world.name} · #${world.id}`, facts([
        [t('configuration.universes.launch'), row.launchAt ? escapeHtml(formatDateTime(row.launchAt * 1000)) : '–'],
        ...fields.slice(0, 3).map(field => [field.label, escapeHtml(showValue(field, values[field.name]))])
      ]) + (values.announcement ? `<p class="callout long-text" dir="auto">${escapeHtml(values.announcement)}</p>` : ''), {
        text: t('configuration.access.hint'),
        action: actButton('registration-settings', world.id, t('configuration.change'), world.name)
      }) + section(t('configuration.access.requests'), dataTable({
        caption: t('configuration.access.requests'), rows: requests, empty: t('configuration.none'),
        columns: [
          { label: t('configuration.name'), value: request => request.username },
          { label: t('people.when'), value: request => formatDateTime(request.createdAt * 1000) },
          { label: t('configuration.payments.state'), html: request => statusChip(states[request.status], { pending: 'warn', approved: 'good', rejected: 'danger' }[request.status]) },
          { label: t('configuration.actions'), html: request => request.status === 'pending' ? actions(
            decide(request, 'approve', 'configuration.given.approve', 'secondary'),
            decide(request, 'reject', 'configuration.given.refuse', 'danger')
          ) : '–' }
        ]
      }));
      const change = (options, body) => changeSomething({
        ...options, seen, command: true, reload, shard: headers, seenOnShard: true,
        request: chosen => ({ path: `/api/admin/universes/${world.id}/registrations`, method: 'POST', body: body(chosen) })
      });
      const decision = (action, label, next) => id => {
        const request = requests.find(item => String(item.id) === id && item.status === 'pending');
        if (!request) return;
        return change({
          title: `${t(label)} · ${world.name}`, danger: action === 'reject', confirm: t(label),
          rows: [[request.username, states.pending, states[next]]]
        }, () => ({ action, userId: request.id }));
      };
      wireActions(panel, {
        'registration-settings': () => change({
          title: `${t('configuration.access.registrations')} · ${world.name}`, text: t('configuration.access.hint'),
          fields, values, current: async () => settings(await read())
        }, chosen => ({ action: 'settings', ...settings(chosen) })),
        approve: decision('approve', 'configuration.given.approve', 'approved'),
        reject: decision('reject', 'configuration.given.refuse', 'rejected')
      });
    }, headers);
  }

  const accessFields = () => [
    { name: 'launchAt', label: t('configuration.universes.launch'), type: 'time', optional: true },
    { name: 'preregistrationOpen', label: t('configuration.universes.early'), type: 'check',
      check: (enabled) => enabled && !document.getElementById('edit-launchAt').value ? t('configuration.universes.need_launch') : '' },
    { name: 'invitationOnly', label: t('configuration.universes.invite_only'), type: 'check' },
    { name: 'showSelectorWhenSingle', label: t('configuration.universes.selector'), type: 'check' }
  ];

  function invitationStatus(invite) {
    if (invite.revoked) return t('configuration.mcp.revoked');
    if (invite.uses >= invite.maxUses) return t('configuration.universes.exhausted');
    if (invite.expiresAt * 1000 <= Date.now()) return t('configuration.mcp.over');
    return null;
  }

  function invitationList(universe) {
    const rows = universe.invitations || [];
    if (!rows.length) return '';
    const caption = t('configuration.universes.invitations');
    return `<details><summary>${escapeHtml(caption)} (${rows.length})</summary>${dataTable({ caption, rows, empty: '', columns: [
      { label: caption, value: (row) => `#${row.id}` },
      { label: t('configuration.mcp.expires'), value: (row) => formatDateTime(row.expiresAt * 1000) },
      { label: t('configuration.universes.uses'), value: (row) => `${formatNumber(row.uses)} / ${formatNumber(row.maxUses)}` },
      { label: t('configuration.actions'), html: (row) => {
        const status = invitationStatus(row);
        return status ? escapeHtml(status) : actButton('revoke-invitation', `${universe.id}:${row.id}`, t('configuration.mcp.revoke'), `#${row.id}`, 'danger');
      } }
    ] })}</details>`;
  }

  function invitationLink(site, id, token) {
    return `${site.replace(/\/$/, '')}/register?universe=${id}#${new URLSearchParams({ invite: token })}`;
  }

  function revealInvitation(universe, { token, issuedInvitationId }) {
    const site = meta('game-url') || '';
    const dialog = document.createElement('dialog');
    dialog.setAttribute('aria-labelledby', 'invite-title');
    dialog.innerHTML = `<h2 id="invite-title">${escapeHtml(universe.name)} · #${escapeHtml(issuedInvitationId)}</h2>
      <p id="invite-help">${escapeHtml(t('configuration.universes.once'))}${site ? '' : ' ' + escapeHtml(t('configuration.universes.relative'))}</p>
      <div class="field"><label for="invite-link">${escapeHtml(t('configuration.universes.link'))}</label>
      <textarea id="invite-link" aria-describedby="invite-help" rows="4" readonly autocomplete="off" spellcheck="false" dir="ltr"></textarea></div>
      <div class="dialog-actions"><button type="button" class="secondary" data-close>${escapeHtml(t('configuration.close'))}</button>
      <button type="button" data-copy>${escapeHtml(t('configuration.copy'))}</button></div>`;
    const link = $('textarea', dialog);
    link.value = invitationLink(site, universe.id, token);
    $('[data-copy]', dialog).addEventListener('click', async () => {
      try { await navigator.clipboard.writeText(link.value); notify({ tone: 'good', text: t('configuration.copied') }); }
      catch { link.focus(); link.select(); }
    });
    $('[data-close]', dialog).addEventListener('click', () => dialog.close());
    dialog.addEventListener('close', () => { link.value = ''; dialog.remove(); }, { once: true });
    document.body.append(dialog);
    openDialog(dialog);
  }

  const universeState = ({ state }) => tipWord(
    statusChip(t(`configuration.universes.state.${state}`), UNIVERSE_TONES[state]),
    ['maintenance', 'closed'].includes(state) && tipText(t(`configuration.universes.to.${state}_text`))
  );
  FIELD_TYPES.playHours = {
    group:true,
    input: (_, value) => playEditor(value),
    read: (_, node) => readPlayHours(node),
    problem: (_, node, value) => playHoursProblem(value),
    show: (_, value) => displayPlayHours(value)
  };
  const universeNameField = () => ({ name: 'name', label: t('configuration.name'), min: 3, max: 100,
    check: (name) => [...name.trim()].length < 3 || [...name.trim()].length > 50 ? t('configuration.universes.name_length') : '' });
  const universeDescriptionField = () => ({
    name: 'description', label: t('configuration.description'), type: 'area', max: 1000,
    optional: true, hint: t('configuration.universes.description_hint')
  });
  // A window belongs to the day it starts, including when it spans midnight.
  const playDays = [1,2,3,4,5,6,7];
  const playHoursField = () => ({
    name:'playHours', type:'playHours', label:t('configuration.play_hours.title'),
    hint:t('configuration.play_hours.hint'), none:t('configuration.play_hours.always')
  });
  const playDay = (day, length = 'short') => new Intl.DateTimeFormat(language, { weekday:length, timeZone:'UTC' })
    .format(Date.UTC(2024, 0, day));
  function displayPlayHours(value) {
    if (!value) return t('configuration.play_hours.always');
    const lines = value.windows.map(({ days, start, end }) => {
      const names = days.length === 7 ? t('configuration.play_hours.daily') : days.map(day => playDay(day)).join(', ');
      return names + ' · ' + start + '–' + end + (end < start ? ' ' + t('configuration.play_hours.overnight') : '');
    });
    return [value.timeZone, ...lines, t(value.pauseGameplay ? 'configuration.play_hours.paused' : 'configuration.play_hours.running')].join('\n');
  }
  function playHoursProblem(value) {
    if (!value) return '';
    if (!value.timeZone || !value.windows.length || value.windows.length > 32) return t('configuration.play_hours.invalid');
    const clock = /^([01]\d|2[0-3]):[0-5]\d$/;
    for (const { days, start, end } of value.windows) {
      if (!days.length || !clock.test(start) || !(clock.test(end) || end === '24:00') || start === end) return t('configuration.play_hours.invalid');
    }
    return '';
  }
  function playWindow({ days, start, end }) {
    const label = key => escapeHtml(t(key));
    return `<fieldset class="play-window"><legend>${label('configuration.play_hours.window')}</legend>
      <div class="play-days">${playDays.map(day => `<label><input type="checkbox" value="${day}" data-day${days.includes(day) ? ' checked' : ''}><span aria-hidden="true">${escapeHtml(playDay(day))}</span><span class="sr-only">${escapeHtml(playDay(day,'long'))}</span></label>`).join('')}</div>
      <div class="button-row">${[['week',t('configuration.play_hours.week')],['weekend',t('configuration.play_hours.weekend')],['all',t('configuration.play_hours.daily')]].map(([key,text]) =>
        `<button type="button" class="link-button" data-day-group="${key}">${escapeHtml(text)}</button>`).join('')}</div>
      <div class="play-times">
        <label>${label('configuration.play_hours.start')}<input data-start value="${escapeHtml(start)}" type="time" required></label>
        <label>${label('configuration.play_hours.end')}<input data-end value="${escapeHtml(end)}" type="text" maxlength="5" placeholder="23:00" required></label>
        <button type="button" class="secondary compact-button" data-drop-window>${label('configuration.field.remove_row')}</button>
      </div>
    </fieldset>`;
  }
  function playEditor(value) {
    const zone = value?.timeZone || 'UTC';
    const zones = [...new Set(['UTC', zone, ...(Intl.supportedValuesOf?.('timeZone') || [])])];
    return `<label class="play-enabled"><input type="checkbox" data-limit-hours${value ? ' checked' : ''}>${escapeHtml(t('configuration.play_hours.enable'))}</label>
      <div class="play-editor"${value ? '' : ' hidden'}>
        <label>${escapeHtml(t('configuration.play_hours.zone'))}<input type="text" data-zone list="play-zones" autocomplete="off" value="${escapeHtml(zone)}" required></label>
        <datalist id="play-zones">${zones.map(name => `<option value="${escapeHtml(name)}"></option>`).join('')}</datalist>
        <label class="play-enabled"><input type="checkbox" data-pause-gameplay${value?.pauseGameplay ? ' checked' : ''}>${escapeHtml(t('configuration.play_hours.pause'))}</label>
        <div data-windows>${(value?.windows || []).map(playWindow).join('')}</div>
        <div class="button-row">${[['lunch',t('configuration.play_hours.lunch')],['evening',t('configuration.play_hours.evening')],['custom',t('configuration.play_hours.add')]].map(([key,text]) =>
          `<button type="button" class="secondary compact-button" data-add-window="${key}">${escapeHtml(text)}</button>`).join('')}</div>
        <p data-hours-preview class="callout long-text" role="status"></p>
      </div>`;
  }
  function readPlayHours(node) {
    if (!$('[data-limit-hours]', node).checked) return null;
    return {
      timeZone: $('[data-zone]', node).value.trim(),
      pauseGameplay: $('[data-pause-gameplay]', node).checked,
      windows: $$('.play-window', node).map(row => ({
        days: $$('[data-day]:checked', row).map(input => Number(input.value)),
        start: $('[data-start]', row).value, end: $('[data-end]', row).value.trim()
      }))
    };
  }
  function wirePlayHours(dialog) {
    const node = $('#edit-playHours', dialog);
    const list = $('[data-windows]', node);
    const update = () => {
      const value = readPlayHours(node);
      $('.play-editor', node).hidden = !value;
      for (const button of $$('[data-add-window]', node)) button.disabled = list.childElementCount >= 32;
      $('[data-hours-preview]', node).textContent = playHoursProblem(value) || displayPlayHours(value);
      fieldError(node, '');
    };
    node.addEventListener('change', update);
    node.addEventListener('input', update);
    node.addEventListener('click', event => {
      const button = event.target.closest('button');
      if (!button) return;
      const row = button.closest('.play-window');
      if (button.dataset.addWindow && list.childElementCount < 32) {
        const [start,end] = { lunch:['12:00','14:00'], evening:['18:00','23:00'], custom:['00:00','24:00'] }[button.dataset.addWindow];
        list.insertAdjacentHTML('beforeend', playWindow({ days:playDays, start, end }));
        $('[data-day]', list.lastElementChild).focus();
      } else if (button.hasAttribute('data-drop-window')) {
        row.remove();
        $('[data-add-window]', node).disabled = false;
        $('[data-add-window]', node).focus();
      } else if (button.dataset.dayGroup) {
        for (const input of $$('[data-day]', row)) {
          input.checked = button.dataset.dayGroup === 'all' || (button.dataset.dayGroup === 'week' ? Number(input.value) <= 5 : Number(input.value) > 5);
        }
      }
      update();
    });
    update();
  }

  const universeAddress = (id) => escapeHtml(`${apiPrefix}/universes?id=${encodeURIComponent(id)}`);
  const universeRegistration = (open) => t(open ? 'configuration.universes.registration_open' : 'configuration.universes.registration_closed');
  const fleetSpeed = (row) => fromUnits(row.fleetSpeedMultiplierMilli, 3, true);

  function universeDirectory(rows) {
    const title = t('configuration.universes.title');
    return section(title, dataTable({ caption: title, rows, empty: t('configuration.none'), columns: [
      { label: t('configuration.name'), html: (row) => `<a class="row-title long-text" data-universe="${escapeHtml(row.id)}" href="${universeAddress(row.id)}"><bdi>${escapeHtml(row.name)}</bdi></a>
        <span class="row-note">#${escapeHtml(row.id)}${row.shardId ? ' · ' + escapeHtml(row.shardId) : ''}</span>` },
      { label: t('configuration.universes.state'), html: (row) => universeState(row) + (row.mergedInto
        ? `<span class="row-note">${escapeHtml(t('configuration.universes.merged_into', { id: row.mergedInto }))}</span>` : '') },
      { label: t('configuration.universes.players'), number: true, value: (row) => formatNumber(row.players) },
      { label: t('configuration.universes.speed'), number: true, value: (row) => `${formatNumber(row.speed)}×` },
      { label: t('configuration.universes.fleet_speed'), number: true, value: (row) => `${fleetSpeed(row)}×` },
      { label: t('configuration.universes.launch'), value: (row) => row.launchAt ? formatDateTime(row.launchAt * 1000) : '–' },
      { label: t('configuration.universes.registration'), html: (row) => {
        const early = row.launchAt * 1000 > Date.now();
        const open = !row.mergedInto && row.state === 'online' && (early ? row.preregistrationOpen : row.registrationOpen);
        const label = open && early ? t('configuration.universes.preregistration') : universeRegistration(open);
        return escapeHtml(label) + (open && row.invitationOnly ? `<span class="row-note">${escapeHtml(t('configuration.universes.invite_only'))}</span>` : '');
      } },
      { label: t('configuration.actions'), html: (row) => `<a class="button secondary compact-button" href="${universeAddress(row.id)}">${escapeHtml(t('configuration.open'))}<span class="sr-only"> ${escapeHtml(row.name)}</span></a>` }
    ] }), {
      text: t('configuration.universes.text'),
      action: `<button type="button" data-act="create">${escapeHtml(t('configuration.universes.create'))}</button>`
    });
  }

  const canLinkSeason = row => Boolean(row && !row.season && !row.mergedInto && row.players === 0 && row.state !== 'closed' && can('game:events'));

  function seasonSummary(season) {
    const rewards = (season.rewards || []).map(({ toRank, darkMatter, cosmetic }) =>
      escapeHtml(t('configuration.seasons.step', { rank: formatNumber(toRank), amount: formatNumber(darkMatter) }))
      + (cosmetic ? ' · ' + escapeHtml(cosmetic) : ''));
    return facts([
      [t('configuration.name'), escapeHtml(season.name)],
      [t('configuration.shop.period'), escapeHtml(`${formatDateTime(season.startsAtUnix * 1000)} – ${formatDateTime(season.endsAtUnix * 1000)}`)],
      [t('configuration.seasons.score'), escapeHtml(`${scoreName(season.category)} · ${t(`configuration.seasons.basis.${season.basis}`)}`)],
      [t('configuration.seasons.rewards'), rewards.join('<br>') || escapeHtml(t('configuration.none'))],
      [t('configuration.shop.price_dm'), escapeHtml(formatNumber(season.price))]
    ]) + (season.description ? `<p class="long-text">${escapeHtml(season.description)}</p>` : '');
  }

  function universeSeason(row, button) {
    if (row.mergedInto) return '';
    const manage = can('game:events') ? `<a class="button secondary compact-button" href="${escapeHtml(apiPrefix)}/seasons?universe=${Number(row.id)}">${escapeHtml(t('configuration.seasons.title'))}</a>` : '';
    const link = canLinkSeason(row) ? button('season', 'configuration.season_link.publish') : '';
    const details = row.season ? seasonSummary(row.season) + (row.season.ended ? statusChip(t('configuration.seasons.state.closed'), '') : '') : '';
    const hint = row.season ? t('configuration.season_link.locked') : link ? t('configuration.season_link.hint') : t('configuration.season_link.requires');
    return section(t('configuration.season_link.title'), details + `<p class="field-hint">${escapeHtml(hint)}</p><div class="button-row">${link}${manage}</div>`);
  }

  async function publishSeason(row, change) {
    if (!canLinkSeason(row)) return;
    let seasons;
    try { ({ seasons } = await staffApi(`/api/admin/seasons/${row.id}`, { headers: shardOf(row) })); }
    catch (error) { return notify({ tone: 'danger', text: error.message }); }
    const choices = seasons.filter(season => season.state === 'scheduled' && !season.final && season.startsAtUnix * 1000 > Date.now());
    if (!choices.length) return notify({ tone: 'warn', text: t('configuration.season_link.empty') });
    return change(String(row.id), {
      title: t('configuration.season_link.publish'), confirm: t('configuration.season_link.publish'),
      text: t('configuration.season_link.hint'), danger: true, isNew: true,
      fields: [
        { name: 'ladderId', label: t('configuration.seasons.title'), type: 'choice',
          options: choices.map(season => [Number(season.id), `${season.name} · #${season.id} · ${formatDateTime(season.startsAtUnix * 1000)}`]) },
        { name: 'price', label: t('configuration.shop.price_dm'), type: 'whole', min: 0, max: 50000, hint: t('configuration.season_link.price') }
      ],
      values: { price: 0 },
      preview: ({ ladderId, price }) => seasonSummary({ ...choices.find(season => Number(season.id) === ladderId), price })
        + `<p class="callout">${escapeHtml(t('configuration.boosts.name'))} · ${escapeHtml(boostPolicyLabel(row.paidBoosts))}</p><p>${escapeHtml(t('configuration.season_link.hint'))}</p>`,
      body: ({ ladderId, price }) => ({ change: 'season', ladderId, price })
    });
  }

  const noticeModes = () => [
    ['feed', t('configuration.notices.feed')],
    ['dismissible', t('configuration.notices.dismissible')],
    ['fixed', t('configuration.notices.fixed')]
  ];

  const noticeAddress = id => escapeHtml(`${apiPrefix}/player-notices?universe=${encodeURIComponent(id)}`);

  function noticeDirectory(rows) {
    const title = t('configuration.universes.title');
    return section(title, dataTable({ caption: title, rows, empty: t('configuration.none'), columns: [
      { label: t('configuration.name'), html: row => `<a class="row-title" href="${noticeAddress(row.id)}"><bdi>${escapeHtml(row.name)}</bdi></a>
        <span class="row-note">#${Number(row.id)}${row.shardId ? ' · ' + escapeHtml(row.shardId) : ''}</span>` },
      { label: t('configuration.universes.state'), html: universeState },
      { label: t('configuration.notices.feed'), number: true, value: row => formatNumber((row.notices || []).filter(n => n.mode === 'feed').length) },
      { label: t('configuration.notices.pinned'), number: true, value: row => formatNumber((row.notices || []).filter(n => n.mode !== 'feed').length) },
      { label: t('configuration.universes.announcement'), html: row => noticeTranslations(row.announcement) },
      { label: t('configuration.actions'), html: row => `<a class="button secondary compact-button" href="${noticeAddress(row.id)}">${escapeHtml(t('configuration.open'))}<span class="sr-only"> ${escapeHtml(row.name)}</span></a>` }
    ] }), { text: t('configuration.notices.directory') });
  }

  function noticeTranslations(texts) {
    const entries = Object.entries(texts || {}).filter(([, text]) => text);
    if (!entries.length) return escapeHtml(t('configuration.none'));
    const first = entries.find(([lang]) => lang === language) || entries.find(([lang]) => lang === 'en-US') || entries[0];
    const line = ([lang, text]) => `<p class="long-text" dir="auto" lang="${escapeHtml(lang)}">${escapeHtml(text)}</p>`;
    return entries.length === 1 ? line(first)
      : `<details><summary class="long-text" dir="auto" lang="${escapeHtml(first[0])}">${escapeHtml(first[1])}</summary>${entries.filter(entry => entry !== first).map(line).join('')}</details>`;
  }

  function noticeWorkspace(row, several) {
    const id = Number(row.id);
    const link = (path, label) => `<a class="button secondary compact-button" href="${escapeHtml(apiPrefix + path)}">${escapeHtml(t(label))}</a>`;
    const related = [
      link(`/registrations?universe=${id}`, 'configuration.access.notice'),
      canManagePlayerEvents() ? link(`/seasons?universe=${id}&tab=events`, 'configuration.timed.open') : '',
      can('*') ? link('/universes?tab=merge', 'configuration.merge.title') : ''
    ];
    return `<div class="toolbar">${several ? link('/player-notices', 'configuration.universes.title') : ''}
      <a class="row-title" href="${universeAddress(id)}"><bdi>${escapeHtml(row.name)}</bdi> · #${id}</a>${universeState(row)}</div>`
      + universeNotices(row)
      + section(t('configuration.universes.announcement'), noticeTranslations(row.announcement), {
        text: t('configuration.universes.announce_text'),
        action: actButton('announce', id, t('configuration.universes.announce'), row.name)
      }) + `<div class="button-row">${related.join('')}</div>`;
  }

  function universeNotices(row) {
    if (row.mergedInto) return '';
    const rows = row.notices || [];
    const caption = t('configuration.notices.title');
    const modes = new Map(noticeModes());
    return section(`${caption} · ${formatNumber(rows.length)} / 20`, dataTable({ caption, rows, empty: t('configuration.notices.empty'), columns: [
      { label: t('configuration.when'), value: notice => formatDateTime(notice.createdAt * 1000) },
      { label: t('configuration.universes.notice'), html: notice => noticeTranslations(notice.text) },
      { label: t('configuration.notices.mode'), value: notice => modes.get(notice.mode) },
      { label: t('configuration.timed.audience'), html: notice => notice.playerIds.length
        ? `<details><summary>${escapeHtml(t('configuration.timed.ids'))} (${notice.playerIds.length})</summary><span class="long-text">${escapeHtml(notice.playerIds.join(', '))}</span></details>`
        : escapeHtml(t('configuration.timed.all')) },
      { label: t('configuration.actions'), html: notice => actButton('withdraw', `${row.id}:${notice.id}`, t('configuration.notices.withdraw'), `#${notice.id}`, 'danger') }
    ] }), {
      text: t(rows.length >= 20 ? 'configuration.notices.full' : 'configuration.notices.help'),
      action: rows.length >= 20 ? '' : actButton('publish', row.id, t('configuration.notices.publish'), row.name)
    });
  }

  function wireNoticeSearch(dialog, universe) {
    if (!can('user:read')) return;
    const ids = $('#edit-playerIds', dialog);
    ids.insertAdjacentHTML('beforebegin', `<div class="field"><label for="notice-search">${escapeHtml(t('people.search.name'))}</label>
      <input id="notice-search" type="search" autocomplete="off" maxlength="60">
      <div class="button-row"><button type="button" class="secondary" data-find-player>${escapeHtml(t('people.search'))}</button></div>
      <div role="status" class="button-row" data-players></div></div>`);
    const query = $('#notice-search', dialog);
    const results = $('[data-players]', dialog);
    const find = $('[data-find-player]', dialog);
    let version = 0;
    const reset = () => { version += 1; results.replaceChildren(); };
    query.addEventListener('input', reset);
    query.addEventListener('keydown', event => {
      if (event.key === 'Enter' && !event.isComposing) { event.preventDefault(); find.click(); }
    });
    find.addEventListener('click', async () => {
      reset();
      const ticket = version;
      const search = query.value.trim();
      if (!search) return query.focus();
      results.textContent = t('configuration.loading');
      const params = new URLSearchParams({ universeId: universe.id, search, bot: false, limit: 10 });
      try {
        const { players } = await staffApi('/api/admin/users?' + params, { headers: shardOf(universe) });
        if (ticket !== version || !dialog.isConnected) return;
        const matches = players.filter(row => Number(row.universeId) === Number(universe.id) && !row.isBot);
        results.textContent = matches.length ? '' : t('people.none');
        for (const { id, username } of matches) {
          const button = document.createElement('button');
          button.type = 'button';
          button.className = 'secondary compact-button';
          button.textContent = `+ ${username} · #${id}`;
          button.addEventListener('click', () => {
            const selected = ids.value.trim().split(/[,\s]+/).filter(Boolean);
            if (!selected.includes(String(id))) selected.push(String(id));
            if (!playerEventIds(selected.join(', '))) return fieldError(ids, t('configuration.timed.id_hint'));
            ids.value = selected.join(', ');
            fieldError(ids, '');
            ids.focus();
          });
          results.append(button);
        }
      } catch (error) {
        if (ticket === version) results.textContent = error.message;
      }
    });
  }

  function publishNotice(row) {
    return {
      title: t('configuration.notices.publish'), text: t('configuration.notices.help'),
      isNew: true, confirm: t('configuration.notices.publish'),
      fields: [
        { name: 'mode', type: 'choice', label: t('configuration.notices.mode'), options: noticeModes() },
        { name: 'audience', type: 'choice', label: t('configuration.timed.audience'),
          options: [['all', t('configuration.timed.all')], ['ids', t('configuration.timed.ids')]] },
        { name: 'playerIds', type: 'area', max: 1400, onlyIf: ['audience', 'ids'], label: t('configuration.timed.ids'),
          hint: t('configuration.timed.id_hint'), check: text => playerEventIds(text) ? '' : t('configuration.timed.id_hint') },
        { name: 'text', type: 'texts', label: t('configuration.universes.notice'), hint: t('configuration.universes.notice_hint') }
      ],
      values: { mode: 'feed' },
      wire: dialog => wireNoticeSearch(dialog, row),
      body: ({ text, mode, audience, playerIds }) => {
        const ids = audience === 'all' ? [] : audience === 'ids' ? playerEventIds(playerIds || '') : null;
        if (!ids) throw new Error(t('configuration.timed.id_hint'));
        return { change: 'publish', text, mode, playerIds: ids };
      }
    };
  }

  function multiplierLink(id) {
    return can('game:config') ? `<a class="button secondary compact-button" href="${escapeHtml(apiPrefix)}/settings?universe=${Number(id)}&amp;tab=gameplay&amp;setting=gameplay.multiplier_schedule">${escapeHtml(t('configuration.settings.multiplier_schedule'))}</a>` : '';
  }

  function universeDetails(row) {
    const back = `<div class="toolbar"><a data-universe-list href="${escapeHtml(apiPrefix)}/universes?tab=list">← ${escapeHtml(t('configuration.universes.title'))}</a></div>`;
    if (!row) return back + `<p class="callout" role="alert">${escapeHtml(t('configuration.settings.unavailable'))}</p>`;
    const { id, name, state, mergedInto } = row;
    const button = (action, label, tone) => actButton(action, id, t(label), name, tone);
    const tools = (...buttons) => mergedInto ? '' : `<div class="button-row">${buttons.join('')}</div>`;
    const message = (texts) => escapeHtml(texts?.[language] || texts?.['en-US'] || '');
    const description = section(t('configuration.description'),
      row.description ? `<p class="long-text" dir="auto">${escapeHtml(row.description)}</p>` : '',
      { text: t('configuration.universes.description_hint'),
        action: mergedInto ? '' : button('description', 'configuration.change') });
    const identity = section(name, facts([
      [t('configuration.universes.state'), universeState(row)],
      [t('configuration.universes.players'), escapeHtml(formatNumber(row.players))],
      ...(row.shardId ? [[t('configuration.universes.database'), escapeHtml(row.shardId)]] : [])
    ]) + (mergedInto ? `<p>${escapeHtml(t('configuration.universes.merged_into', { id: mergedInto }))}</p>` : tools(
      ...NEXT_STATES[state].map((next) => button(`state-${next}`, `configuration.universes.to.${next}`, next === 'closed' ? 'danger' : 'secondary')),
      `<a class="button secondary compact-button" href="${noticeAddress(id)}">${escapeHtml(t('configuration.notices.title'))}</a>`
    )) + [row.maintenanceNotice, row.announcement].map(message).filter(Boolean).map((text) => `<p class="callout long-text">${text}</p>`).join(''), {
      text: `#${id}`, action: mergedInto ? '' : button('rename', 'configuration.universes.rename')
    });
    const access = section(t('configuration.universes.access'), facts([
      [t('configuration.universes.registration'), escapeHtml(universeRegistration(row.registrationOpen))],
      ...accessFields().map((field) => [field.label, escapeHtml(showValue(field, row[field.name]))])
    ]) + tools(
      button('access', 'configuration.change'),
      button('registration', row.registrationOpen ? 'configuration.universes.close_registration' : 'configuration.universes.open_registration'),
      `<a class="button secondary compact-button" href="${escapeHtml(apiPrefix)}/registrations?universe=${Number(id)}">${escapeHtml(t('configuration.access.registrations'))}</a>`,
      button('issue-invitation', 'configuration.universes.issue')
    ) + (mergedInto ? '' : invitationList(row)));
    const settings = section(t('configuration.settings.title'), facts([
      [t('configuration.universes.speed'), escapeHtml(formatNumber(row.speed))],
      [t('configuration.universes.fleet_speed'), escapeHtml(fleetSpeed(row))],
      [t('configuration.universes.seed'), escapeHtml(String(row.seed))],
      [t('configuration.boosts.name'), escapeHtml(boostPolicyLabel(row.paidBoosts))]
    ]) + tools(
      ...(row.season ? [] : [button('speed', 'configuration.universes.change_speed'), button('seed', 'configuration.universes.change_seed')]),
      multiplierLink(id),
      !row.season && can('game:config') ? `<a class="button secondary compact-button" href="${escapeHtml(apiPrefix)}/settings?universe=${Number(id)}&amp;tab=gameplay">${escapeHtml(t('configuration.boosts.name'))}</a>` : '',
      can('game:config') ? `<a class="button secondary compact-button" href="${escapeHtml(apiPrefix)}/settings?universe=${Number(id)}">${escapeHtml(t('configuration.settings.title'))}</a>` : ''
    ));
    const events = !mergedInto && canManagePlayerEvents() ? section(t('configuration.timed.title'), `<a class="button secondary" href="${escapeHtml(apiPrefix)}/seasons?universe=${Number(id)}&amp;tab=events">${escapeHtml(t('configuration.timed.open'))}</a>`, { text: t('configuration.timed.help') }) : '';
    const hours = section(t('configuration.play_hours.title'),
      `<p class="long-text">${escapeHtml(displayPlayHours(row.playHours))}</p>` +
      (row.nextOpenAt ? `<p>${escapeHtml(t('configuration.play_hours.next', { date:formatDateTime(row.nextOpenAt * 1000) }))}</p>` : ''),
      { action:mergedInto ? '' : button('play-hours','configuration.change') });
    return back + identity + description + events + access + hours + settings + universeSeason(row, button);
  }

  // Keep the shared editor's comparison, confirmation, reason and command ID.
  // The earlier steps only validate local fields and never submit a command.
  function guideUniverseCreation(dialog, steps) {
    const form = $('[data-edit]', dialog);
    const review = $('[data-review]', dialog);
    const next = $('[type="submit"]', form);
    const last = steps.length - 1;
    let index = 0;
    const stepHeader = (number, title) => `<div aria-live="polite">
      <h3 tabindex="-1">${escapeHtml(title)}</h3>
      <progress max="${steps.length + 1}" value="${number}" aria-label="${escapeHtml(title)}"></progress>
      <span class="field-hint">${number} / ${steps.length + 1}</span></div>`;
    form.insertAdjacentHTML('afterbegin', '<div data-wizard-step></div>');
    review.insertAdjacentHTML('afterbegin', stepHeader(last + 2, t('configuration.review')));
    next.insertAdjacentHTML('beforebegin', `<button type="button" class="secondary" data-previous>${escapeHtml(t('configuration.back'))}</button>`);
    const previous = $('[data-previous]', form);
    const header = $('[data-wizard-step]', form);
    function showStep(number, focus = true) {
      index = number;
      const step = steps[index];
      header.dataset.wizardStep = String(number + 1);
      header.innerHTML = stepHeader(number + 1, step.title) + `<p class="field-hint">${escapeHtml(step.text)}</p>`;
      for (const group of steps) {
        for (const field of group.fields) {
          $(`#edit-${field.name}`, form).closest('.field, .field-group').hidden = group !== step;
        }
      }
      previous.hidden = index === 0;
      next.textContent = t(index === last ? 'configuration.review' : 'configuration.next');
      dialog.scrollTop = 0;
      if (focus) $('h3', header).focus();
    }
    previous.addEventListener('click', () => showStep(index - 1));
    $('[data-back]', review).addEventListener('click', () => showStep(last));
    form.addEventListener('submit', event => {
      if (index === last) return;
      event.preventDefault();
      event.stopImmediatePropagation();
      if (readFields(steps[index].fields, 'edit')) showStep(index + 1);
    }, true);
    showStep(0, false);
  }

  function universeCreation(shards, reload) {
    const several = shards.length > 1;
    const steps = [
      { title: t('configuration.universes.identity'), text: t('configuration.universes.name_length'), fields: [
        universeNameField(), universeDescriptionField(),
        ...(several ? [{ name: 'shardId', label: t('configuration.universes.database'), type: 'choice',
          hint: t('configuration.universes.database_hint'), options: shards.filter(shard => shard.takesUniverses)
            .map(shard => [shard.shardId, t('configuration.universes.database_option', { name: shard.shardId, count: shard.players })]) }] : [])
      ] },
      { title: t('configuration.settings.title'), text: t('configuration.universes.defaults'), fields: [
        { name: 'speed', label: t('configuration.universes.speed'), type: 'whole', min: 1, max: 1000,
          hint: t('configuration.universes.speed_hint') + ' ' + t('configuration.settings.range', { min: 1, max: 1000 }) },
        { name: 'seed', label: t('configuration.universes.seed'), type: 'whole', min: 0, max: Number.MAX_SAFE_INTEGER,
          optional: true, hint: t('configuration.universes.seed_hint') }
      ] },
      { title: t('configuration.universes.access'), text: t('configuration.universes.before_open'), fields: [
        { name: 'registrationOpen', label: t('configuration.universes.registration_field'), type: 'check' },
        playHoursField()
      ] }
    ];
    return {
      title: t('configuration.universes.create'), confirm: t('configuration.universes.create'),
      isNew: true, command: true, reload, fields: steps.flatMap(step => step.fields),
      values: { speed: 1, registrationOpen: false, ...(several ? { shardId: suggestedShard(shards) } : {}) },
      wire: dialog => { wirePlayHours(dialog); guideUniverseCreation(dialog, steps); },
      preview: () => `<p class="callout">${escapeHtml(t('configuration.universes.create_text'))}</p>`,
      request: ({ seed, shardId, description, ...values }) => ({ path: '/api/admin/universes',
        body: { ...values, ...(description ? { description } : {}), ...(seed === null ? {} : { seed }) }, ...(several ? { on: shardOf({ shardId }) } : {}) })
    };
  }

  function showUniverses(target, selected = null) {
    return loadPanel(target, readUniverses, (universes, seen, reload) => {
      const find = (id) => universes.find((universe) => String(universe.id) === id);
      target.innerHTML = selected === null ? universeDirectory(universes) : universeDetails(find(selected));
      const change = (id, options) => {
        const universe = find(id);
        return changeSomething({ seen, shard: shardOf(universe), command: true, reload, ...options, title: `${options.title}: ${universe.name}`, request: (values) => ({ path: `/api/admin/universes/${universe.id}`, method: 'PATCH', body: options.body(values) }) });
      };
      const now = (id) => async () => (await readUniverses()).find((universe) => String(universe.id) === id);
      const toState = (state) => (id) => {
        const universe = find(id);
        const stateRow = (from) => t(`configuration.universes.state.${from}`);
        const withText = state === 'maintenance' || state === 'closed';
        return change(id, {
          title: t(`configuration.universes.to.${state}`),
          text: t(`configuration.universes.to.${state}_text`),
          danger: state === 'closed',
          rows: [[t('configuration.universes.state'), stateRow(universe.state), stateRow(state)]],
          ...(withText ? {
            fields: [{ name: 'text', label: t('configuration.universes.notice'), type: 'texts', optional: true, hint: t('configuration.universes.notice_hint') }],
            values: { text: {} }
          } : {}),
          current: async () => ({ [t('configuration.universes.state')]: stateRow((await now(id)()).state), text: {} }),
          body: (values) => ({ change: 'state', state, text: values.text || {} })
        });
      };
      wireActions(target, {
        create: async () => {
          let shards;
          try { ({ shards } = await readPlaces()); }
          catch (error) { return notify({ tone: 'danger', text: error.message }); }
          if (!shards.some(shard => shard.takesUniverses)) return notify({ tone: 'warn', text: t('configuration.universes.no_server') });
          const created = await changeSomething(universeCreation(shards, reload));
          if (!created?.createdUniverseId || !target.isConnected) return;
          const id = created.createdUniverseId;
          target.insertAdjacentHTML('afterbegin', `<section class="panel" data-created tabindex="-1">
            <h2>${escapeHtml(created.name)} · #${Number(id)}</h2>
            <p>${escapeHtml(t('configuration.universes.create_text'))}</p>
            <div class="button-row"><a class="button" href="${universeAddress(id)}">${escapeHtml(t('configuration.universes.access'))}</a>
            ${multiplierLink(id)}
            <a class="button secondary" href="${escapeHtml(apiPrefix)}/registrations?universe=${Number(id)}">${escapeHtml(t('configuration.access.registrations'))}</a></div>
          </section>`);
          $('[data-created]', target).focus();
        },
        description: (id) => change(id, {
          title: t('configuration.description'), fields: [universeDescriptionField()],
          values: { description: find(id).description || '' }, current: now(id),
          body: ({ description }) => ({ change: 'description', description: description || '' })
        }),
        rename: (id) => change(id, {
          title: t('configuration.universes.rename'), fields: [universeNameField()],
          values: { name: find(id).name }, current: now(id),
          body: ({ name }) => ({ change: 'rename', name })
        }),
        'state-online': toState('online'),
        'state-maintenance': toState('maintenance'),
        'state-closed': toState('closed'),
        speed: (id) => {
          const fields = [
            { name: 'speed', label: t('configuration.universes.speed'), type: 'whole', min: 1, max: 1000, hint: t('configuration.universes.speed_hint') },
            { name: 'fleetSpeedMultiplierMilli', label: t('configuration.universes.fleet_speed'), type: 'units', digits: 3, trim: true, min: 1, hint: t('configuration.universes.fleet_speed_hint') }
          ];
          const pick = ({ speed, fleetSpeedMultiplierMilli }) => ({ speed, fleetSpeedMultiplierMilli });
          return change(id, { title: t('configuration.universes.change_speed'), text: t('configuration.universes.speed_text'), fields, values: pick(find(id)), current: async () => pick(await now(id)()), body: (values) => ({ change: 'speed', ...values }) });
        },
        registration: (id) => {
          const name = t('configuration.universes.registration');
          const word = (open) => t(open ? 'configuration.universes.registration_open' : 'configuration.universes.registration_closed');
          const open = !find(id).registrationOpen;
          return change(id, { title: name, rows: [[name, word(!open), word(open)]], current: async () => ({ [name]: word((await now(id)()).registrationOpen) }), body: () => ({ change: 'registration', open }) });
        },
        season: (id) => publishSeason(find(id), change),
        'play-hours': (id) => {
          const row = find(id);
          if (!row || row.mergedInto) return;
          return change(id, {
            title:t('configuration.play_hours.title'), fields:[playHoursField()], wire:wirePlayHours,
            values:{playHours:row.playHours || null}, current:now(id),
            body: ({ playHours }) => ({ change:'play_hours', playHours })
          });
        },
        access: (id) => change(id, {
          title: t('configuration.universes.access'), text: t('configuration.universes.access_text'),
          fields: accessFields().map(field => field.name === 'launchAt' && find(id).season ? { ...field, fixed: true } : field), values: find(id), current: now(id),
          body: (values) => ({ change: 'access', ...values })
        }),
        'issue-invitation': async (id) => {
          const issued = await change(id, {
            title: t('configuration.universes.issue'), isNew: true,
            fields: [
              { name: 'expiresAt', type: 'time', label: t('configuration.mcp.expires'),
                check: (value) => value * 1000 <= Date.now() ? t('configuration.universes.future') : '' },
              { name: 'maxUses', type: 'whole', min: 1, max: 10000, label: t('configuration.universes.limit') }
            ],
            values: { expiresAt: Math.floor(Date.now() / 60000) * 60 + 7 * 86400, maxUses: 1 },
            body: (values) => ({ change: 'issueInvitation', ...values })
          });
          if (issued?.token) revealInvitation(find(id), issued);
        },
        'revoke-invitation': (key) => {
          const [id, invite] = key.split(':');
          return change(id, {
            title: t('configuration.mcp.revoke'), danger: true,
            rows: [[`#${invite}`, t('configuration.mcp.usable'), t('configuration.mcp.revoked')]],
            body: () => ({ change: 'revokeInvitation', id: Number(invite) })
          });
        },
        seed: (id) => change(id, {
          title: t('configuration.universes.change_seed'), text: t('configuration.universes.seed_text'),
          fields: [{ name: 'seed', label: t('configuration.universes.seed'), type: 'whole', min: 0, max: Number.MAX_SAFE_INTEGER }],
          values: { seed: find(id).seed }, current: async () => ({ seed: (await now(id)()).seed }),
          body: ({ seed }) => ({ change: 'seed', seed })
        })
      });
    });
  }

  // A merge has its own checks: the plan has a number, and the server refuses
  // to start it once the universes have changed.

  const RUNNING_PHASES = new Set(['done', 'cancelled']);
  const mergeRunning = (progress) => progress && !RUNNING_PHASES.has(progress.phase);
  /** `null` for a universe that was never part of a merge. */
  async function mergeOf(id) {
    try { return await staffApi(`/api/universe/${id}/merge`); }
    catch (error) {
      if (error.status === 404) return null;
      throw error;
    }
  }

  function showMerge(target) {
    return loadPanel(target, async () => {
      const universes = await readUniverses();
      const merges = [];
      for (const universe of universes) {
        const merge = await mergeOf(universe.id);
        if (merge && !merges.some(({ progress }) => progress.mergeId === merge.progress.mergeId)) merges.push(merge);
      }
      return { universes, merges };
    }, ({ universes, merges }, seen, reload) => {
      const nameOf = (id) => universes.find((universe) => universe.id === id)?.name || `#${id}`;
      const possible = universes.filter((universe) => universe.state !== 'closed' && !universe.mergedInto);
      const running = merges.filter(({ progress }) => mergeRunning(progress));
      const several = new Set(universes.map(({ shardId }) => shardId)).size > 1;
      const options = (hint) => `<option value="">${escapeHtml(hint)}</option>${possible.map((universe) => `<option value="${universe.id}">${escapeHtml(several ? `${universe.name} (${universe.shardId})` : universe.name)}</option>`).join('')}`;
      target.innerHTML = `${merges.map(({ progress }) => mergeProgress(progress, nameOf)).join('')}
        ${running.length ? '' : section(t('configuration.merge.plan'), possible.length < 2 ? emptyState(t('configuration.merge.one_universe')) : `<form class="stacked-form" method="post" novalidate data-plan>
          <div class="field-grid"><div class="field"><label for="merge-source">${escapeHtml(t('configuration.merge.source'))}</label><select id="merge-source" name="source" required aria-describedby="merge-source-error">${options(t('configuration.merge.choose'))}</select><p class="field-error" id="merge-source-error" hidden></p></div>
          <div class="field"><label for="merge-target">${escapeHtml(t('configuration.merge.target'))}</label><select id="merge-target" name="target" required aria-describedby="merge-target-error">${options(t('configuration.merge.choose'))}</select><p class="field-error" id="merge-target-error" hidden></p></div></div>
          <div><button type="submit">${escapeHtml(t('configuration.merge.check'))}</button></div><p class="form-feedback" role="status"></p></form><div data-planned aria-live="polite"></div>`, { text: t('configuration.merge.text') })}`;
      const form = $('[data-plan]', target);
      form?.addEventListener('submit', (event) => {
        event.preventDefault();
        if (!validateForm(form)) return;
        const { source, target: into } = form.elements;
        if (source.value === into.value) return fieldError(into, t('configuration.merge.same'));
        const [from, to] = [source, into].map(({ value }) => possible.find(({ id }) => String(id) === value));
        if (from.shardId !== to.shardId) {
          $('[data-planned]', target).innerHTML = `<div class="callout"><p>${escapeHtml(t('configuration.merge.apart', { source: from.name, sourceShard: from.shardId, target: to.name, targetShard: to.shardId }))}</p><p><a href="${escapeHtml(`${apiPrefix}/shards?${new URLSearchParams({ move: from.id, to: to.shardId })}`)}">${escapeHtml(t('configuration.merge.move_first', { source: from.name }))}</a></p></div>`;
          return;
        }
        submitForm(form, t('configuration.merge.checking'), () => showMergePlan($('[data-planned]', target), Number(source.value), Number(into.value), reload));
      });
      const progressOf = (id) => merges.find(({ progress }) => String(progress.mergeId) === id).progress;
      wireActions(target, {
        refresh: () => reload(),
        cancel: async (id) => {
          const progress = progressOf(id);
          if (!await confirmAction({ title: t('configuration.merge.cancel'), text: t('configuration.merge.cancel_text'), confirm: t('configuration.merge.cancel'), danger: true })) return;
          try {
            await staffApi(`/api/universe/${progress.sourceUniverseId}/merge`, { method: 'DELETE' });
            notify({ tone: 'good', text: t('configuration.merge.cancelled') });
          } catch (error) { notify({ tone: 'danger', text: error.message }); }
          await reload();
        },
        start: (id) => {
          const progress = progressOf(id);
          return showMergePlan($(`[data-start="${id}"]`, target), progress.sourceUniverseId, progress.targetUniverseId, reload, true);
        }
      });
    });
  }

  const seconds = (unix) => formatDateTime(unix * 1000);
  const share = (done, total) => t('configuration.merge.of', { done, total });

  function mergeProgress(progress, nameOf) {
    const landing = progress.landing;
    const step = (label, done, total) => `<div><dt>${escapeHtml(label)}</dt><dd>${escapeHtml(share(done, total))}<progress max="${Math.max(1, total)}" value="${total ? done : 0}" aria-label="${escapeHtml(label)}"></progress></dd></div>`;
    const tone = { done: 'good', cancelled: '' }[progress.phase] ?? 'warn';
    return section(t('configuration.merge.of_two', { source: nameOf(progress.sourceUniverseId), target: nameOf(progress.targetUniverseId) }), `
      <p>${statusChip(wordFor('configuration.merge.phase', progress.phase), tone)}</p>
      ${landing && mergeRunning(progress) ? `<p>${escapeHtml(landing.isOver ? t('configuration.merge.landing_over') : t('configuration.merge.landing_until', { time: seconds(landing.until) }))} ${escapeHtml(t(landing.startsAutomatically ? 'configuration.merge.starts_itself' : 'configuration.merge.starts_by_staff'))}</p>${landing.underWay ? underWay(landing.underWay) : ''}` : ''}
      <dl class="figures">${step(t('configuration.merge.planets'), progress.planets.settled, progress.planets.total)}${step(t('configuration.merge.rows'), progress.rows.moved, progress.rows.total)}${step(t('configuration.merge.notices'), progress.notices.sent, progress.notices.total)}
      <div><dt>${escapeHtml(t('configuration.merge.requested'))}</dt><dd>${escapeHtml(seconds(progress.requestedAtUnix))}</dd></div>${progress.completedAtUnix ? `<div><dt>${escapeHtml(t('configuration.merge.completed'))}</dt><dd>${escapeHtml(seconds(progress.completedAtUnix))}</dd></div>` : ''}${progress.cancelledAtUnix ? `<div><dt>${escapeHtml(t('configuration.merge.cancelled_at'))}</dt><dd>${escapeHtml(seconds(progress.cancelledAtUnix))}</dd></div>` : ''}</dl>
      ${progress.lastError ? `<p class="callout">${escapeHtml(t('configuration.merge.last_error', { count: progress.failures || 0, error: progress.lastError }))}</p>` : ''}
      ${progress.cancelReason ? `<p>${escapeHtml(progress.cancelReason)}</p>` : ''}
      ${mergeRunning(progress) ? `<div class="button-row">${landing?.isOver && !landing.startsAutomatically ? actButton('start', progress.mergeId, t('configuration.merge.start')) : ''}${progress.canCancel ? actButton('cancel', progress.mergeId, t('configuration.merge.cancel'), '', 'danger') : ''}</div><div data-start="${progress.mergeId}"></div>` : ''}`, {
      action: mergeRunning(progress) ? `<button type="button" class="secondary compact-button" data-act="refresh">${icon('refresh')}${escapeHtml(t('configuration.refresh'))}</button>` : ''
    });
  }

  const underWay = (found) => `<h3>${escapeHtml(t('configuration.merge.under_way'))}</h3>${facts([
    [t('configuration.merge.fleets'), escapeHtml(formatNumber(found.fleets))],
    [t('configuration.merge.stuck_fleets'), `${escapeHtml(formatNumber(found.stuckFleets))}${found.stuckFleets ? ` ${statusChip(t('configuration.merge.needs_staff'), 'danger')}` : ''}`],
    [t('configuration.merge.missiles'), escapeHtml(formatNumber(found.missiles))],
    [t('configuration.merge.joint_attacks'), escapeHtml(formatNumber(found.jointAttacks))],
    [t('configuration.merge.listings'), escapeHtml(formatNumber(found.listings))],
    [t('configuration.merge.last_home'), escapeHtml(found.lastHomeAt ? seconds(found.lastHomeAt) : '–')]
  ])}`;

  /** Checks a merge without changing anything, then offers to announce or run it. */
  async function showMergePlan(target, source, into, reload, isAnnounced = false) {
    let announced = null;
    let answer;
    if (!isAnnounced) {
      try { announced = await staffApi(`/api/universe/${source}/merge/announcement`, { method: 'POST', body: jsonBody({ targetUniverseId: into, dryRun: true }) }); }
      catch (error) {
        // A gateway without announcements knows the plan only.
        if (error.status !== 404 || error.code === 'not_found') throw error;
      }
    }
    try { answer = announced || await staffApi(`/api/universe/${source}/merge`, { method: 'PATCH', body: jsonBody({ targetUniverseId: into, dryRun: true }) }); }
    catch (error) { target.innerHTML = ''; throw error; }
    const { plan } = answer;
    const place = ({ galaxy, system, position }) => `${galaxy}:${system}:${position}`;
    target.innerHTML = `<h3>${escapeHtml(t('configuration.merge.of_two', { source: plan.source.name, target: plan.target.name }))}</h3>
      ${plan.blockers.length ? `<ul class="attention">${plan.blockers.map((blocker) => `<li>${statusChip(blocker.count ? formatNumber(blocker.count) : '!', 'danger')}<span>${escapeHtml(blockerText(blocker))}</span></li>`).join('')}</ul>` : `<p class="all-clear">${icon('check')}<span>${escapeHtml(t('configuration.merge.can_run'))}</span></p>`}
      ${facts([
        [t('configuration.merge.players'), escapeHtml(formatNumber(plan.moving.players))],
        [t('configuration.merge.planets'), escapeHtml(formatNumber(plan.moving.planets))],
        [t('configuration.merge.moons'), escapeHtml(formatNumber(plan.moving.moons))],
        [t('configuration.merge.speed'), escapeHtml(t('configuration.merge.from_to', { from: plan.speed.from, to: plan.speed.to }))],
        [t('configuration.universes.fleet_speed'), escapeHtml(t('configuration.merge.from_to', { from: plan.fleetSpeedMultiplier.from, to: plan.fleetSpeedMultiplier.to }))],
        [t('configuration.merge.sessions'), escapeHtml(formatNumber(plan.sessionsEnding))]
      ])}
      ${plan.relocatedPlanets.length ? dataTable({ caption: t('configuration.merge.relocated'), rows: plan.relocatedPlanets, empty: '', columns: [
        { label: t('configuration.merge.planet'), value: (planet) => planet.name },
        { label: t('configuration.merge.owner'), value: (planet) => planet.owner },
        { label: t('configuration.merge.from'), value: (planet) => place(planet.from) },
        { label: t('configuration.merge.to'), value: (planet) => place(planet.to) }
      ] }) : ''}
      ${plan.renamedAlliances.length ? dataTable({ caption: t('configuration.merge.renamed'), rows: plan.renamedAlliances, empty: '', columns: [
        { label: t('configuration.merge.from'), value: (alliance) => `[${alliance.oldTag}] ${alliance.oldName}` },
        { label: t('configuration.merge.to'), value: (alliance) => `[${alliance.newTag}] ${alliance.newName}` }
      ] }) : ''}
      ${announced?.underWay ? underWay(announced.underWay) : ''}
      ${announced && announced.landingHours && plan.canRun ? `<form class="stacked-form" method="post" novalidate data-announce><h3>${escapeHtml(t('configuration.merge.announce'))}</h3><p>${escapeHtml(t('configuration.merge.announce_text'))}</p>
        ${fieldHtml({ name: 'landingHours', label: t('configuration.merge.landing_hours'), type: 'whole', min: announced.landingHours.min, max: announced.landingHours.max, hint: t('configuration.merge.landing_hint', { min: announced.landingHours.min, max: announced.landingHours.max }) }, announced.landingHours.default, 'announce')}
        ${fieldHtml({ name: 'startAutomatically', label: t('configuration.merge.automatic'), type: 'check', hint: t('configuration.merge.automatic_hint') }, true, 'announce')}
        ${fieldHtml({ name: 'text', label: t('configuration.universes.notice'), type: 'texts', optional: true }, {}, 'announce')}
        <div><button type="submit">${escapeHtml(t('configuration.merge.announce'))}</button></div><p class="form-feedback" role="status"></p></form>` : ''}
      ${plan.canRun && !announced ? `<div class="button-row"><button type="button" class="danger" data-run>${escapeHtml(t('configuration.merge.start'))}</button></div>` : ''}`;
    const run = $('[data-run]', target);
    run?.addEventListener('click', () => withButtonLock(run, async () => {
      if (!await confirmAction({ title: t('configuration.merge.start'), text: t('configuration.merge.start_text', { source: plan.source.name, target: plan.target.name }), confirm: t('configuration.merge.start'), danger: true })) return;
      try {
        await staffApi(`/api/universe/${source}/merge`, { method: 'PATCH', body: jsonBody({ targetUniverseId: into, dryRun: false, planId: plan.planId }) });
        notify({ tone: 'good', text: t('configuration.merge.started') });
      } catch (error) {
        notify({ tone: 'danger', text: error.message });
        if (error.code === 'merge_plan_changed') return showMergePlan(target, source, into, reload, isAnnounced);
      }
      await reload();
    }));
    const form = $('[data-announce]', target);
    form?.addEventListener('submit', (event) => {
      event.preventDefault();
      const fields = [{ name: 'landingHours', type: 'whole' }, { name: 'startAutomatically', type: 'check' }, { name: 'text', type: 'texts', optional: true }];
      const values = readFields(fields, 'announce');
      if (!values) return;
      submitForm(form, t('admin.saving'), async () => {
        if (!await confirmAction({ title: t('configuration.merge.announce'), text: t('configuration.merge.announce_confirm', { source: plan.source.name, target: plan.target.name, count: values.landingHours }), confirm: t('configuration.merge.announce'), danger: true })) return;
        await staffApi(`/api/universe/${source}/merge/announcement`, { method: 'POST', body: jsonBody({ targetUniverseId: into, dryRun: false, ...values }) });
        notify({ tone: 'good', text: t('configuration.merge.announced') });
        await reload();
      });
    });
  }

  const blockerText = ({ code, message, count }) => {
    const key = `configuration.merge.blocker.${code}`;
    return Object.prototype.hasOwnProperty.call(texts, key) ? t(key, { count }) : message;
  };

  function showStuckFleets(target) {
    return loadPanel(target, () => staffApi('/api/admin/fleets/stuck'), ({ fleets }, seen, reload) => {
      const about = (fleet) => t('configuration.stuck.fleet', { id: String(fleet.fleetId) });
      target.innerHTML = section(t('configuration.stuck.title'), dataTable({
        caption: t('configuration.stuck.caption'),
        rows: fleets,
        empty: t('configuration.stuck.none'),
        columns: [
          { label: t('configuration.stuck.fleet_column'), value: (fleet) => `#${fleet.fleetId}` },
          { label: t('configuration.stuck.owner'), value: (fleet) => fleet.userId ? `#${fleet.userId}` : '–' },
          { label: t('configuration.stuck.mission'), value: (fleet) => pretty(fleet.missionType) },
          { label: t('configuration.stuck.tries'), number: true, value: (fleet) => formatNumber(fleet.failedAttempts) },
          { label: t('configuration.stuck.due'), value: (fleet) => fleet.dueAtUnix ? seconds(fleet.dueAtUnix) : '–' },
          { label: t('configuration.stuck.next'), value: (fleet) => fleet.nextAttemptAtUnix ? seconds(fleet.nextAttemptAtUnix) : '–' },
          { label: t('configuration.actions'), html: (fleet) => actions(
            actButton('retry', fleet.fleetId, t('configuration.stuck.retry'), about(fleet)),
            actButton('send-home', fleet.fleetId, t('configuration.stuck.home'), about(fleet))
          ) }
        ]
      }), { text: t('configuration.stuck.text') });
      const act = (name, title) => (id) => changeSomething({
        shard: shardOf(fleets.find((fleet) => String(fleet.fleetId) === id)),
        title, text: t(`configuration.stuck.${name}_text`), command: true, reload, seen, confirm: title,
        rows: [[t('configuration.stuck.fleet', { id }), t('configuration.stuck.waiting'), title]],
        request: () => ({ path: `/api/admin/fleets/${id}/${name}` })
      }, t('configuration.stuck.done'));
      wireActions(target, { retry: act('retry', t('configuration.stuck.retry')), 'send-home': act('send-home', t('configuration.stuck.home')) });
    });
  }

  // --- Bots -----------------------------------------------------------------------

  const PERSONALITIES = ['aggressive', 'defensive', 'trader', 'explorer', 'miner', 'balanced'];
  const personalityOptions = () => PERSONALITIES.map((name) => [name, t(`configuration.bots.personality.${name}`)]);
  const botDefaults = {
    colonize: true, attack: true, expedition: true, defend: true, spy: true, recycle: true, trade: true,
    alliance_create: false, alliance_join: false, daily: false, badges: true, avatar: true,
    shop: false, daily_shop_budget: 0
  };
  function botPayload(values) {
    const body = { ...values }, capabilities = {};
    for (const key of Object.keys(botDefaults)) {
      if (body[key] != null) capabilities[key] = body[key];
      delete body[key];
    }
    if (Object.keys(capabilities).length) body.capabilities = capabilities;
    return body;
  }
  const botFields = () => [
    { name: 'showBadge', label: t('configuration.bots.badge'), type: 'check' },
    { name: 'difficulty', label: t('configuration.bots.difficulty'), type: 'whole', min: 1, max: 10, hint: t('configuration.bots.difficulty_hint') },
    { name: 'activeFromHour', label: t('configuration.bots.from_hour'), type: 'whole', min: 0, max: 23, hint: t('configuration.bots.from_hour_hint') },
    { name: 'activeHours', label: t('configuration.bots.hours'), type: 'whole', min: 1, max: 24 },
    { name: 'actionsPerHour', label: t('configuration.bots.pace'), type: 'whole', min: 1, max: 30, hint: t('configuration.bots.pace_hint') },
    ...Object.keys(botDefaults).map(name => ({
      name, label: t(`configuration.bots.allow_${name}`),
      ...(name === 'daily_shop_budget' ? { type: 'whole', min: 0, max: 1000000, hint: t('configuration.bots.allow_shop_hint') }
        : { type: 'check', hint: name === 'attack' ? t('configuration.bots.allow_hint')
          : name === 'avatar' ? t('configuration.bots.profile_hint') : undefined })
    }))
  ];
  const BOT_TONES = { active: 'good', paused: 'warn', removing: 'danger', removed: '' };

  const botNames = text => text.split(/[\n,]+/).map(s => s.trim()).filter(Boolean);
  // Match reserved_player_name and automatic_handles on the server. Keep
  // typed names intact while rerolling only our previous suggestions.
  function reservedBotName(name) {
    const digits = { 0: 'o', 1: 'i', 3: 'e', 4: 'a', 5: 's', 6: 'g', 7: 't', 8: 'b' };
    const tag = /^(gm|sgm|mod|smod|adm|sysop|go|sgo)$/;
    for (const decode of [true, false]) {
      const keyOf = text => text.toLowerCase().replace(/\d/g, n => decode && digits[n] || '')
        .replace(/[^a-z]/g, '').replace(/l/g, 'i').replace(/(.)\1+/g, '$1').replace(/rn/g, 'm');
      const key = keyOf(name);
      if (tag.test(key) || key === 'rot' && name.length > 3 ||
        /admin|staf|suport|system|moderator|moderador|moderateur|gamemaster|gameoperator|spieimeister|universus|oficiai|oficiei|soporte|assistenzatecnica|heipdesk/.test(key) ||
        name.split('_').some(part => tag.test(keyOf(part)))) return true;
    }
    return false;
  }

  function generateBotNames(previous, count, suggested, excluded = []) {
    const taken = new Set([...excluded, ...previous.map(name => name.toLowerCase())]);
    const next = new Set();
    const pick = pool => pool[Math.floor(Math.random() * pool.length)];
    function draw() {
      for (let attempt = 0; attempt < 20; attempt++) {
        const draw = Math.floor(Math.random() * 100);
        let name;
        if (draw < 10) name = pick(botHandles.jokes);
        else if (draw < 22) name = pick(botHandles.nicknames);
        else if (draw < 45) name = pick(botHandles.handles);
        else {
          const prefix = pick(botHandles.prefixes);
          const tail = pick(botHandles.tails);
          name = prefix === tail ? tail : draw < 52 ? prefix + '_' + tail :
            draw < 62 ? prefix + tail[0].toUpperCase() + tail.slice(1) : prefix + tail;
        }
        if (botNamesValid([name], 1) && !taken.has(name.toLowerCase())) return name;
      }
      return botHandles.handles.find(name => !taken.has(name.toLowerCase()) && botNamesValid([name], 1));
    }
    const result = Array.from({ length: Math.min(count, 50) }, (_, index) => {
      if (previous[index] && !suggested.has(previous[index])) return previous[index];
      const name = draw();
      taken.add(name.toLowerCase());
      next.add(name);
      return name;
    });
    return { result, suggested: next };
  }

  function botNamesValid(names, count) {
    return names.length <= count && new Set(names.map(s => s.toLowerCase())).size === names.length &&
      names.every(s => /^[a-zA-Z][a-zA-Z0-9_]{2,15}$/.test(s) && !reservedBotName(s));
  }

  function completeBotNames(names, count) {
    if (names.length >= Math.min(count, 50)) return names;
    return generateBotNames(names, count, new Set()).result;
  }

  function planBots(dialog) {
    const form = $('[data-edit]', dialog);
    const input = (name) => form.elements.namedItem(name);
    const settings = ['difficulty', 'activeFromHour', 'activeHours', 'actionsPerHour'];
    const presets = {
      casual: { difficulty: 2, rate: 3, min: 5, max: 9 },
      regular: { difficulty: 5, rate: 6, min: 10, max: 14 },
      veteran: { difficulty: 9, rate: 12, min: 15, max: 19 }
    };
    const rollWindow = profile => {
      const current = input('activeFromHour').valueAsNumber;
      const duration = input('activeHours').valueAsNumber;
      const pick = candidates => candidates[Math.floor(Math.random() * candidates.length)];
      const hours = pick(Array.from({ length: profile.max - profile.min + 1 }, (_, i) => profile.min + i)
        .filter(n => n !== duration));
      // Both endpoints change, including when a window crosses midnight.
      const start = pick(Array.from({ length: 24 }, (_, i) => i)
        .filter(n => n !== current && (n + hours) % 24 !== (current + duration) % 24));
      input('activeFromHour').value = start;
      input('activeHours').value = hours;
    };
    const label = key => escapeHtml(t(`configuration.bots.${key}`));
    const choices = (values, attr) => values.map(value =>
      `<button class="secondary" type="button" data-${attr}="${value}">${attr === 'preset' ? label(value) : value}</button>`).join('');
    form.classList.add('bot-plan');
    form.insertAdjacentHTML('afterbegin', `<div class="bot-choices" role="group" aria-label="${label('presets')}">${choices(Object.keys(presets), 'preset')}</div>`);
    input('count')?.insertAdjacentHTML('afterend', `<div class="bot-choices" role="group" aria-label="${label('count')}">${choices([1, 5, 10, 25, 50], 'size')}</div>`);
    const anchor = input('actionsPerHour').closest?.('.field');
    (anchor || $('.form-feedback', form)).insertAdjacentHTML(anchor ? 'afterend' : 'beforebegin', `<div class="bot-window">
      <div class="bot-choices"><button type="button" class="secondary" data-roll-window>${botDie}${escapeHtml(t('configuration.bots.roll_window'))}</button></div>
      ${input('count') ? `<div class="bot-choices"><button type="button" class="secondary" data-distribute>${label('spread')}</button></div><p class="field-hint">${label('spread_hint')}</p>` : ''}
      ${botTimeline()}
    </div>`);
    const draw = wireBotTimeline(form);
    const renderNames = wireBotNames(form);
    const names = $('[data-bot-pairs]', form);
    if (names) $('.bot-window', form).insertAdjacentHTML('beforeend', `<details><summary>${label('preview')}</summary><ol data-bot-preview></ol></details>`);
    const render = () => {
      const count = input('count')?.valueAsNumber ?? 1;
      const values = settings.map(key => input(key).valueAsNumber);
      const [difficulty, start, hours, rate] = values;
      const valid = [...form.querySelectorAll('input[type=number]')].every(el => el.validity.valid);
      const step = input('staggerHours')?.valueAsNumber ?? 0;
      const starts = Array.from({ length: valid ? Math.min(50, count) : 0 }, (_, i) => (start + i * step) % 24);
      if (names) {
        const list = renderNames(count);
        $('[data-bot-preview]', form).replaceChildren(...starts.map((from, i) => {
          const item = document.createElement('li');
          const window = botPeriod(from, hours);
          item.textContent = (list[i] || t('configuration.bots.auto_name')) + (input('showBadge').checked ? ' [BOT]  ' : '  ') + window;
          return item;
        }));
      }
      $$('[data-preset]', form).forEach(button => {
        const profile = presets[button.dataset.preset];
        button.setAttribute('aria-pressed', String(profile.difficulty === difficulty && profile.rate === rate &&
          hours >= profile.min && hours <= profile.max));
      });
      $$('[data-size]', form).forEach(button => button.setAttribute('aria-pressed', String(count === Number(button.dataset.size))));
      draw(starts, hours);
      const spread = form.querySelector?.('[data-distribute]');
      if (spread) spread.disabled = !Number.isInteger(count) || count < 2 || count > 50;
      $('.bot-summary', form).textContent = valid
        ? (step && count > 1 && hours < 24 ? t('configuration.bots.varied') + ' · ' : '') + botPeriod(start, hours) + ' · ' +
          t('configuration.bots.daily', { total: formatNumber(count * hours * rate) }) : '–';
    };
    form.addEventListener('click', event => {
      const { preset, size } = event.target.dataset;
      if (size) input('count').value = size;
      else if (preset) {
        const profile = presets[preset];
        input('difficulty').value = profile.difficulty;
        input('actionsPerHour').value = profile.rate;
        rollWindow(profile);
      } else if (event.target.closest('[data-distribute]')) {
        input('staggerHours').value = botStagger(input('count').valueAsNumber);
        if (input('activeHours').valueAsNumber === 24) input('activeHours').value = 8;
      } else if (event.target.closest('[data-roll-window]')) {
        const level = input('difficulty').valueAsNumber;
        rollWindow(level <= 3 ? presets.casual : level >= 8 ? presets.veteran : presets.regular);
      } else return;
      form.dispatchEvent(new Event('input'));
    });
    form.addEventListener('input', render);
    render();
  }


  function botTimeline() {
    const label = key => escapeHtml(t('configuration.bots.' + key));
    return `<div class="bot-summary" role="status"></div>
      <p class="field-hint" id="bot-clock-help">${label('drag')}</p>
      <div class="bot-clock" role="slider" tabindex="0" aria-label="${label('from_hour')}" aria-describedby="bot-clock-help"
        aria-valuemin="0" aria-valuemax="23" aria-valuenow="0">${'<i aria-hidden="true"></i>'.repeat(24)}</div>
      <div class="bot-ticks" aria-hidden="true"><span>00</span><span>06</span><span>12</span><span>18</span><span>24</span></div>`;
  }

  function botPeriod(start, hours) {
    const hour = n => String(n % 24).padStart(2, '0') + ':00';
    return (hours === 24 ? '00:00 – 24:00' : hour(start) + ' – ' + hour(start + hours)) + ' UTC';
  }

  // Creation accepts a constant integer stagger. Try every permitted interval
  // and prefer a spread with the smallest sum of squared circular gaps.
  function botStagger(count) {
    if (count < 2) return 0;
    let best = 1, cost = Infinity;
    for (let step = 1; step <= 23; step++) {
      const starts = Array.from({ length: count }, (_, i) => i * step % 24).sort((a,b) => a - b);
      const score = starts.reduce((total, from, i) => total + ((starts[i + 1] ?? 24) - from) ** 2, 0);
      if (score < cost) { best = step; cost = score; }
    }
    return best;
  }

  function wireBotTimeline(form) {
    const track = form.querySelector?.('.bot-clock');
    if (!track) return () => {};
    const start = form.elements.namedItem('activeFromHour'), duration = form.elements.namedItem('activeHours');
    const change = (hour, hours) => {
      start.value = (24 + hour) % 24;
      duration.value = Math.max(1, Math.min(24, hours));
      form.dispatchEvent(new Event('input'));
    };
    const position = event => {
      const box = track.getBoundingClientRect();
      return Math.max(0, Math.min(23, Math.floor(24 * (event.clientX - box.left) / box.width)));
    };
    let drag;
    const move = event => {
      if (drag?.id === event.pointerId) change(drag.from, 1 + (position(event) - drag.from + 24) % 24);
    };
    track.addEventListener('pointerdown', event => {
      if (event.button !== 0 || drag) return;
      track.focus({ preventScroll: true });
      track.setPointerCapture(event.pointerId);
      drag = { id: event.pointerId, from: position(event), before: [start.value, duration.value] };
      move(event);
    });
    track.addEventListener('pointermove', move);
    track.addEventListener('pointerup', event => {
      if (drag?.id !== event.pointerId) return;
      move(event);
      drag = null;
    });
    const cancel = event => {
      if (drag?.id !== event.pointerId) return;
      [start.value, duration.value] = drag.before;
      drag = null;
      form.dispatchEvent(new Event('input'));
    };
    track.addEventListener('pointercancel', cancel);
    track.addEventListener('lostpointercapture', cancel);
    track.addEventListener('keydown', event => {
      if (event.altKey || event.ctrlKey || event.metaKey || drag) return;
      const delta = { ArrowRight: 1, ArrowUp: 1, ArrowLeft: -1, ArrowDown: -1 }[event.key];
      if (!delta && !['Home','End'].includes(event.key)) return;
      event.preventDefault();
      const from = start.valueAsNumber || 0, hours = duration.valueAsNumber || 1;
      const next = value => delta ? value + delta : event.key === 'Home' ? 0 : 23;
      if (event.shiftKey) change(from, next(hours - 1) + 1);
      else change(next(from), hours);
    });
    return (starts, hours) => {
      const first = starts[0] ?? 0;
      track.setAttribute('aria-valuenow', first);
      track.setAttribute('aria-valuetext', starts.length ? botPeriod(first, hours) : '–');
      Array.from(track.children).forEach((bar, hour) => {
        const active = from => (hour - from + 24) % 24 < hours;
        bar.classList.toggle('on', starts.length > 0 && active(first));
        bar.classList.toggle('also', starts.some(active));
      });
    };
  }

  const botNameText = key => t('configuration.bots.' + key);
  const botAuto = () => botNameText('auto_name');
  const botWorldKey = world => 'planet_' + world.id;
  const botPlainName = bot => bot.username.replace(/ \[BOT\]$/, '');
  const validBotWorld = name => Array.from(name).length <= 32 && !/\p{Cc}/u.test(name);
  const validBotUser = name => !name || (/^[a-zA-Z0-9_-]{3,32}$/.test(name) && !reservedBotName(name));

  function botPairProblem(rows) {
    const names = rows.map(row => row.username).filter(Boolean);
    if (!names.every(validBotUser) || new Set(names.map(s => s.toLowerCase())).size !== names.length) return botNameText('names_error');
    return rows.some(row => !validBotWorld(row.planetName)) ? botNameText('world_error') : '';
  }
  function botCreation({ names, ...settings }) {
    return { ...settings, exactUsernames: true, usernames: names.map(row => row.username), planetNames: names.map(row => row.planetName) };
  }

  function botEditNames(bot) {
    return { username: botPlainName(bot), ...Object.fromEntries((bot.worlds || []).map(world => [botWorldKey(world), world.name])) };
  }
  function botNameFields(bot) {
    const optional = { optional: true, none: botAuto(), placeholder: botAuto() };
    return [
      { ...optional, name: 'username', label: botNameText('username'), max: 32, hint: botNameText('edit_hint'),
        check: value => value === botPlainName(bot) || validBotUser(value) ? '' : botNameText('names_error') },
      ...(bot.worlds || []).map(world => ({ ...optional, name: botWorldKey(world), max: 64,
        label: botNameText('world') + ' [' + [world.galaxy, world.system, world.position].join(':') + ']',
        check: value => validBotWorld(value) ? '' : botNameText('world_error') }))
    ];
  }
  function botConfiguration(values, bot) {
    const { username, ...settings } = values;
    if ((username ?? '') !== botPlainName(bot)) settings.username = username ?? '';
    const changed = [];
    for (const world of bot.worlds || []) {
      const field = botWorldKey(world);
      if (Object.hasOwn(settings, field) && (settings[field] ?? '') !== world.name) changed.push({ id: world.id, name: settings[field] ?? '' });
      delete settings[field];
    }
    if (changed.length) settings.planetNames = changed;
    return settings;
  }

  const botDie = '<svg width="20" height="20" viewBox="0 0 24 24" aria-hidden="true" fill="currentColor"><rect x="2" y="2" width="20" height="20" rx="4" fill="none" stroke="currentColor" stroke-width="2"/><circle cx="7" cy="7" r="1.7"/><circle cx="7" cy="17" r="1.7"/><circle cx="12" cy="12" r="1.7"/><circle cx="17" cy="7" r="1.7"/><circle cx="17" cy="17" r="1.7"/></svg>';
  function botRollButton(id, label) {
    const title = escapeHtml(botNameText('randomize') + ' · ' + label);
    return `<button type="button" class="secondary" data-bot-roll="${id}" title="${title}" aria-label="${title}">${botDie}</button>`;
  }
  function botPair(index) {
    const field = (kind, max) => {
      const id = 'bot-' + kind + '-' + index;
      const label = botNameText(kind) + ' ' + (index + 1);
      return `<div class="field"><label for="${id}">${escapeHtml(label)}</label><div class="bot-name-entry">
        <input id="${id}" data-bot-name="${kind}" autocomplete="off" spellcheck="false" maxlength="${max}" placeholder="${escapeHtml(botAuto())}">
        ${botRollButton(id, label)}</div></div>`;
    };
    return `<div class="bot-pair">${field('username', 32)}${field('homeworld', 64)}</div>`;
  }
  FIELD_TYPES.botPairs = {
    group: true,
    input: () => `<div class="bot-choices"><button type="button" class="secondary" data-fill-names>${escapeHtml(botNameText('fill_names'))}</button>
      <button type="button" class="secondary" data-generate-names>${botDie}<span></span></button></div>
      <p class="field-hint">${escapeHtml(botNameText('generate_hint'))}</p><div data-bot-pairs></div>`,
    read: (_, node) => $$('.bot-pair:not([hidden])', node).map(row => ({
      username: $('[data-bot-name="username"]', row).value.trim(),
      planetName: $('[data-bot-name="homeworld"]', row).value.trim()
    })),
    problem: (_, node, rows) => botPairProblem(rows),
    show: (_, rows) => rows.map(({ username, planetName }, i) => (i + 1) + '. ' + (username || botAuto()) + ' / ' + (planetName || botAuto())).join(' · ')
  };
  function randomBotWorld(excluded) {
    const stems = 'vega orion vesta aster nova luna lyra mira nora cobalt sol elara ember ardent helios iris terra cassini zephyr opal'.split(' ');
    const suffixes = 'prime reach haven vale bay point rise arc minor'.split(' ');
    const cap = name => name[0].toUpperCase() + name.slice(1);
    const pool = stems.flatMap(stem => suffixes.map(suffix => cap(stem) + ' ' + cap(suffix))).filter(name => !excluded.has(name.toLowerCase()));
    return pool[Math.floor(Math.random() * pool.length)];
  }
  function botRoll(fields, shouldChange) {
    const excluded = new Set(fields.map(field => field.value.trim().toLowerCase()));
    for (const field of fields) {
      if (!shouldChange(field)) continue;
      const name = field.dataset.botName === 'username'
        ? generateBotNames([], 1, new Set(), excluded).result[0] : randomBotWorld(excluded);
      if (!name) continue;
      field.value = name;
      field.dataset.suggestion = name;
      excluded.add(name.toLowerCase());
    }
  }

  function wireBotNames(form) {
    const pairs = $('[data-bot-pairs]', form);
    const username = form.elements.namedItem('username');
    if (!pairs && !username) return () => [];
    if (username) {
      for (const field of $$('input[name="username"], input[name^="planet_"]', form)) {
        const label = field.labels[0].textContent;
        const wrap = document.createElement('div');
        wrap.className = 'bot-name-entry';
        field.before(wrap);
        wrap.append(field);
        field.dataset.botName = field === username ? 'username' : 'world';
        wrap.insertAdjacentHTML('beforeend', botRollButton(field.id, label));
      }
      username.closest('.field').insertAdjacentHTML('beforebegin', `<div class="bot-choices"><button type="button" class="secondary" data-roll-all>${botDie}${escapeHtml(botNameText('roll_all'))}</button></div>`);
    }
    const fields = () => $$('[data-bot-name]', form).filter(field => !field.closest('.bot-pair[hidden]'));
    form.addEventListener('input', event => { if (event.target.matches?.('[data-bot-name]')) delete event.target.dataset.suggestion; });
    form.addEventListener('click', event => {
      const button = event.target.closest('[data-bot-roll], [data-roll-all], [data-fill-names], [data-generate-names]');
      if (!button) return;
      const specific = button.dataset.botRoll;
      botRoll(fields(), field => specific ? field.id === specific : button.hasAttribute('data-roll-all') || !field.value.trim()
        || button.hasAttribute('data-generate-names') && field.dataset.suggestion === field.value);
      form.dispatchEvent(new Event('input'));
    });
    return count => {
      if (!pairs) return [username.value.trim()];
      const amount = Number.isInteger(count) && count > 0 && count <= 50 ? count : 0;
      while (pairs.children.length < amount) pairs.insertAdjacentHTML('beforeend', botPair(pairs.children.length));
      Array.from(pairs.children).forEach((row, i) => { row.hidden = i >= amount; });
      const visible = fields();
      const empty = visible.some(field => !field.value.trim());
      const reroll = visible.some(field => field.dataset.suggestion === field.value);
      const generate = $('[data-generate-names]', form);
      $('span', generate).textContent = botNameText(reroll ? 'reroll_names' : 'generate_names');
      generate.disabled = !empty && !reroll;
      $('[data-fill-names]', form).disabled = !empty;
      return visible.filter(field => field.dataset.botName === 'username').map(field => field.value.trim());
    };
  }

  // Account ids are local to a shard. Keep the same identity for selection and row actions.
  const botKey = bot => bot.shardId == null ? String(bot.id) : `${bot.shardId}:${bot.id}`;
  const manageableBot = bot => ['active', 'paused'].includes(bot.state);
  const batchLabel = (name, args) => t('configuration.bots.batch.' + name, args);
  const botPaths = {
    create: 'M12 5v14M5 12h14',
    inspect: 'M2 12Q12 -3 22 12Q12 27 2 12ZM15 12a3 3 0 1 1-6 0a3 3 0 1 1 6 0',
    turns: 'M3 11a9 9 0 1 1 2 7M3 5v6h6M12 7v5l4 2',
    edit: 'M3 7h4m4 0h10M3 17h10m4 0h4M7 5h4v4H7zM13 15h4v4h-4z',
    pause: 'M8 5v14m8-14v14',
    resume: 'M7 4v16l13-8z',
    remove: 'M4 6h16M9 6V3h6v3M6 6l1 15h10l1-15M10 10v7m4-7v7'
  };
  function botAction(act, id, label, about, tone = '') {
    const name = label + ' · ' + about;
    return `<button type="button" class="bot-action ${tone}" data-act="${act}" data-id="${escapeHtml(id)}" aria-label="${escapeHtml(name)}"${tipText(name)}>
      <svg viewBox="0 0 24 24" aria-hidden="true" focusable="false" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round"><path d="${botPaths[act]}"/></svg></button>`;
  }
  function botIdentity(bot) {
    const name = `<span dir="auto">${escapeHtml(bot.username)}</span>`;
    const params = new URLSearchParams({ id: bot.id });
    if (bot.shardId != null) params.set('shard', bot.shardId);
    const link = can('user:read') ? `<a class="bot-player" href="${escapeHtml(`${apiPrefix}/players?${params}`)}"${tipText(t('people.list') + ' · ' + bot.username)}>${name}</a>` : name;
    return `${link}<span class="row-note">${escapeHtml(t('configuration.bots.universe'))} #${escapeHtml(bot.universeId)}</span>`;
  }

  // The API pages by universe and state. These refinements apply only to
  // the current page, never fetching every bot on every shard.
  function botMatches(bot, filter) {
    if (filter.personality && filter.personality !== bot.personality) return false;
    if (filter.failures && !bot.failures) return false;
    if (filter.hour && (Number(filter.hour) - bot.activeFromHour + 24) % 24 >= bot.activeHours) return false;
    const term = filter.term.trim().toLowerCase();
    if (/^#\d+$/.test(term)) return String(bot.id) === term.slice(1);
    return !term || bot.username.toLowerCase().includes(term) || !!bot.worlds?.some(world =>
      world.name.toLowerCase().includes(term) || `${world.galaxy}:${world.system}:${world.position}` === term);
  }

  function botSelection(list, found, selected, filter) {
    const all = $('[data-bot-page]', list);
    const inputs = $$('[data-bot-index]', list);
    let boxes = inputs;
    const refresh = () => {
      for (const box of boxes) box.checked = selected.has(botKey(found[box.dataset.botIndex]));
      all.disabled = boxes.length === 0;
      all.checked = !all.disabled && boxes.every(box => box.checked);
      all.indeterminate = !all.checked && boxes.some(box => box.checked);
      const picked = [...selected.values()];
      $('[data-bot-count]', list).textContent = batchLabel('count', { count: formatNumber(picked.length) });
      $('[data-bot-tools]', list).hidden = !picked.length;
      $('[data-act="batch-pause"]', list).disabled = !picked.some(bot => bot.state === 'active');
      $('[data-act="batch-resume"]', list).disabled = !picked.some(bot => bot.state === 'paused');
    };
    const mark = (box, checked) => {
      const bot = found[box.dataset.botIndex];
      if (checked) selected.set(botKey(bot), bot);
      else selected.delete(botKey(bot));
    };
    if (filter) {
      const rows = $$('tbody tr', list);
      const fields = $$('[data-sift]', list);
      const draw = () => {
        const matches = found.map(bot => botMatches(bot, filter));
        rows.forEach((row, i) => { row.hidden = !matches[i]; });
        boxes = inputs.filter(box => matches[box.dataset.botIndex]);
        $('[data-matches]', list).textContent = t('configuration.bots.matches', {
          count: formatNumber(matches.filter(Boolean).length), total: formatNumber(found.length)
        });
        refresh();
      };
      for (const field of fields) {
        field.addEventListener(field.type === 'search' ? 'input' : 'change', () => {
          filter[field.dataset.sift] = field.type === 'checkbox' ? field.checked : field.value;
          draw();
        });
      }
      $('[data-reset-sift]', list).addEventListener('click', () => {
        for (const field of fields) {
          if (field.type === 'checkbox') field.checked = filter[field.dataset.sift] = false;
          else field.value = filter[field.dataset.sift] = '';
        }
        draw();
        fields[0].focus();
      });
      draw();
    } else refresh();
    for (const box of inputs) box.addEventListener('change', () => { mark(box, box.checked); refresh(); });
    all.addEventListener('change', () => { boxes.forEach(box => mark(box, all.checked)); refresh(); });
    return () => { selected.clear(); refresh(); all.focus(); };
  }

  // A PATCH per reviewed bot can space starts exactly to the nearest hour.
  async function distributeBots(title, bots) {
    const starts = from => bots.map((_, i) => (from + Math.floor(i * 24 / bots.length)) % 24);
    const fields = botFields().filter(field => ['activeFromHour','activeHours'].includes(field.name));
    const values = await askFields({
      title, text: batchLabel('schedule_hint') + ' ' + t('configuration.bots.spread_hint'), fields, confirm: t('configuration.review'),
      values: { activeFromHour: bots[0].activeFromHour, activeHours: bots[0].activeHours === 24 ? 8 : bots[0].activeHours },
      wire: dialog => {
        const form = $('form', dialog);
        $('.form-feedback', form).insertAdjacentHTML('beforebegin', `<div class="bot-window">${botTimeline()}</div>`);
        const draw = wireBotTimeline(form);
        const update = () => {
          const from = form.elements.activeFromHour, hours = form.elements.activeHours;
          const schedule = from.validity.valid && hours.validity.valid ? starts(from.valueAsNumber) : [];
          draw(schedule, hours.valueAsNumber);
          $('.bot-summary', form).textContent = schedule.length ? botPeriod(schedule[0], hours.valueAsNumber) : '–';
        };
        form.addEventListener('input', update);
        update();
      }
    });
    if (!values) return;
    const schedule = starts(values.activeFromHour);
    const changesFor = index => ({ activeFromHour: schedule[index], activeHours: values.activeHours });
    return { title, bots, action: 'edit', changesFor,
      describe: (bot, i) => [botPeriod(bot.activeFromHour, bot.activeHours), botPeriod(schedule[i], values.activeHours)] };
  }

  // Only the fields explicitly entered are sent. In particular false and midnight are choices.
  async function botBatchPlan(action, selected) {
    const title = batchLabel(action);
    if (!['edit', 'schedule', 'pause', 'resume'].includes(action)) return;
    const bots = [...selected.values()].filter(bot => manageableBot(bot) &&
      (['edit', 'schedule'].includes(action) || bot.state === (action === 'pause' ? 'active' : 'paused')));
    if (!bots.length) return;
    if (action === 'schedule') return can('bot:config') ? distributeBots(title, bots) : undefined;
    if (action !== 'edit') {
      const state = action === 'pause' ? 'paused' : 'active';
      return { title, bots, action, changes: {}, describe: bot => [
        t('configuration.bots.state.' + bot.state), t('configuration.bots.state.' + state)
      ] };
    }
    if (!can('bot:config')) return;
    const fields = [{ name: 'personality', label: t('configuration.bots.personality'), type: 'choice', options: personalityOptions() },
      ...botFields()].map(field => ({ ...field, optional: true, none: batchLabel('keep'),
        ...(field.type === 'check' ? { type: 'choice', options: [[true, t('configuration.on')], [false, t('configuration.off')]] } : {}) }));
    const values = await askFields({ title, text: batchLabel('hint'), fields, values: {}, confirm: t('configuration.review'),
      check: values => Object.values(values).some(value => value != null) ? '' : t('configuration.unchanged') });
    if (!values) return;
    const included = fields.filter(field => values[field.name] != null);
    const changes = Object.fromEntries(included.map(({ name }) => [name, values[name]]));
    const describe = row => included.map(field => `${field.label}: ${showValue(field, row.capabilities?.[field.name] ?? row[field.name])}`).join(', ');
    return { title, bots, action, changes, describe: bot => [describe(bot), describe(changes)] };
  }

  async function submitBotBatch(plan, reason, selected, progress) {
    const failures = [];
    for (const [index, bot] of plan.bots.entries()) {
      progress(index + 1);
      const shard = shardOf(bot);
      const changes = plan.changesFor?.(index) ?? plan.changes;
      try {
        // Each write can advance its shard revision. Check the reviewed values again before using a new one.
        const revision = await readRevision(shard);
        const { bots: [now] } = await staffApi(`/api/admin/bots?limit=1&after=${bot.id - 1}`, { headers: shard });
        if (!now || now.id !== bot.id || now.universeId !== bot.universeId || now.state !== bot.state ||
            now.username !== bot.username || Object.keys(changes).some(key => (now.capabilities?.[key] ?? now[key]) !== (bot.capabilities?.[key] ?? bot[key]))) {
          throw new Error(t('configuration.conflict.title'));
        }
        const editing = plan.action === 'edit';
        const result = await staffApi(`/api/admin/bots/${bot.id}${editing ? '' : '/' + plan.action}`, {
          method: editing ? 'PATCH' : 'POST',
          headers: { ...shard, 'X-Universus-Seen-Revision': revision },
          body: jsonBody({ ...botPayload(changes), reason, commandId: crypto.randomUUID() })
        });
        if (result.waiting) throw new Error(t('shell.grant_waiting'));
        selected.delete(botKey(bot));
      } catch (error) {
        failures.push({ bot, message: error.message });
        // Cancelling a proof must stop the batch, without prompting again for every remaining bot.
        if (error.status === 401 || error.code === 'step_up_required' || error.message === t('admin.step_up.cancelled')) {
          for (const remaining of plan.bots.slice(index + 1)) failures.push({ bot: remaining, message: error.message });
          break;
        }
      }
    }
    return failures;
  }

  async function manageBots(action, selected, reload) {
    const plan = await botBatchPlan(action, selected);
    if (!plan) return;
    const { title, bots, describe } = plan;
    const identify = bot => `${bot.username} (#${bot.id}, ${t('configuration.bots.universe')} #${bot.universeId})`;
    const dialog = document.createElement('dialog');
    dialog.className = 'editor';
    dialog.setAttribute('aria-labelledby', 'batch-title');
    const review = comparison(t('configuration.compare.caption'),
      [t('configuration.name'), t('configuration.compare.old'), t('configuration.compare.new')],
      bots.map((bot, i) => [identify(bot), ...describe(bot, i)]));
    dialog.innerHTML = `<h2 id="batch-title">${escapeHtml(title)}</h2><p>${escapeHtml(batchLabel('review', { count: bots.length, total: selected.size }))}</p>
      <form class="stacked-form" method="post" novalidate>${review}${reasonField('batch-reason')}<p class="form-feedback" role="status"></p>
        <div class="dialog-actions"><button type="button" class="secondary" data-close>${escapeHtml(t('shell.cancel'))}</button>
        <button type="submit">${escapeHtml(title)}</button></div></form>`;
    const form = $('form', dialog);
    let running = false;
    dialog.addEventListener('cancel', event => { if (running) event.preventDefault(); });
    dialog.addEventListener('click', event => { if (running && event.target === dialog) event.stopImmediatePropagation(); });
    dialog.addEventListener('close', () => dialog.remove(), { once: true });
    form.addEventListener('submit', event => {
      event.preventDefault();
      if (running || !validateForm(form)) return;
      running = true;
      $('[data-close]', form).disabled = true;
      form.elements.reason.readOnly = true;
      submitForm(form, t('admin.saving'), async () => {
        try {
          const failures = await submitBotBatch(plan, form.elements.reason.value.trim(), selected,
            count => feedback(form, `${t('admin.saving')} ${count}/${bots.length}`));
          const result = batchLabel('result', { count: bots.length - failures.length, total: bots.length });
          dialog.close();
          showDetails(title, `<p>${escapeHtml(result)}</p><ul class="entries">${failures.map(({ bot, message }) =>
            `<li><strong>${escapeHtml(identify(bot))}</strong> ${escapeHtml(message)}</li>`).join('')}</ul>`);
          await reload();
        } finally {
          running = false;
          $('[data-close]', form).disabled = false;
          form.elements.reason.readOnly = false;
        }
      });
    });
    document.body.append(dialog);
    openDialog(dialog);
  }

  registerView('bots', (root) => {
    root.innerHTML = '<div data-overview></div><div data-list></div>';
    const filter = { universeId: '', state: '' };
    const sift = { term: '', personality: '', hour: '', failures: false };
    const selected = new Map();
    const list = $('[data-list]', root);
    const both = () => {
      const snapshot = { revision: readRevision() };
      return Promise.all([overview(snapshot), bots(snapshot)]);
    };
    const summary = (snapshot = {}) => snapshot.overview ??= staffApi('/api/admin/bots/overview');
    const overview = snapshot => loadPanel($('[data-overview]', root), summary, ({ enabled, universes }, seen) => {
      const target = $('[data-overview]', root);
      const nameOf = (id) => universes.find((universe) => String(universe.universeId) === id).name;
      target.innerHTML = section(t('configuration.bots.universes'), `${enabled ? '' : `<p class="callout">${escapeHtml(t('configuration.bots.off'))}</p>`}${dataTable({
        caption: t('configuration.bots.universes_caption'),
        rows: universes,
        empty: t('configuration.bots.no_universe'),
        columns: [
          { label: t('configuration.bots.universe'), html: (one) => `${escapeHtml(one.name)}${one.enabled === false ? ` ${statusChip(t('configuration.off'), 'warn')}` : ''}${one.paused ? ` ${statusChip(t('configuration.bots.state.paused'), 'warn')}` : ''}` },
          { label: t('configuration.bots.state.active'), number: true, value: (one) => formatNumber(one.active) },
          { label: t('configuration.bots.state.paused'), number: true, value: (one) => formatNumber(one.pausedBots) },
          { label: t('configuration.bots.state.removing'), number: true, value: (one) => formatNumber(one.removing) },
          { label: t('configuration.bots.failing'), number: true, value: (one) => formatNumber(one.failing) },
          { label: t('configuration.bots.late'), number: true, value: (one) => formatNumber(one.late) },
          { label: t('configuration.bots.turns'), number: true, value: (one) => formatNumber(one.turnsLastHour) },
          { label: t('configuration.actions'), html: (one) => actions(
            can('universe:generate_bots') && botAction('create', one.universeId, t('configuration.bots.create'), one.name),
            botAction(one.paused ? 'resume' : 'pause', one.universeId, t(one.paused ? 'configuration.bots.resume' : 'configuration.bots.pause'), one.name),
            one.active + one.pausedBots > 0 && botAction('remove', one.universeId, t('configuration.bots.remove_all'), one.name, 'danger')
          ) }
        ]
      })}`, { text: t('configuration.bots.text') });
      const place = (id) => universeOf({ universeId: id });
      const pause = (paused) => (id) => changeSomething({
        shard: place(id), title: t(paused ? 'configuration.bots.pause' : 'configuration.bots.resume'), command: true, reload: both, seen,
        rows: [[nameOf(id), t(paused ? 'configuration.bots.state.active' : 'configuration.bots.state.paused'), t(paused ? 'configuration.bots.state.paused' : 'configuration.bots.state.active')]],
        request: () => ({ path: '/api/admin/bots/pause', body: { universeId: Number(id), paused } })
      });
      wireActions(target, {
        create: (id) => changeSomething({
          shard: place(id), title: `${t('configuration.bots.create')}: ${nameOf(id)}`, isNew: true, command: true, reload: both, confirm: t('configuration.bots.create'),
          fields: [
            { name: 'count', label: t('configuration.bots.count'), type: 'whole', min: 1, max: 50 },
            { name: 'personality', label: t('configuration.bots.personality'), type: 'choice', options: personalityOptions(), optional: true, none: t('configuration.bots.mixed') },
            ...botFields(),
            { name: 'staggerHours', label: t('configuration.bots.stagger'), type: 'whole', min: 0, max: 23, hint: t('configuration.bots.stagger_hint') },
            { name: 'names', label: t('configuration.bots.names'), type: 'botPairs', hint: t('configuration.bots.names_hint') }
          ],
          wire: planBots,
          values: { ...botDefaults, count: 5, showBadge: true, names: [], staggerHours: 0, personality: null, difficulty: 5, activeFromHour: 0, activeHours: 24, actionsPerHour: 6 },
          wrong: ({ code }) => ['username', 'usernames', 'username_taken', 'planet_names'].includes(code) ? 'names' : code,
          request: (values) => ({ path: '/api/admin/bots', body: { universeId: Number(id), ...botPayload(botCreation(values)) } })
        }, t('configuration.bots.created')),
        pause: pause(true),
        resume: pause(false),
        remove: (id) => changeSomething({
          shard: place(id), title: `${t('configuration.bots.remove_all')}: ${nameOf(id)}`, text: t('configuration.bots.remove_text'), command: true, reload: both, danger: true, confirm: t('configuration.bots.remove_all'),
          rows: [[nameOf(id), t('configuration.bots.playing'), t('configuration.bots.state.removing')]],
          request: () => ({ path: '/api/admin/bots/remove', body: { universeId: Number(id) } })
        }, t('configuration.bots.removing'))
      });
    }, {}, snapshot);
    const bots = snapshot => {
      const query = new URLSearchParams();
      if (filter.universeId) query.set('universeId', filter.universeId);
      if (filter.state) query.set('state', filter.state);
      let number = 0;
      let page = null;
      const readRows = async () => {
        if (page) return page(number);
        const { shards } = await readPlaces();
        // Bots of universes that somebody may not see are left out of a page,
        // so only the answer of each shard says whether there are more.
        page = shardPages({
          size: 50,
          names: shards.length > 1 ? shards.map(({ shardId }) => shardId) : [undefined],
          load: async ({ from, limit, headers }) => {
            query.set('limit', limit);
            if (from) query.set('after', from); else query.delete('after');
            const answer = await staffApi(`/api/admin/bots?${query}`, { headers });
            return { rows: answer.bots, next: answer.nextAfter ?? null };
          }
        });
        return page(number);
      };
      const read = async shared => {
        // A retry must not race a page still advancing its shard cursors or
        // reuse a page from an earlier revision after the overview failed.
        const [rows, info] = await Promise.allSettled([readRows(), summary(shared)]);
        if (rows.status === 'rejected' || info.status === 'rejected') {
          page = null;
          throw rows.status === 'rejected' ? rows.reason : info.reason;
        }
        const { universes, enabled } = info.value;
        return { ...rows.value, universes, enabled };
      };
      const show = shared => loadPanel(list, read, ({ rows: found, more, universes, enabled }, seen) => {
        const pausedWorlds = new Set(universes.filter(one => one.paused).map(one => one.universeId));
        const paused = bot => enabled === false || pausedWorlds.has(bot.universeId);
        const reload = () => bots();
        const indexes = new Map();
        const byKey = new Map();
        for (const [index, bot] of found.entries()) {
          const key = botKey(bot);
          indexes.set(bot, index);
          byKey.set(key, bot);
          if (!manageableBot(bot)) selected.delete(key);
          else if (selected.has(key)) selected.set(key, bot);
        }
        const controls = `<div class="toolbar"><label><input type="checkbox" data-bot-page> ${escapeHtml(batchLabel('page'))}</label>
          <span role="status" data-bot-count></span><div data-bot-tools hidden>${actions(
            actButton('batch-pause', '', batchLabel('pause')), actButton('batch-resume', '', batchLabel('resume')),
            can('bot:config') && actButton('batch-edit', '', batchLabel('edit')),
            can('bot:config') && actButton('batch-schedule', '', batchLabel('schedule')), actButton('batch-clear', '', batchLabel('clear'))
          )}</div></div>`;
        const select = (name, label, options) => `<label for="bots-${name}">${escapeHtml(label)}<select id="bots-${name}" data-filter="${name}"><option value="">${escapeHtml(t('configuration.all'))}</option>${options.map(([value, text]) => `<option value="${escapeHtml(value)}"${String(value) === filter[name] ? ' selected' : ''}>${escapeHtml(text)}</option>`).join('')}</select></label>`;
        const pageFilter = (key, label, options) => `<label>${escapeHtml(t('configuration.bots.' + label))}
          <select data-sift="${key}"><option value="">${escapeHtml(t('configuration.all'))}</option>
          ${options.map(([value, name]) => `<option value="${value}"${sift[key] === String(value) ? ' selected' : ''}>${escapeHtml(name)}</option>`).join('')}</select></label>`;
        const refinements = `<div class="bot-refine" role="group" aria-label="${escapeHtml(t('configuration.bots.refine'))}">
          <label>${escapeHtml(t('configuration.bots.refine'))}<input type="search" data-sift="term" autocomplete="off" maxlength="64" placeholder="${escapeHtml(t('configuration.bots.find'))}" value="${escapeHtml(sift.term)}"></label>
          ${pageFilter('personality', 'personality', personalityOptions())}
          ${pageFilter('hour', 'at_hour', Array.from({ length: 24 }, (_, hour) => [hour, String(hour).padStart(2, '0') + ':00']))}
          <label><input type="checkbox" data-sift="failures"${sift.failures ? ' checked' : ''}> ${escapeHtml(t('configuration.bots.errors_only'))}</label>
          <button type="button" class="secondary compact-button" data-reset-sift>${escapeHtml(t('configuration.bots.reset_page'))}</button>
          <span role="status" data-matches></span>
        </div>`;
        list.innerHTML = section(t('configuration.bots.list'), `<div class="toolbar">${select('universeId', t('configuration.bots.universe'), universes.map((one) => [one.universeId, one.name]))}${select('state', t('configuration.bots.state'), Object.keys(BOT_TONES).map((state) => [state, t(`configuration.bots.state.${state}`)]))}${actButton('refresh-bots', '', t('configuration.refresh'))}</div>${refinements}${controls}${dataTable({
          caption: t('configuration.bots.list_caption'),
          rows: found,
          empty: t('configuration.bots.none'),
          columns: [
            { label: t('configuration.name'), html: (bot) => `${manageableBot(bot) ? `<input type="checkbox" data-bot-index="${indexes.get(bot)}" aria-label="${escapeHtml(batchLabel('select', { name: bot.username }))}"> ` : ''}${botIdentity(bot)}` },
            { label: t('configuration.bots.state'), html: (bot) => statusChip(t(`configuration.bots.state.${bot.state}`), BOT_TONES[bot.state]) + `<small class="row-note">${escapeHtml(botPeriod(bot.activeFromHour, bot.activeHours))}</small>` },
            { label: t('configuration.bots.personality'), value: (bot) => t(`configuration.bots.personality.${bot.personality}`) },
            { label: t('configuration.bots.difficulty'), number: true, value: (bot) => formatNumber(bot.difficulty) },
            { label: t('configuration.bots.score'), number: true, value: (bot) => formatNumber(bot.score) },
            { label: t('configuration.bots.last'), value: (bot) => bot.lastTurnAt ? seconds(bot.lastTurnAt) : '–' },
            { label: t('configuration.bots.next'), value: (bot) => bot.state !== 'active' ? '–' : paused(bot) ? t('configuration.bots.state.paused') : seconds(bot.nextTurnAt) },
            { label: t('configuration.bots.failures'), html: (bot) => bot.failures ? `${statusChip(formatNumber(bot.failures), 'danger')} ${escapeHtml(bot.lastError || '')}` : '–' },
            { label: t('configuration.actions'), html: (bot) => actions(
              bot.canViewGame && botAction('inspect', indexes.get(bot) + 1, t('admin.view_bot'), bot.username),
              botAction('turns', botKey(bot), t('configuration.bots.what'), bot.username),
              can('bot:config') && ['active', 'paused'].includes(bot.state) && botAction('edit', botKey(bot), t('configuration.change'), bot.username),
              bot.state === 'active' && botAction('pause', botKey(bot), t('configuration.bots.pause_one'), bot.username),
              bot.state === 'paused' && botAction('resume', botKey(bot), t('configuration.bots.resume_one'), bot.username),
              ['active', 'paused'].includes(bot.state) && botAction('remove', botKey(bot), t('configuration.bots.remove'), bot.username, 'danger')
            ) }
          ]
        })}${pageButtons(number, more)}`);
        $$('[data-filter]', list).forEach((input) => input.addEventListener('change', () => { filter[input.dataset.filter] = input.value; bots(); }));
        const clearSelection = botSelection(list, found, selected, sift);
        const find = id => byKey.get(id);
        wireActions(list, {
          'refresh-bots': both,
          'batch-clear': clearSelection,
          'batch-pause': () => manageBots('pause', selected, both),
          'batch-resume': () => manageBots('resume', selected, both),
          'batch-edit': () => manageBots('edit', selected, both),
          'batch-schedule': () => manageBots('schedule', selected, both),
          first: () => bots(),
          next: () => { number += 1; return show(); },
          inspect: (index) => {
            const bot = found[Number(index) - 1];
            if (bot?.canViewGame) return openPlayerView(bot);
          },
          ...botRowActions(find, seen, reload, both)
        });
      }, {}, shared);
      return show(snapshot);
    };
    finish(root);
    return both();
  });

  function botRowActions(find, seen, reload, both = reload) {
    const pick = (bot) => ({ ...botDefaults, ...bot.capabilities, ...botEditNames(bot), showBadge: bot.showBadge !== false, personality: bot.personality, difficulty: bot.difficulty, activeFromHour: bot.activeFromHour, activeHours: bot.activeHours, actionsPerHour: bot.actionsPerHour });
    const stateChange = (action, title, to, extra = {}) => (id) => changeSomething({
      title: `${title}: ${find(id).username}`, command: true, seen, shard: botHeaders(find(id)), reload: both, confirm: title,
      rows: [[t('configuration.bots.state'), t(`configuration.bots.state.${find(id).state}`), t(`configuration.bots.state.${to}`)]],
      request: () => ({ path: `/api/admin/bots/${find(id).id}/${action}` }), ...extra
    });
    return {
      turns: (id) => showBotTurns(find(id)),
      edit: (id) => {
        let bot = find(id);
        return changeSomething({
          title: `${t('configuration.change')}: ${bot.username}`, command: true, seen, reload, shard: botHeaders(bot),
          fields: [{ name: 'personality', label: t('configuration.bots.personality'), type: 'choice', options: personalityOptions() }, ...botFields(), ...botNameFields(bot)],
          wire: planBots, values: pick(bot),
          wrong: ({ code }) => code === 'username_taken' || code === 'usernames' ? 'username' : code,
          request: (values) => ({ path: `/api/admin/bots/${bot.id}`, method: 'PATCH', body: botPayload(botConfiguration(values, bot)) }),
          current: async () => {
            const { bots: now } = await staffApi(`/api/admin/bots?limit=1&after=${bot.id - 1}`, { headers: botHeaders(bot) });
            if (now[0]?.id !== bot.id || now[0].universeId !== bot.universeId || !manageableBot(now[0]) || (bot.worlds || []).some(world => !now[0].worlds?.some(item => item.id === world.id))) {
              throw new Error(t('shell.error.not_found'));
            }
            bot = { ...now[0], shardId: bot.shardId };
            return pick(bot);
          }
        });
      },
      pause: stateChange('pause', t('configuration.bots.pause_one'), 'paused'),
      resume: stateChange('resume', t('configuration.bots.resume_one'), 'active'),
      remove: stateChange('remove', t('configuration.bots.remove'), 'removing', { danger: true, text: t('configuration.bots.remove_text') })
    };
  }

  const botHeaders = bot => bot.shardId == null ? universeOf(bot) : shardOf(bot);

  // The list endpoint is filtered by scope. A different next row is never a substitute.
  showPlayerBot = async (target, row, reload) => {
    if (!target || !row.isBot || !can('bot:manage')) return;
    const headers = botHeaders(row);
    await loadPanel(target, async () => {
      const { bots } = await staffApi(`/api/admin/bots?universeId=${row.universeId}&limit=1&after=${row.id - 1}`, { headers });
      const bot = bots[0];
      if (bot?.id !== row.id || bot.universeId !== row.universeId) return null;
      return { ...bot, shardId: row.shardId };
    }, (bot, seen) => {
      if (!target.isConnected) return;
      if (!bot) { target.replaceChildren(); return; }
      const tools = actions(
        actButton('turns', bot.id, t('configuration.bots.what')),
        can('bot:config') && manageableBot(bot) && actButton('edit', bot.id, t('configuration.bots.edit_bot')),
        bot.state === 'active' && actButton('pause', bot.id, t('configuration.bots.pause_one')),
        bot.state === 'paused' && actButton('resume', bot.id, t('configuration.bots.resume_one')),
        manageableBot(bot) && actButton('remove', bot.id, t('configuration.bots.remove'), '', 'danger')
      );
      target.innerHTML = section(t('people.bot'), facts([
        [t('configuration.bots.state'), statusChip(t(`configuration.bots.state.${bot.state}`), BOT_TONES[bot.state])],
        [t('configuration.bots.personality'), escapeHtml(t(`configuration.bots.personality.${bot.personality}`))],
        [t('configuration.bots.difficulty'), escapeHtml(formatNumber(bot.difficulty))],
        [t('configuration.bots.pace'), escapeHtml(formatNumber(bot.actionsPerHour))],
        ...['badges', 'avatar', 'shop'].map(key => [
          t(`configuration.bots.allow_${key}`),
          escapeHtml(t((bot.capabilities?.[key] ?? botDefaults[key]) ? 'configuration.on' : 'configuration.off'))
        ])
      ]), { action: tools });
      wireActions(target, botRowActions(() => bot, seen, () => target.isConnected && reload()));
    }, headers);
  };

  async function showBotTurns(bot) {
    let turns;
    try { ({ turns } = await staffApi(`/api/admin/bots/${bot.id}/turns`, { headers: botHeaders(bot) })); }
    catch (error) { return notify({ tone: 'danger', text: error.message }); }
    showDetails(t('configuration.bots.what_of', { name: bot.username }), dataTable({
      caption: t('configuration.bots.turns_caption'),
      rows: turns,
      empty: t('configuration.bots.no_turns'),
      columns: [
        { label: t('configuration.when'), value: (turn) => seconds(turn.at) },
        { label: t('configuration.bots.action'), value: (turn) => pretty(turn.kind) },
        { label: t('configuration.bots.why'), value: (turn) => turn.why || '–' },
        { label: t('configuration.bots.state'), value: (turn) => pretty(turn.state) },
        { label: t('configuration.bots.detail'), html: (turn) => `<span class="long-text">${escapeHtml(turn.detail || '–')}</span>` }
      ]
    }));
  }
