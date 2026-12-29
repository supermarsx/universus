  // --- What the game sends ---------------------------------------------------------

  const CHANNEL_TONES = { working: 'good', ok: 'good', ready: 'good', failing: 'danger', error: 'danger', off: '' };
  const onOff = (on) => t(on ? 'configuration.on' : 'configuration.off');
  const switchChip = (on) => statusChip(onOff(on), on ? 'good' : '');

  registerView('delivery', (root) => tabbedView(root, t('configuration.delivery.title'), [
    { name: 'channels', title: t('configuration.delivery.channels'), needs: ['config:read'], load: showChannels },
    { name: 'kinds', title: t('configuration.delivery.kinds'), needs: ['config:read'], load: showKinds },
    { name: 'sms', title: t('configuration.delivery.sms'), needs: ['notifications:sms:read'], load: showSms },
    { name: 'old-secrets', title: t('configuration.delivery.old_secrets'), needs: ['security:manage'], load: showOldSecrets }
  ]));

  const readCommunications = () => staffApi('/api/admin/communications');

  function showChannels(target) {
    return loadPanel(target, readCommunications, ({ channels, emailNotices }, seen, reload) => {
      target.innerHTML = `${section(t('configuration.delivery.channels'), dataTable({ caption: t('configuration.delivery.channels_caption'), rows: channels, empty: t('configuration.delivery.no_channels'), columns: [
        { label: t('configuration.delivery.channel'), value: (one) => t(`configuration.delivery.channel.${one.channel}`) },
        { label: t('configuration.payments.state'), html: (one) => `${statusChip(wordFor('configuration.delivery.state', one.state), CHANNEL_TONES[one.state] ?? 'warn')}${one.current ? '' : ` ${statusChip(t('configuration.delivery.stale'), 'danger')}`}${one.reason ? `<span class="row-note">${escapeHtml(wordFor('configuration.delivery.reason', one.reason))}</span>` : ''}` },
        { label: t('configuration.delivery.provider'), value: (one) => one.provider || '–' },
        { label: t('configuration.delivery.last_sent'), value: (one) => when(one.lastSentAtUnix) },
        { label: t('configuration.delivery.reported'), value: (one) => when(one.updatedAtUnix) }
      ] }), { text: t('configuration.delivery.channels_text') })}
      ${section(t('configuration.delivery.email_notices'), `<p>${switchChip(emailNotices)}</p>${can('config:write') ? `<div class="button-row"><button type="button" class="${emailNotices ? 'danger' : 'secondary'}" data-act="email">${escapeHtml(t(emailNotices ? 'configuration.delivery.stop_email' : 'configuration.delivery.start_email'))}</button></div>` : ''}`, { text: t('configuration.delivery.email_text') })}`;
      const name = t('configuration.delivery.email_notices');
      wireActions(target, {
        email: () => changeSomething({
          title: t(emailNotices ? 'configuration.delivery.stop_email' : 'configuration.delivery.start_email'), text: t('configuration.delivery.email_text'), seen, reload,
          rows: [[name, onOff(emailNotices), onOff(!emailNotices)]],
          request: () => ({ path: '/api/admin/communications/email', method: 'PUT', body: { notices: !emailNotices } }),
          current: async () => ({ [name]: onOff((await readCommunications()).emailNotices) })
        })
      });
    });
  }

  function showKinds(target) {
    const names = ['inGame', 'email', 'sms'];
    return loadPanel(target, readCommunications, ({ kinds }, seen, reload) => {
      const categories = [...new Set(kinds.map(({ category }) => category))];
      const cell = (name) => (kind) => kind.channels[name] ? statusChip(t('configuration.on'), 'good') : statusChip(t('configuration.off'));
      target.innerHTML = categories.map((category) => section(wordFor('configuration.delivery.category', category), dataTable({
        caption: t('configuration.delivery.kinds_caption', { category: wordFor('configuration.delivery.category', category) }), rows: kinds.filter((kind) => kind.category === category), empty: '', columns: [
          { label: t('configuration.delivery.message'), html: (kind) => `<span class="row-title">${escapeHtml(pretty(kind.type))}</span><span class="row-note">${escapeHtml(kind.description || '')}</span>${kind.mandatory ? statusChip(t('configuration.delivery.mandatory'), 'info') : ''}` },
          ...names.map((name) => ({ label: t(`configuration.delivery.by.${name}`), html: cell(name) })),
          { label: t('configuration.actions'), html: (kind) => can('config:write') && names.some((name) => kind.switchable[name]) ? actButton('kind', kind.type, t('configuration.change'), pretty(kind.type)) : '–' }
        ]
      }))).join('');
      wireActions(target, {
        kind: (type) => {
          const kind = kinds.find((one) => one.type === type);
          return changeSomething({
            title: pretty(type), text: t('configuration.delivery.kind_text'), seen, reload, values: { ...kind.channels },
            fields: names.map((name) => ({ name, label: t(`configuration.delivery.by.${name}`), type: 'check', fixed: !kind.switchable[name], hint: kind.switchable[name] ? '' : t('configuration.delivery.fixed') })),
            request: (body) => ({ path: `/api/admin/communications/kinds/${encodeURIComponent(type)}`, method: 'PUT', body }),
            current: async () => ({ ...(await readCommunications()).kinds.find((one) => one.type === type).channels })
          });
        }
      });
    });
  }

  function showSms(target) {
    const read = () => staffApi('/api/admin/communications/sms');
    const amount = (name, max) => ({ name, label: t(`configuration.delivery.sms.${name}`), type: 'units', digits: 6, trim: true, min: 1, max });
    const fields = [
      { name: 'enabled', label: t('configuration.delivery.sms.enabled'), type: 'check' },
      amount('partPriceMicros', 100000000),
      ...['playerDailyMicros', 'playerMonthlyMicros', 'totalDailyMicros', 'totalMonthlyMicros'].map((name) => ({ ...amount(name, 1000000000000), min: 0 })),
      { name: 'allowedPrefixes', label: t('configuration.delivery.sms.allowedPrefixes'), type: 'lines', optional: true, hint: t('configuration.delivery.sms.prefix_hint'), check: (all) => all.every((prefix) => /^\+[1-9]\d{0,6}$/.test(prefix)) ? '' : t('configuration.delivery.sms.prefix_wrong') }
    ];
    return loadPanel(target, read, (settings, seen, reload) => {
      target.innerHTML = section(t('configuration.delivery.sms'), facts(fields.map((field) => [field.label, field.name === 'enabled' ? switchChip(settings.enabled) : escapeHtml(showValue(field, settings[field.name]))])), {
        text: t('configuration.delivery.sms.text'), action: can('notifications:sms:write') ? `<button type="button" class="secondary compact-button" data-act="edit">${escapeHtml(t('configuration.change'))}</button>` : ''
      });
      wireActions(target, { edit: () => changeSomething({ title: t('configuration.delivery.sms'), text: t('configuration.delivery.sms.text'), seen, reload, fields, values: settings, request: (values) => ({ path: '/api/admin/communications/sms', method: 'PUT', body: { ...values, allowedPrefixes: values.allowedPrefixes || [] } }), current: read }) });
    });
  }

  function showOldSecrets(target) {
    return loadPanel(target, () => staffApi('/api/admin/settings/old-secrets'), ({ settings }, seen, reload) => {
      const filled = settings.filter((one) => one.filled);
      target.innerHTML = section(t('configuration.delivery.old_secrets'), `${dataTable({ caption: t('configuration.delivery.old_caption'), rows: settings, empty: '', columns: [
        { label: t('configuration.settings.setting'), html: (one) => `<code>${escapeHtml(one.key)}</code>` },
        { label: t('configuration.payments.state'), html: (one) => one.filled ? statusChip(t('configuration.delivery.still_there'), 'warn') : statusChip(t('configuration.delivery.empty'), 'good') }
      ] })}${filled.length ? `<div class="button-row"><button type="button" class="danger" data-act="erase">${escapeHtml(t('configuration.delivery.erase'))}</button></div>` : ''}`, { text: t('configuration.delivery.old_text') });
      wireActions(target, {
        erase: () => changeSomething({
          title: t('configuration.delivery.erase'), text: t('configuration.delivery.erase_text'), seen, reload, danger: true, confirm: t('configuration.delivery.erase'),
          rows: filled.map((one) => [one.key, t('configuration.delivery.still_there'), t('configuration.delivery.empty')]),
          request: () => ({ path: '/api/admin/settings/old-secrets/erasure' })
        }, t('configuration.delivery.erased'))
      });
    });
  }

  // --- Assistants (MCP) -----------------------------------------------------------------

  const DAYS = ['mon', 'tue', 'wed', 'thu', 'fri', 'sat', 'sun'];
  const readPolicy = () => staffApi('/api/admin/mcp/policy');
  // The policy as this page changed it. It counts once it is saved.
  let draft = null;

  registerView('assistants', (root) => tabbedView(root, t('configuration.mcp.title'), [
    { name: 'policy', title: t('configuration.mcp.policy'), needs: ['security:manage'], load: showPolicy },
    { name: 'test', title: t('configuration.mcp.test'), needs: ['security:manage'], load: showPolicyTest },
    { name: 'versions', title: t('configuration.mcp.versions'), needs: ['security:manage'], load: showPolicyVersions },
    { name: 'calls', title: t('configuration.mcp.calls'), needs: ['audit:read'], load: showCalls },
    { name: 'tokens', title: t('configuration.mcp.tokens'), needs: ['mcp:use'], load: showTokens }
  ]));

  const oneOfText = (values) => values ? values.map((value) => typeof value === 'string' ? value : JSON.stringify(value)).join(', ') : null;
  /** Numbers and true/false stay what they are, everything else is text. */
  const oneOfValues = (text) => text ? text.split(',').map((part) => part.trim()).filter(Boolean).map((part) => /^-?\d+$/.test(part) && Number.isSafeInteger(Number(part)) ? Number(part) : part === 'true' ? true : part === 'false' ? false : part) : null;

  function ruleFields(policy) {
    const tools = policy.tools.map(({ name }) => name);
    // Among the arguments of a call they are called `total.ships`, in a budget `ships`.
    const measures = [...new Set(policy.tools.flatMap((tool) => tool.measures || []))].map((name) => name.replace('total.', ''));
    const per = { name: 'per', label: t('configuration.mcp.per'), type: 'choice', options: ['person', 'token', 'everyone'].map((name) => [name, t(`configuration.mcp.per.${name}`)]) };
    const known = (name, hint, extra = {}) => ({ name, label: t(`configuration.mcp.${name}`), type: 'lines', optional: true, hint, none: t('configuration.all'), ...extra });
    return [
      { name: 'id', label: t('configuration.mcp.id'), max: 60, hint: t('configuration.mcp.id_hint'), check: (id) => /^[a-z0-9-]+$/.test(id) ? '' : t('configuration.mcp.id_hint') },
      { name: 'description', label: t('configuration.description'), type: 'area', max: 500, rows: 2, optional: true },
      { name: 'enabled', label: t('configuration.mcp.enabled'), type: 'check' },
      { name: 'effect', label: t('configuration.mcp.effect'), type: 'choice', options: ['allow', 'deny', 'needsApproval'].map((effect) => [effect, t(`configuration.mcp.effect.${effect}`)]) },
      { name: 'servers', label: t('configuration.mcp.servers'), type: 'several', options: ['player', 'staff'].map((server) => [server, t(`configuration.mcp.server.${server}`)]), hint: t('configuration.mcp.none_is_all') },
      known('tools', t('configuration.mcp.tools_hint'), { rows: 4, check: (all) => all.every((tool) => tool.endsWith('*') ? tools.some((name) => name.startsWith(tool.slice(0, -1))) : tools.includes(tool)) ? '' : t('configuration.mcp.tool_unknown') }),
      { name: 'roles', label: t('configuration.mcp.roles'), type: 'several', options: policy.roles.map((role) => [role, pretty(role)]), hint: t('configuration.mcp.none_is_all') },
      known('people', t('configuration.mcp.people_hint'), { check: (all) => all.every((one) => /^\d+\/\d+$/.test(one)) ? '' : t('configuration.mcp.people_hint') }),
      known('clients', t('configuration.mcp.clients_hint')),
      known('universes', t('configuration.mcp.universes_hint'), { check: (all) => all.every((id) => /^\d+$/.test(id)) ? '' : t('configuration.mcp.universes_hint') }),
      { name: 'arguments', label: t('configuration.mcp.arguments'), type: 'table', hint: t('configuration.mcp.arguments_hint'), add: t('configuration.mcp.add_argument'), columns: [
        { name: 'name', label: t('configuration.mcp.argument'), max: 100 },
        { name: 'min', label: t('configuration.mcp.min'), type: 'whole', optional: true },
        { name: 'max', label: t('configuration.mcp.max'), type: 'whole', optional: true },
        { name: 'maxLength', label: t('configuration.mcp.max_length'), type: 'whole', min: 0, optional: true },
        { name: 'oneOf', label: t('configuration.mcp.one_of'), max: 500, optional: true }
      ] },
      { name: 'days', label: t('configuration.mcp.days'), type: 'several', options: DAYS.map((day, index) => [day, new Intl.DateTimeFormat(language, { weekday: 'long', timeZone: 'UTC' }).format(Date.UTC(2024, 0, index + 1))]), hint: t('configuration.mcp.days_hint') },
      { name: 'from', label: t('configuration.mcp.from'), max: 5, optional: true, placeholder: '08:00', hint: t('configuration.mcp.utc'), check: timeOfDay },
      { name: 'until', label: t('configuration.mcp.until'), max: 5, optional: true, placeholder: '18:00', check: timeOfDay },
      { name: 'notBeforeUnix', label: t('configuration.mcp.not_before'), type: 'time', optional: true },
      { name: 'notAfterUnix', label: t('configuration.mcp.not_after'), type: 'time', optional: true },
      { name: 'rates', label: t('configuration.mcp.rates'), type: 'table', hint: t('configuration.mcp.rates_hint'), add: t('configuration.mcp.add_rate'), blank: { calls: 60, seconds: 60, per: 'person' }, showRow: (rate) => t('configuration.mcp.rate', { count: rate.calls, time: formatDuration(rate.seconds), per: t(`configuration.mcp.per.${rate.per || 'person'}`) }), columns: [
        { name: 'calls', label: t('configuration.mcp.calls_count'), type: 'whole', min: 1, max: 1000000 },
        { name: 'seconds', label: t('configuration.mcp.seconds'), type: 'whole', min: 1, max: 86400 }, per
      ] },
      // Only a server that counts amounts lists what it counts.
      ...(measures.length ? [{ name: 'budgets', label: t('configuration.mcp.budgets'), type: 'table', hint: t('configuration.mcp.budgets_hint'), add: t('configuration.mcp.add_budget'), blank: { seconds: 86400, per: 'person' }, showRow: (one) => t('configuration.mcp.budget', { amount: one.amount, measure: wordFor('configuration.mcp.measure', one.measure), time: formatDuration(one.seconds), per: t(`configuration.mcp.per.${one.per || 'person'}`) }), columns: [
        { name: 'measure', label: t('configuration.mcp.measure'), type: 'choice', options: measures.map((name) => [name, wordFor('configuration.mcp.measure', name)]) },
        { name: 'amount', label: t('configuration.mcp.amount'), type: 'whole', min: 1, max: 1000000000000000 },
        { name: 'seconds', label: t('configuration.mcp.seconds'), type: 'whole', min: 1, max: 86400 }, per
      ] }] : [])
    ];
  }
  const timeOfDay = (value) => !value || /^([01]\d|2[0-3]):[0-5]\d$/.test(value) ? '' : t('configuration.mcp.time_wrong');

  function ruleValues(rule) {
    const time = rule.time || {};
    return {
      id: rule.id, description: rule.description || null, enabled: rule.enabled ?? true, effect: rule.effect, servers: rule.servers || [], tools: rule.tools || [], roles: rule.roles || [],
      people: (rule.people || []).map((one) => `${one.universeId}/${one.userId}`), clients: rule.clients || [], universes: (rule.universes || []).map(String),
      arguments: (rule.arguments || []).map((one) => ({ name: one.name, min: one.min ?? null, max: one.max ?? null, maxLength: one.maxLength ?? null, oneOf: oneOfText(one.oneOf) })),
      days: time.days || [], from: time.from ?? null, until: time.until ?? null, notBeforeUnix: time.notBeforeUnix ?? null, notAfterUnix: time.notAfterUnix ?? null,
      rates: (rule.rates || []).map(({ calls, seconds, per }) => ({ calls, seconds, per: per || 'person' })), budgets: rule.budgets || []
    };
  }

  function ruleFrom(values) {
    const rule = { id: values.id, description: values.description || '', enabled: values.enabled, effect: values.effect };
    for (const name of ['servers', 'tools', 'roles', 'clients']) if (values[name]?.length) rule[name] = values[name];
    if (values.people?.length) rule.people = values.people.map((one) => ({ universeId: Number(one.split('/')[0]), userId: Number(one.split('/')[1]) }));
    if (values.universes?.length) rule.universes = values.universes.map(Number);
    if (values.arguments.length) {
      rule.arguments = values.arguments.map((one) => Object.fromEntries(Object.entries({ ...one, oneOf: oneOfValues(one.oneOf) }).filter(([, value]) => value !== null)));
    }
    const time = Object.fromEntries(['notBeforeUnix', 'notAfterUnix', 'from', 'until'].filter((name) => values[name] !== null).map((name) => [name, values[name]]));
    if (values.days.length) time.days = values.days;
    if (Object.keys(time).length) rule.time = time;
    if (values.rates.length) rule.rates = values.rates;
    if (values.budgets?.length) rule.budgets = values.budgets;
    return rule;
  }

  /** What a rule says, one line for everything that is set. */
  function ruleText(policy, rule) {
    if (!rule) return t('configuration.none');
    const values = ruleValues(rule);
    return ruleFields(policy).filter(({ name }) => !['id', 'enabled'].includes(name) && !(values[name] === null || values[name]?.length === 0 || values[name] === undefined)).map((field) => `${field.label}: ${showValue(field, values[field.name])}`)
      .concat(rule.enabled === false ? [t('configuration.mcp.disabled')] : []).join('\n');
  }

  /** The same comparison that the server makes between versions. */
  function policyChanges(before, after) {
    const parts = (document) => new Map([...Object.entries(document.servers).map(([name, on]) => [`server:${name}`, on]), ...document.rules.map((rule) => [`rule:${rule.id}`, rule])]);
    const [old, now] = [parts(before), parts(after)];
    const text = (value) => value === undefined ? undefined : JSON.stringify(typeof value === 'object' ? ruleFrom(ruleValues(value)) : value);
    const changes = [...new Set([...old.keys(), ...now.keys()])].filter((part) => text(old.get(part)) !== text(now.get(part))).map((part) => ({ part, before: old.get(part), after: now.get(part) }));
    const order = (document) => document.rules.map(({ id }) => id).join(', ');
    if (!changes.length && order(before) !== order(after)) changes.push({ part: 'order', before: order(before), after: order(after) });
    return changes;
  }
  const partName = (part) => part === 'order' ? t('configuration.mcp.order') : part.startsWith('server:') ? t(`configuration.mcp.server.${part.slice(7)}`) : t('configuration.mcp.rule_named', { name: part.slice(5) });
  const partText = (policy, part, value) => part === 'order' ? value : value === undefined || value === null ? t('configuration.none') : typeof value === 'boolean' ? onOff(value) : ruleText(policy, value);
  const policyProblems = (problems = []) => `<ul class="missing-list">${problems.map((problem) => `<li>${statusChip(problem.rule || t('configuration.mcp.policy'), 'danger')}<span>${escapeHtml(`${wordFor('configuration.mcp', problem.field)}: ${wordFor('configuration.mcp.problem', problem.code)}`)}</span></li>`).join('')}</ul>`;
  const EFFECT_TONES = { allow: 'good', deny: 'danger', needsApproval: 'warn' };

  /** What a tool does: `read`, `write`, or `approval` if somebody must agree each time. */
  const toolAccess = (tool) => tool.needsApproval ? 'approval' : tool.writes ? 'write' : 'read';
  const TOOL_TONES = { read: '', write: 'warn', approval: 'info' };
  /** Kept while the page is open, so that a change of the policy does not lose it. */
  const toolFilter = { open: false, text: '', server: '', access: '' };

  function toolList(tools) {
    const select = (name, label, options) => `<label for="tools-${name}">${escapeHtml(label)}<select id="tools-${name}" data-tools="${name}"><option value="">${escapeHtml(t('configuration.all'))}</option>${options.map(([value, text]) => `<option value="${value}"${toolFilter[name] === value ? ' selected' : ''}>${escapeHtml(text)}</option>`).join('')}</select></label>`;
    const kinds = [...new Set(tools.map(toolAccess))];
    return `<details class="tool-list" data-tool-list${toolFilter.open ? ' open' : ''}><summary>${escapeHtml(t('configuration.mcp.tools_count', { count: tools.length }))}</summary>
      <div class="toolbar"><label for="tools-text">${escapeHtml(t('configuration.search'))}<input id="tools-text" type="search" data-tools="text" maxlength="100" autocomplete="off" value="${escapeHtml(toolFilter.text)}"></label>
      ${select('server', t('configuration.mcp.servers'), ['player', 'staff'].map((server) => [server, t(`configuration.mcp.server.${server}`)]))}
      ${kinds.length > 1 ? select('access', t('configuration.mcp.access'), ['read', 'write', 'approval'].filter((kind) => kinds.includes(kind)).map((kind) => [kind, t(`configuration.mcp.access.${kind}`)])) : ''}</div>
      <p role="status" data-tools-found></p><div data-tools-table></div></details>`;
  }

  function wireToolList(target, tools) {
    const box = $('[data-tool-list]', target);
    const draw = () => {
      const words = toolFilter.text.toLowerCase().split(/\s+/).filter(Boolean);
      const found = tools.filter((tool) => (!toolFilter.server || tool.server === toolFilter.server) && (!toolFilter.access || toolAccess(tool) === toolFilter.access)
        && words.every((word) => `${tool.name} ${tool.description} ${tool.scope} ${tool.permission || ''}`.toLowerCase().includes(word)));
      $('[data-tools-found]', box).textContent = t('configuration.mcp.tools_found', { count: found.length });
      $('[data-tools-table]', box).innerHTML = dataTable({ caption: t('configuration.mcp.tools_caption'), rows: found, empty: t('configuration.mcp.tools_none'), columns: [
        { label: t('configuration.mcp.tool'), html: (tool) => `<code>${escapeHtml(tool.name)}</code><span class="row-note">${escapeHtml(tool.description)}</span>` },
        { label: t('configuration.mcp.servers'), value: (tool) => t(`configuration.mcp.server.${tool.server}`) },
        { label: t('configuration.mcp.access'), html: (tool) => `${statusChip(t(`configuration.mcp.access.${toolAccess(tool)}`), TOOL_TONES[toolAccess(tool)])}<span class="row-note"><code>${escapeHtml(tool.scope)}</code></span>` },
        { label: t('configuration.mcp.right'), html: (tool) => tool.permission ? `<code>${escapeHtml(tool.permission)}</code>` : '–' }
      ] });
    };
    box.addEventListener('toggle', () => { toolFilter.open = box.open; });
    box.addEventListener('input', (event) => {
      const { tools: name } = event.target.dataset;
      if (!name) return;
      toolFilter[name] = event.target.value.trim();
      draw();
    });
    draw();
  }

  function showPolicy(target) {
    return loadPanel(target, readPolicy, (policy, seen, reload) => {
      const version = policy.current?.version ?? 0;
      const empty = { format: 1, servers: { player: false, staff: false, oauth: false }, rules: [] };
      const saved = policy.document || empty;
      if (!draft || draft.version !== version) draft = { version, document: structuredClone(saved) };
      const draw = () => {
        const { rules } = draft.document;
        const changes = policyChanges(saved, draft.document);
        target.innerHTML = `${policy.unreadable ? `<p class="callout" role="alert">${escapeHtml(t('configuration.mcp.unreadable', { error: policy.unreadable }))}</p>` : ''}
          ${section(t('configuration.mcp.switches'), dataTable({ caption: t('configuration.mcp.switches_caption'), rows: ['player', 'staff', 'oauth'], empty: '', columns: [
            { label: t('configuration.mcp.servers'), html: (server) => `<span class="row-title">${escapeHtml(t(`configuration.mcp.server.${server}`))}</span><span class="row-note">${escapeHtml(t(`configuration.mcp.server.${server}_text`))}</span>` },
            { label: t('configuration.payments.state'), html: (server) => switchChip(saved.servers[server] ?? true) },
            { label: t('configuration.actions'), html: (server) => actButton('switch', server, t(saved.servers[server] ?? true ? 'configuration.turn_off' : 'configuration.turn_on'), t(`configuration.mcp.server.${server}`), saved.servers[server] ?? true ? 'danger' : 'secondary') }
          ] }), { text: t('configuration.mcp.switches_text') })}
          ${section(t('configuration.mcp.rules'), `${changes.length ? `<div class="callout" role="status"><strong>${escapeHtml(t('configuration.mcp.unsaved', { count: changes.length }))}</strong><p>${escapeHtml(changes.map(({ part }) => partName(part)).join(', '))}</p><div class="button-row"><button type="button" data-act="save">${escapeHtml(t('configuration.review'))}</button><button type="button" class="secondary" data-act="discard">${escapeHtml(t('configuration.mcp.discard'))}</button></div></div>` : ''}<div data-problems role="alert"></div>${dataTable({ caption: t('configuration.mcp.rules_caption'), rows: rules, empty: t('configuration.mcp.no_rules'), columns: [
            { label: t('configuration.mcp.rule'), html: (rule) => `<span class="row-title">${escapeHtml(rule.id)}</span><span class="row-note">${escapeHtml(rule.description || '')}</span>` },
            { label: t('configuration.mcp.effect'), html: (rule) => `${statusChip(t(`configuration.mcp.effect.${rule.effect}`), EFFECT_TONES[rule.effect])}${rule.enabled === false ? ` ${statusChip(t('configuration.off'))}` : ''}` },
            { label: t('configuration.mcp.tools'), html: (rule) => `<span class="long-text">${escapeHtml(rule.tools?.join(', ') || t('configuration.all'))}</span>` },
            { label: t('configuration.actions'), html: (rule) => actions(
              actButton('edit', rule.id, t('configuration.change'), rule.id),
              rules.indexOf(rule) > 0 && actButton('up', rule.id, t('configuration.mcp.up'), rule.id),
              actButton('delete', rule.id, t('configuration.delete'), rule.id, 'danger')
            ) }
          ] })}`, { text: t('configuration.mcp.rules_text', { version }), action: newButton(true, 'add', t('configuration.mcp.new_rule')) })}
          ${section(t('configuration.mcp.all_tools'), toolList(policy.tools))}`;
        wireToolList(target, policy.tools);
        finish(target);
      };
      const focusRules = () => { draw(); const heading = $$('h2', target)[1]; heading.tabIndex = -1; heading.focus(); };
      const editRule = async (rule) => {
        const values = await askFields({
          title: rule ? t('configuration.mcp.rule_named', { name: rule.id }) : t('configuration.mcp.new_rule'), text: t('configuration.mcp.draft_text'), confirm: t('configuration.mcp.keep'), fields: ruleFields(policy), values: ruleValues(rule || { id: '', enabled: true }),
          check: (read) => draft.document.rules.some((one) => one !== rule && one.id === read.id) ? t('configuration.code_taken')
            : Boolean(read.from) !== Boolean(read.until) ? t('configuration.mcp.time_both')
              : (read.rates.length || read.budgets?.length) && read.effect !== 'allow' ? t('configuration.mcp.problem.only_for_allow')
                : read.effect === 'allow' && !read.tools.length ? t('configuration.mcp.allow_names_tools') : ''
        });
        if (!values) return;
        const { rules } = draft.document;
        if (rule) rules[rules.indexOf(rule)] = ruleFrom(values); else rules.push(ruleFrom(values));
        focusRules();
      };
      const find = (id) => draft.document.rules.find((rule) => rule.id === id);
      draw();
      wireActions(target, {
        add: () => editRule(null),
        edit: (id) => editRule(find(id)),
        up: (id) => {
          const { rules } = draft.document;
          const at = rules.indexOf(find(id));
          rules.splice(at - 1, 0, ...rules.splice(at, 1));
          focusRules();
        },
        delete: (id) => { draft.document.rules = draft.document.rules.filter((rule) => rule.id !== id); focusRules(); },
        discard: () => { draft = { version, document: structuredClone(saved) }; focusRules(); },
        save: async () => {
          const mine = structuredClone(draft.document);
          let base = version;
          const changes = policyChanges(saved, mine);
          await changeSomething({
            title: t('configuration.mcp.save'), text: t('configuration.mcp.save_text'), seen,
            rows: changes.map(({ part, before, after }) => [partName(part), partText(policy, part, before), partText(policy, part, after)]),
            request: () => ({ path: '/api/admin/mcp/policy', body: { baseVersion: base, document: mine } }),
            current: async () => {
              const now = await readPolicy();
              base = now.current.version;
              // The changes of this person go on top of what is there now.
              const others = new Map(now.document.rules.map((rule) => [rule.id, rule]));
              for (const { part, after } of changes) {
                if (!part.startsWith('rule:')) continue;
                if (after === undefined) others.delete(part.slice(5)); else others.set(part.slice(5), after);
              }
              mine.rules = [...others.values()];
              mine.servers = now.document.servers;
              return Object.fromEntries(changes.map(({ part }) => [partName(part), partText(policy, part, part.startsWith('rule:') ? now.document.rules.find((rule) => rule.id === part.slice(5)) : part === 'order' ? now.document.rules.map(({ id }) => id).join(', ') : now.document.servers[part.slice(7)])]));
            },
            wrong: (error) => { if (error.code === 'policy_invalid') $('[data-problems]', target).innerHTML = policyProblems(error.answer.problems); return null; },
            reload: () => { draft = null; return reload(); }
          }, t('configuration.mcp.saved'));
        },
        switch: (server) => {
          const on = saved.servers[server] ?? true;
          const name = t(`configuration.mcp.server.${server}`);
          return changeSomething({
            title: `${name}: ${t(on ? 'configuration.turn_off' : 'configuration.turn_on')}`, text: t(`configuration.mcp.server.${server}_text`), seen, danger: on,
            rows: [[name, onOff(on), onOff(!on)]], request: () => ({ path: `/api/admin/mcp/servers/${server}`, body: { on: !on } }),
            current: async () => ({ [name]: onOff((await readPolicy()).document.servers[server] ?? true) }),
            reload: () => {
              // Unsaved rules stay: only the switch and the version are new.
              const rules = policyChanges(saved, draft.document).length ? draft.document.rules : null;
              return staffApi('/api/admin/mcp/policy').then((now) => {
                draft = rules ? { version: now.current.version, document: { ...structuredClone(now.document), rules } } : null;
                return reload();
              });
            }
          });
        }
      });
    });
  }

  function showPolicyTest(target) {
    return loadPanel(target, readPolicy, (policy) => {
      const changed = draft && policy.document && policyChanges(policy.document, draft.document).length > 0;
      const fields = [
        { name: 'tool', label: t('configuration.mcp.tool'), type: 'choice', options: policy.tools.map((tool) => [`${tool.server}:${tool.name}`, `${tool.name} (${t(`configuration.mcp.server.${tool.server}`)})`]) },
        { name: 'universeId', label: t('configuration.mcp.universe_number'), type: 'whole', min: 1 },
        { name: 'userId', label: t('configuration.player_number'), type: 'whole', min: 1, max: 2147483647 },
        { name: 'arguments', label: t('configuration.mcp.test_arguments'), type: 'area', rows: 3, max: 5000, optional: true, hint: t('configuration.mcp.test_arguments_hint'), check: (text) => { try { return !text || (typeof JSON.parse(text) === 'object' && !Array.isArray(JSON.parse(text))) ? '' : t('configuration.mcp.json_wrong'); } catch { return t('configuration.mcp.json_wrong'); } } },
        { name: 'client', label: t('configuration.mcp.client'), max: 100, optional: true },
        { name: 'atUnix', label: t('configuration.mcp.at'), type: 'time', optional: true, hint: t('configuration.mcp.at_hint') },
        ...(changed ? [{ name: 'useDraft', label: t('configuration.mcp.use_draft'), type: 'check' }] : [])
      ];
      target.innerHTML = section(t('configuration.mcp.test'), `<form class="stacked-form" method="post" novalidate>${fields.map((field) => fieldHtml(field, { universeId: 1, useDraft: true }[field.name], 'test')).join('')}<div><button type="submit">${escapeHtml(t('configuration.mcp.try'))}</button></div><p class="form-feedback" role="status"></p></form><div data-verdict aria-live="polite"></div>`, { text: t('configuration.mcp.test_text') });
      const form = $('form', target);
      form.addEventListener('submit', (event) => {
        event.preventDefault();
        const values = readFields(fields, 'test');
        if (!values) return;
        const verdict = $('[data-verdict]', target);
        verdict.innerHTML = '';
        submitForm(form, t('configuration.mcp.trying'), async () => {
          const [server, tool] = values.tool.split(':');
          let answer;
          try {
            answer = await staffApi('/api/admin/mcp/policy/test', { method: 'POST', body: jsonBody({
              server, tool, universeId: values.universeId, userId: values.userId, arguments: values.arguments ? JSON.parse(values.arguments) : {},
              ...(values.client ? { client: values.client } : {}), ...(values.atUnix ? { atUnix: values.atUnix } : {}), ...(values.useDraft ? { document: draft.document } : {})
            }) });
          } catch (error) {
            if (error.code === 'policy_invalid') verdict.innerHTML = policyProblems(error.answer.problems);
            throw error;
          }
          verdict.innerHTML = `<h3>${escapeHtml(t('configuration.mcp.verdict'))}</h3><p>${statusChip(wordFor('configuration.mcp.decision', answer.decision), { allow: 'good', deny: 'danger' }[answer.decision] || 'warn')}</p>${facts([
            [t('configuration.mcp.why'), escapeHtml(wordFor('configuration.mcp.reason', answer.reason))],
            [t('configuration.mcp.rule'), escapeHtml(answer.rule || '–')],
            [t('configuration.mcp.version'), escapeHtml(answer.policyVersion ? String(answer.policyVersion) : t('configuration.mcp.draft'))],
            ...(answer.problem ? [[t('configuration.payments.problem'), escapeHtml(typeof answer.problem === 'string' ? answer.problem : detailText(answer.problem))]] : []),
            ...(answer.retryAfterSeconds ? [[t('configuration.mcp.retry_after'), escapeHtml(formatDuration(answer.retryAfterSeconds))]] : [])
          ])}`;
        });
      });
    });
  }

  function showPolicyVersions(target) {
    let before = null;
    const load = () => loadPanel(target, async () => ({ versions: (await staffApi(`/api/admin/mcp/policy/versions?limit=25${before ? `&beforeVersion=${before}` : ''}`)).versions, policy: await readPolicy() }), ({ versions, policy }, seen) => {
      const newest = policy.current?.version;
      const other = (selected) => `<select id="compare-with">${versions.map(({ version }) => `<option value="${version}"${version === selected ? ' selected' : ''}>${version}</option>`).join('')}</select>`;
      target.innerHTML = `${section(t('configuration.mcp.versions'), `${dataTable({ caption: t('configuration.mcp.versions_caption'), rows: versions, empty: '', columns: [
        { label: t('configuration.mcp.version'), html: (one) => `${one.version}${one.version === newest ? ` ${statusChip(t('configuration.mcp.in_force'), 'good')}` : ''}` },
        { label: t('configuration.when'), value: (one) => when(one.createdAtUnix) },
        { label: t('configuration.who'), value: (one) => one.createdByName || t('configuration.system') },
        { label: t('admin.field.reason'), value: (one) => `${one.reason || '–'}${one.restoredFrom ? ` (${t('configuration.mcp.restored_from', { version: one.restoredFrom })})` : ''}` },
        { label: t('configuration.actions'), html: (one) => actions(actButton('changes', one.version, t('configuration.mcp.changes'), t('configuration.mcp.version_number', { version: one.version })), one.version !== newest && actButton('restore', one.version, t('configuration.mcp.restore'), t('configuration.mcp.version_number', { version: one.version }))) }
      ] })}${versions.length === 25 || before ? `<div class="dialog-actions">${before ? `<button type="button" class="secondary" data-act="first">${escapeHtml(t('configuration.first_page'))}</button>` : ''}${versions.length === 25 ? `<button type="button" class="secondary" data-act="older">${escapeHtml(t('configuration.next_page'))}</button>` : ''}</div>` : ''}`)}<div data-changes></div>`;
      const compare = async (version, with_) => {
        const box = $('[data-changes]', target);
        let found;
        try { found = await staffApi(`/api/admin/mcp/policy/versions/${version}${with_ ? `?compareWith=${with_}` : ''}`); }
        catch (error) { return notify({ tone: 'danger', text: error.message }); }
        box.innerHTML = section(t('configuration.mcp.changes_of', { version }), `<div class="toolbar"><label for="compare-with">${escapeHtml(t('configuration.mcp.compare_with'))}${other(found.comparedWith?.version)}</label></div>${found.changes.length ? comparison(t('configuration.mcp.changes_of', { version }), [t('configuration.compare.what'), t('configuration.mcp.version_number', { version: found.comparedWith?.version ?? 0 }), t('configuration.mcp.version_number', { version })], found.changes.map((change) => [partName(change.part), partText(policy, change.part, change.before), partText(policy, change.part, change.after)])) : `<p>${escapeHtml(t('configuration.mcp.no_changes'))}</p>`}`);
        const heading = $('h2', box);
        heading.tabIndex = -1;
        heading.focus();
        $('#compare-with', box).addEventListener('change', (event) => compare(version, Number(event.target.value)));
      };
      wireActions(target, {
        first: () => { before = null; return load(); },
        older: () => { before = versions.at(-1).version; return load(); },
        changes: (version) => compare(Number(version)),
        restore: async (version) => {
          let old;
          try { old = await staffApi(`/api/admin/mcp/policy/versions/${version}`); }
          catch (error) { return notify({ tone: 'danger', text: error.message }); }
          let base = newest;
          const rows = policyChanges(policy.document, old.document).map(({ part, before: now, after }) => [partName(part), partText(policy, part, now), partText(policy, part, after)]);
          return changeSomething({
            title: t('configuration.mcp.restore'), text: t('configuration.mcp.restore_text', { version }), seen, confirm: t('configuration.mcp.restore'),
            rows: rows.length ? rows : [[t('configuration.mcp.policy'), String(newest), version]],
            request: () => ({ path: `/api/admin/mcp/policy/versions/${version}/restore`, body: { baseVersion: base } }),
            current: async () => { base = (await readPolicy()).current.version; return {}; },
            wrong: (error) => { if (error.code === 'policy_invalid') $('[data-changes]', target).innerHTML = policyProblems(error.answer.problems); return null; },
            reload: () => { draft = null; return load(); }
          });
        }
      });
    });
    return load();
  }

  function showCalls(target) {
    const filter = { server: '', decision: '', tool: '', userId: '' };
    target.innerHTML = section(t('configuration.mcp.calls'), `<form class="toolbar" method="post" novalidate>
      <label for="calls-server">${escapeHtml(t('configuration.mcp.servers'))}<select id="calls-server" name="server"><option value="">${escapeHtml(t('configuration.all'))}</option>${['player', 'staff'].map((server) => `<option value="${server}">${escapeHtml(t(`configuration.mcp.server.${server}`))}</option>`).join('')}</select></label>
      <label for="calls-decision">${escapeHtml(t('configuration.mcp.decision'))}<select id="calls-decision" name="decision"><option value="">${escapeHtml(t('configuration.all'))}</option>${['allow', 'deny', 'needs_approval'].map((name) => `<option value="${name}">${escapeHtml(t(`configuration.mcp.decision.${name}`))}</option>`).join('')}</select></label>
      <label for="calls-tool">${escapeHtml(t('configuration.mcp.tool'))}<input id="calls-tool" name="tool" maxlength="100" autocomplete="off"></label>
      <label for="calls-user">${escapeHtml(t('configuration.player_number'))}<input id="calls-user" name="userId" inputmode="numeric" pattern="[0-9]*" maxlength="10" autocomplete="off"></label>
      <button type="submit" class="secondary">${escapeHtml(t('configuration.search'))}</button></form><div data-calls></div>`, { text: t('configuration.mcp.calls_text') });
    const list = $('[data-calls]', target);
    const load = () => {
      let number = 0;
      const page = shardPages({
        size: 50,
        at: (call) => call.occurredAtUnix,
        load: async ({ from, limit, headers }) => {
          const query = new URLSearchParams({ limit });
          Object.entries({ ...filter, beforeId: from }).forEach(([name, value]) => { if (value) query.set(name, value); });
          return listed(await staffApi(`/api/admin/mcp/calls?${query}`, { headers }), 'calls');
        }
      });
      const show = () => loadPanel(list, () => page(number), ({ rows: calls, more, missing }) => {
        list.innerHTML = `${missingShards(missing)}${dataTable({ caption: t('configuration.mcp.calls_caption'), rows: calls, empty: t('configuration.mcp.no_calls'), columns: [
          { label: t('configuration.when'), value: (call) => when(call.occurredAtUnix) },
          { label: t('configuration.who'), value: (call) => call.username || (call.userId ? `#${call.userId}` : '–') },
          { label: t('configuration.mcp.tool'), html: (call) => `<code class="tool-name">${escapeHtml(call.tool || '–').replaceAll('_', '_<wbr>')}</code><span class="row-note">${escapeHtml(call.client || '')}</span>` },
          { label: t('configuration.mcp.decision'), html: (call) => `${statusChip(wordFor('configuration.mcp.decision', call.decision), { allow: 'good', deny: 'danger' }[call.decision] || 'warn')}<span class="row-note">${escapeHtml([wordFor('configuration.mcp.reason', call.reason || ''), call.rule].filter(Boolean).join(', '))}</span>` },
          { label: t('configuration.mcp.result'), html: (call) => `${escapeHtml(call.result === 'waiting' ? t('configuration.mcp.result.waiting') : call.result ? pretty(call.result) : '–')}${call.approvalId ? `<span class="row-note">${escapeHtml(t('configuration.mcp.request_number', { id: call.approvalId }))}</span>` : ''}` },
          { label: t('configuration.mcp.version'), number: true, value: (call) => call.policyVersion ? String(call.policyVersion) : '–' }
        ] })}${pageButtons(number, more)}`;
        wireActions(list, { first: () => load(), next: () => { number += 1; return show(); } });
      });
      return show();
    };
    $('form', target).addEventListener('submit', (event) => {
      event.preventDefault();
      if (!validateForm(event.target)) return;
      Object.assign(filter, Object.fromEntries(new FormData(event.target)));
      load();
    });
    return load();
  }

  function showTokens(target) {
    return loadPanel(target, () => staffApi('/api/admin/mcp/tokens'), (found, seen, reload) => {
      const usable = found.tokens.filter((token) => token.usable);
      target.innerHTML = `${section(t('configuration.mcp.tokens'), `<p>${found.serverUrl ? `${escapeHtml(t('configuration.mcp.address'))} <code>${escapeHtml(found.serverUrl)}</code>` : escapeHtml(t('configuration.mcp.no_address'))}</p><div data-secret aria-live="polite"></div>${dataTable({ caption: t('configuration.mcp.tokens_caption'), rows: found.tokens, empty: t('configuration.mcp.no_tokens'), columns: [
        { label: t('configuration.name'), value: (token) => token.name },
        { label: t('configuration.mcp.scopes'), html: (token) => `<span class="long-text">${escapeHtml(token.scopes.join(', '))}</span>` },
        { label: t('configuration.mcp.last_used'), value: (token) => token.lastUsedAtUnix ? `${when(token.lastUsedAtUnix)}${token.lastClient ? ` (${token.lastClient})` : ''}` : t('configuration.mcp.never') },
        { label: t('configuration.mcp.expires'), value: (token) => when(token.expiresAtUnix) },
        { label: t('configuration.payments.state'), html: (token) => token.usable ? statusChip(t('configuration.mcp.usable'), 'good') : statusChip(t(token.revokedAtUnix ? 'configuration.mcp.revoked' : 'configuration.mcp.over')) },
        { label: t('configuration.actions'), html: (token) => token.usable ? actButton('revoke', token.id, t('configuration.mcp.revoke'), token.name, 'danger') : '–' }
      ] })}`, { text: t('configuration.mcp.tokens_text') })}
      ${found.scopes.length && usable.length < found.maxTokens ? section(t('configuration.mcp.new_token'), `<form class="stacked-form" method="post" novalidate>${tokenFields(found).map((field) => fieldHtml(field, { days: Math.min(found.defaultDays, found.maxDays ?? found.defaultDays), scopes: [] }[field.name], 'token')).join('')}<div><button type="submit">${escapeHtml(t('configuration.mcp.create_token'))}</button></div><p class="form-feedback" role="status"></p></form>`) : found.scopes.length ? '' : `<p class="callout">${escapeHtml(t('configuration.mcp.no_scopes'))}</p>`}`;
      const form = $('form', target);
      form?.addEventListener('submit', (event) => {
        event.preventDefault();
        const values = readFields(tokenFields(found), 'token');
        if (!values) return;
        submitForm(form, t('configuration.mcp.creating'), async () => {
          const issued = await staffApi('/api/admin/mcp/tokens', { method: 'POST', body: jsonBody(values) });
          await reload();
          const box = $('[data-secret]', target);
          box.innerHTML = `<div class="callout" role="status"><strong>${escapeHtml(t('configuration.mcp.secret', { name: issued.token.name }))}</strong><p>${escapeHtml(t('configuration.mcp.secret_text'))}</p><p><code class="secret" tabindex="0">${escapeHtml(issued.secret)}</code></p><button type="button" class="secondary compact-button" data-copy>${escapeHtml(t('configuration.copy'))}</button></div>`;
          $('[data-copy]', box).addEventListener('click', async () => {
            try { await navigator.clipboard.writeText(issued.secret); notify({ tone: 'good', text: t('configuration.copied') }); }
            catch { getSelection().selectAllChildren($('.secret', box)); }
          });
          $('.secret', box).focus();
        });
      });
      wireActions(target, {
        revoke: async (id) => {
          const token = found.tokens.find((one) => String(one.id) === id);
          if (!await confirmAction({ title: t('configuration.mcp.revoke'), text: t('configuration.mcp.revoke_text', { name: token.name }), confirm: t('configuration.mcp.revoke'), danger: true })) return;
          try {
            await staffApi(`/api/admin/mcp/tokens/${id}`, { method: 'DELETE' });
            notify({ tone: 'good', text: t('configuration.mcp.token_revoked') });
          } catch (error) { notify({ tone: 'danger', text: error.message }); }
          await reload();
        }
      });
    });
  }
  const tokenFields = (found) => [
    { name: 'name', label: t('configuration.name'), max: 60, hint: t('configuration.mcp.token_name') },
    { name: 'scopes', label: t('configuration.mcp.scopes'), type: 'several', hint: found.scopes.some(({ writes }) => writes) ? t('configuration.mcp.scopes_write_hint') : '', options: found.scopes.map(({ scope, description, writes }) => [scope, `${scope}: ${description}${writes ? ` (${t('configuration.mcp.access.write')})` : ''}`]), check: (scopes) => scopes.length ? '' : t('configuration.mcp.scope_missing') },
    { name: 'days', label: t('configuration.mcp.days_valid'), type: 'whole', min: 1, max: found.maxDays ?? undefined }
  ];

  // --- Anti-cheat rules ---------------------------------------------------------------------

  const RULE_MODES = ['off', 'observe', 'active'];
  const RULE_ACTIONS = ['note', 'flag', 'temporary_ban', 'permanent_ban'];
  /** Only a rhythm that no person has can ban unseen. Everything else needs a
      person to confirm it, or is there for one action alone. */
  const RULE_CHOICES = { automation: RULE_ACTIONS, repeated_notes: ['flag'], repeated_violations: ['temporary_ban'], repeated_bans: ['permanent_ban'] };
  const ruleChoices = (key) => RULE_CHOICES[key] || ['note', 'flag'];
  const MODE_TONES = { active: 'good', observe: 'info', off: '' };
  async function showRuleScope(panel, params) {
    let places;
    try { places = await readPlaces(); }
    catch (error) { return failure(panel, error, () => showRuleScope(panel, params)); }
    const worlds = places.universes.filter(world => !world.mergedInto);
    const wanted = staffAddress().searchParams.get('universe');
    const invalid = wanted !== null && !worlds.some(world => String(world.id) === wanted);
    panel.innerHTML = `<div class="toolbar"><label for="rule-scope">${escapeHtml(t('configuration.settings.scope'))}
      <select id="rule-scope" aria-describedby="rule-hint">
        ${invalid ? `<option value="missing" selected disabled>${escapeHtml(t('configuration.settings.unavailable'))}</option>` : ''}
        <option value="">${escapeHtml(t('configuration.settings.global'))}</option>
        ${worlds.map(world => `<option value="${Number(world.id)}"${String(world.id) === wanted ? ' selected' : ''}>${escapeHtml(world.name)} (#${Number(world.id)})</option>`).join('')}
      </select></label><p class="field-hint" id="rule-hint"></p></div><div data-scoped-rules></div>`;
    const select = $('#rule-scope', panel);
    const refresh = () => {
      const target = document.createElement('div');
      $('[data-scoped-rules]', panel).replaceChildren(target);
      const world = worlds.find(item => String(item.id) === select.value);
      const hint = $('#rule-hint', panel);
      if (select.value && !world) {
        hint.textContent = t('configuration.settings.unavailable');
        return;
      }
      hint.textContent = world ? t('configuration.anticheat.inheritance', { name: world.name }) : t('configuration.settings.global_hint');
      return showRules(target, world);
    };
    select.addEventListener('change', () => {
      const url = staffAddress();
      if (select.value) {
        params.universe = select.value;
        url.searchParams.set('universe', select.value);
      } else {
        delete params.universe;
        url.searchParams.delete('universe');
      }
      replaceStaffAddress(url);
      refresh();
    });
    await refresh();
  }
  const ruleName = (key) => wordFor('safety.rule', key);

  registerView('anticheat-rules', (root) => {
    const wanted = staffAddress().searchParams.get('universe');
    const params = wanted === null ? {} : { universe: wanted };
    return tabbedView(root, t('configuration.anticheat.title'), [
      { name: 'rules', title: t('configuration.anticheat.rules'), needs: ['reports:read'], load: panel => showRuleScope(panel, params) },
      { name: 'trials', title: t('configuration.anticheat.trials'), needs: ['reports:read'], load: showTrials }
    ], params);
  });

  /** `ever`: also what older versions of the rule may hold. */
  const cheatFields = (entry, ever = false) => [
    { name: 'mode', label: t('configuration.anticheat.mode'), type: 'choice', options: RULE_MODES.map((mode) => [mode, t(`configuration.anticheat.mode.${mode}`)]), hint: t('configuration.anticheat.mode_hint') },
    { name: 'action', label: t('configuration.anticheat.action'), type: 'choice', options: (ever ? RULE_ACTIONS : ruleChoices(entry.rule.key)).map((action) => [action, t(`configuration.anticheat.action.${action}`)]), hint: RULE_CHOICES[entry.rule.key] ? '' : t('configuration.anticheat.no_ban_hint') },
    ...(ever || ruleChoices(entry.rule.key).includes('temporary_ban') ? [{ name: 'banHours', label: t('configuration.anticheat.ban_hours'), type: 'whole', min: 1, max: 8760, optional: true, hint: t('configuration.anticheat.ban_hint') }] : []),
    { name: 'severity', label: t('configuration.anticheat.severity'), type: 'whole', min: 1, max: 5, hint: t('configuration.anticheat.severity_hint') },
    { name: 'windowHours', label: t('configuration.anticheat.window'), type: 'whole', min: 1, max: 4320, hint: t('configuration.anticheat.window_hint') },
    ...(ever || entry.canBeStrong ? [{ name: 'strongEvidence', label: t('configuration.anticheat.strong'), type: 'check', hint: t('configuration.anticheat.strong_hint') }] : []),
    ...entry.params.map((param) => ({ name: `param_${param.name}`, label: wordFor('configuration.anticheat.param', param.name), type: 'whole', min: param.min, max: param.max, hint: t('configuration.anticheat.param_hint', { min: param.min, max: param.max, value: param.default }) }))
  ];
  const cheatValues = (rule) => ({ mode: rule.mode, action: rule.action, banHours: rule.banHours ?? null, severity: rule.severity, windowHours: rule.windowHours, strongEvidence: rule.strongEvidence, ...Object.fromEntries(Object.entries(rule.params).map(([name, value]) => [`param_${name}`, value])) });

  function showRules(target, world) {
    const scope = world ? { universeId: Number(world.id) } : {};
    const shard = universeOf(scope);
    const suffix = world ? '?universeId=' + scope.universeId : '';
    const readRules = async () => {
      const data = await staffApi('/api/admin/anticheat/rules' + suffix, { headers: shard });
      if ((data.universeId ?? undefined) !== scope.universeId) throw new Error(t('configuration.settings.unavailable'));
      return data;
    };
    const reset = t(world ? 'configuration.settings.use_global' : 'configuration.settings.use_default');
    const namedRule = key => ruleName(key) + ' · ' + (world ? world.name + ' #' + world.id : t('configuration.settings.global'));
    return loadPanel(target, readRules, ({ rules, opinions }, seen, reload) => {
      const allowed = can('security:manage');
      target.innerHTML = `${section(t('configuration.anticheat.rules'), dataTable({ caption: t('configuration.anticheat.rules_caption'), rows: rules, empty: '', columns: [
        { label: t('configuration.anticheat.rule'), html: (entry) => `<span class="row-title">${escapeHtml(ruleName(entry.rule.key))}</span><span class="row-note">${escapeHtml(t('configuration.anticheat.version', { version: entry.rule.version }))}</span>${world ? statusChip(t(entry.inherited ? 'configuration.settings.inherited' : 'configuration.settings.override'), entry.inherited ? '' : 'warn') : ''}${entry.isValid ? '' : statusChip(t('configuration.anticheat.invalid'), 'danger')}` },
        { label: t('configuration.anticheat.mode'), about: t('configuration.anticheat.mode_hint'), html: (entry) => statusChip(t(`configuration.anticheat.mode.${entry.rule.mode}`), MODE_TONES[entry.rule.mode]) },
        { label: t('configuration.anticheat.action'), value: (entry) => t(`configuration.anticheat.action.${entry.rule.action}`) },
        { label: t('configuration.anticheat.severity'), about: t('configuration.anticheat.severity_hint'), number: true, value: (entry) => formatNumber(entry.rule.severity) },
        { label: t('configuration.anticheat.window'), number: true, value: (entry) => t('configuration.hours', { count: entry.rule.windowHours }) },
        { label: t('configuration.actions'), html: (entry) => actions(
          allowed && actButton('edit', entry.rule.key, t('configuration.change'), ruleName(entry.rule.key)),
          allowed && (world ? !entry.inherited : !same(cheatValues(entry.rule), cheatValues(entry.default))) && actButton('reset', entry.rule.key, reset, ruleName(entry.rule.key)),
          actButton('history', entry.rule.key, t('configuration.history'), ruleName(entry.rule.key))
        ) }
      ] }), { text: t('configuration.anticheat.rules_text') })}
      ${section(t('configuration.anticheat.opinions'), `<p>${statusChip(t(`configuration.anticheat.opinions.${opinions.state}`), { on: 'good', misconfigured: 'danger' }[opinions.state] || '')}</p>${opinions.state === 'on' ? facts([[t('configuration.delivery.provider'), escapeHtml(opinions.provider)], [t('configuration.anticheat.model'), escapeHtml(opinions.model)], [t('configuration.anticheat.daily'), escapeHtml(formatNumber(opinions.dailyLimit))]]) : ''}`, { text: t('configuration.anticheat.opinions_text') })}`;
      const find = (key) => rules.find((entry) => entry.rule.key === key);
      wireActions(target, {
        edit: (key) => {
          const entry = find(key);
          let base = entry.rule.version;
          return changeSomething({
            title: namedRule(key), seen, command: true, reload, shard, seenOnShard: true, fields: cheatFields(entry), values: cheatValues(entry.rule),
            request: (values) => ({ path: `/api/admin/anticheat/rules/${key}`, method: 'PUT', body: {
              ...scope, expectedVersion: base, mode: values.mode, action: values.action, severity: values.severity, windowHours: values.windowHours, banHours: values.banHours ?? null,
              strongEvidence: values.strongEvidence ?? false, params: Object.fromEntries(entry.params.map(({ name }) => [name, values[`param_${name}`]]))
            } }),
            current: async () => { const { rule } = (await readRules()).rules.find((one) => one.rule.key === key); base = rule.version; return cheatValues(rule); },
            wrong: (error) => ({ window_hours: 'windowHours', ban_hours: 'banHours', strong_evidence: 'strongEvidence', needs_confirmation: 'action' }[error.code] || error.code)
          });
        },
        reset: (key) => {
          const entry = find(key);
          let base = entry.rule.version;
          const [now, usual] = [cheatValues(entry.rule), cheatValues(entry.default)];
          const fields = cheatFields(entry, true);
          return changeSomething({
            title: `${reset} · ${namedRule(key)}`, seen, command: true, reload, shard, seenOnShard: true,
            ...(world ? { text: t('configuration.anticheat.inheritance', { name: world.name }) } : {}),
            rows: [...(world ? [[t('configuration.settings.scope'), t('configuration.settings.override'), t('configuration.settings.inherited')]] : []),
              ...fields.filter(({ name }) => !same(now[name], usual[name])).map((field) => [field.label, showValue(field, now[field.name]), showValue(field, usual[field.name])])],
            request: () => ({ path: `/api/admin/anticheat/rules/${key}/reset`, body: { ...scope, expectedVersion: base, ...(world ? { expectedGlobalVersion: entry.default.version } : {}) } }),
            current: world ? null : async () => { const { rule } = (await readRules()).rules.find((one) => one.rule.key === key); base = rule.version; const values = cheatValues(rule); return Object.fromEntries(fields.map((field) => [field.label, showValue(field, values[field.name])])); }
          });
        },
        history: async (key) => {
          const entry = find(key);
          let versions;
          try { ({ versions } = await staffApi(`/api/admin/anticheat/rules/${key}/history${suffix}`, { headers: shard })); }
          catch (error) { return notify({ tone: 'danger', text: error.message }); }
          const fields = cheatFields(entry, true);
          const changed = (index) => {
            if (world && versions[index].change.isReset) return reset;
            const now = versions[index].rule;
            const old = versions[index + 1]?.rule || entry.default;
            if (!now) return t('configuration.anticheat.invalid');
            const [after, before] = [cheatValues(now), cheatValues(old)];
            return fields.filter(({ name }) => !same(after[name], before[name])).map((field) => `${field.label}: ${showValue(field, before[field.name])} → ${showValue(field, after[field.name])}`).join('\n') || t('configuration.none');
          };
          showDetails(t('configuration.settings.history_of', { name: namedRule(key) }), dataTable({ caption: t('configuration.settings.history_caption'), rows: versions, empty: t('configuration.settings.no_history'), columns: [
            { label: t('configuration.mcp.version'), number: true, value: ({ change }) => String(change.version) },
            { label: t('configuration.when'), value: ({ change }) => when(change.changedAtUnix) },
            { label: t('configuration.who'), value: ({ change }) => change.changedBy ? `#${change.changedBy}` : t('configuration.system') },
            { label: t('configuration.mcp.changes'), html: (one) => `<span class="long-text lines">${escapeHtml(changed(versions.indexOf(one)))}</span>` },
            { label: t('admin.field.reason'), value: ({ change }) => change.reason || '–' }
          ] }));
        }
      });
    }, shard);
  }

  function showTrials(target) {
    const load = () => {
      let number = 0;
      const page = shardPages({
        size: 50,
        at: (one) => one.foundAtUnix,
        load: async ({ from, limit, headers }) => listed(await staffApi(`/api/admin/anticheat/trials?limit=${limit}${from ? `&beforeId=${from}` : ''}`, { headers }), 'trials')
      });
      const show = () => loadPanel(target, () => page(number), ({ rows: trials, more, missing }) => {
      target.innerHTML = section(t('configuration.anticheat.trials'), `${missingShards(missing)}${dataTable({ caption: t('configuration.anticheat.trials_caption'), rows: trials, empty: t('configuration.anticheat.no_trials'), columns: [
        { label: t('configuration.when'), value: (one) => when(one.foundAtUnix) },
        { label: t('configuration.anticheat.rule'), html: (one) => `${escapeHtml(ruleName(one.ruleKey))}<span class="row-note">${escapeHtml(t('configuration.anticheat.version', { version: one.ruleVersion }))}</span>` },
        { label: t('configuration.anticheat.player'), value: (one) => `${one.username}${one.otherName ? ` – ${one.otherName}` : ''}` },
        { label: t('configuration.anticheat.would'), value: (one) => wordFor('configuration.anticheat.action', one.action) },
        { label: t('configuration.anticheat.severity'), number: true, value: (one) => formatNumber(one.severity) },
        { label: t('configuration.anticheat.evidence'), html: (one) => `<span class="long-text">${escapeHtml(detailText(one.evidence))}</span>` }
      ] })}${pageButtons(number, more)}`, { text: t('configuration.anticheat.trials_text') });
      wireActions(target, { first: () => load(), next: () => { number += 1; return show(); } });
      });
      return show();
    };
    return load();
  }

  // --- Shards -------------------------------------------------------------------------------------

  const MOVE_TONES = { done: 'good', cancelled: '' };
  /** The move in the address of the page is offered once, not after each reload. */
  let moveOffered = false;
  const readShards = () => staffApi('/api/admin/shards');
  const bytes = (count) => count === null || count === undefined ? '–' : new Intl.NumberFormat(language, { style: 'unit', unit: 'megabyte', maximumFractionDigits: 1 }).format(count / 1048576);
  const orDash = (value, show = formatNumber) => value === null || value === undefined ? '–' : show(value);

  registerView('shards', (root) => {
    const load = () => loadPanel(root, readShards, ({ shards, moves }, seen, reload) => {
      const busy = moves.some((move) => !MOVE_TONES[move.phase] && !['done', 'cancelled'].includes(move.phase));
      root.innerHTML = `${section(t('configuration.shards.title'), dataTable({ caption: t('configuration.shards.caption'), rows: shards, empty: '', columns: [
        { label: t('configuration.shards.shard'), html: (shard) => `<span class="row-title">${escapeHtml(shard.shardId)}</span>${shard.first ? statusChip(t('configuration.shards.first'), 'info') : ''} ${statusChip(t(`configuration.shards.state.${shard.state}`), shard.state === 'active' ? 'good' : 'warn')} ${shard.answering ? '' : statusChip(t('configuration.shards.silent'), 'danger')}` },
        { label: t('configuration.shards.universes'), value: (shard) => shard.universes?.map(({ name }) => name).join(', ') || '–' },
        { label: t('configuration.shards.players'), number: true, value: (shard) => orDash(shard.players) },
        { label: t('configuration.shards.latency'), number: true, value: (shard) => orDash(shard.latencyMs, (value) => t('configuration.shards.ms', { count: value })) },
        { label: t('configuration.shards.connections'), number: true, value: (shard) => orDash(shard.connections) },
        { label: t('configuration.shards.size'), number: true, value: (shard) => bytes(shard.databaseBytes) },
        { label: t('configuration.shards.late'), html: (shard) => shard.lateJobs ? statusChip(t('configuration.shards.late_jobs', { count: shard.lateJobs, wait: formatDuration(shard.oldestLateSeconds || 0) }), 'warn') : escapeHtml(orDash(shard.lateJobs)) },
        { label: t('configuration.shards.schema'), html: (shard) => `${escapeHtml(orDash(shard.migration?.applied, String))}${shard.migration?.pending ? ` ${statusChip(t('configuration.shards.pending', { count: shard.migration.pending }), 'warn')}` : ''}` },
        { label: t('configuration.actions'), html: (shard) => actions(
          actButton('drain', shard.shardId, t(shard.state === 'draining' ? 'configuration.shards.undrain' : 'configuration.shards.drain'), shard.shardId),
          actButton('schema', shard.shardId, t('configuration.shards.steps'), shard.shardId)
        ) }
      ] }), { text: t('configuration.shards.text'), action: `<button type="button" class="secondary compact-button" data-act="refresh">${icon('refresh')}${escapeHtml(t('configuration.refresh'))}</button>` })}
      ${section(t('configuration.shards.moves'), `${shards.length > 1 && !busy ? `<div class="button-row"><button type="button" class="secondary" data-act="move">${escapeHtml(t('configuration.shards.move'))}</button></div>` : ''}${dataTable({ caption: t('configuration.shards.moves_caption'), rows: moves, empty: t('configuration.shards.no_moves'), columns: [
        { label: t('configuration.shards.universe'), value: (move) => shards.flatMap(({ universes }) => universes || []).find(({ id }) => id === move.universeId)?.name || `#${move.universeId}` },
        { label: t('configuration.shards.way'), value: (move) => `${move.sourceShardId} → ${move.targetShardId}` },
        { label: t('configuration.shards.phase'), html: (move) => `${statusChip(wordFor('configuration.shards.phase', move.phase), MOVE_TONES[move.phase] ?? 'warn')}${move.lastError ? `<span class="row-note">${escapeHtml(move.lastError)}</span>` : ''}` },
        { label: t('configuration.shards.rows'), number: true, value: (move) => t('configuration.merge.of', { done: move.rowsCopied, total: move.rowsTotal }) },
        { label: t('configuration.shards.maintenance'), number: true, value: (move) => orDash(move.maintenanceSeconds, formatDuration) },
        { label: t('configuration.shards.requested'), value: (move) => shardTime(move.requestedAt) },
        { label: t('configuration.actions'), html: (move) => ['copying', 'freezing', 'verifying'].includes(move.phase) ? actButton('cancel', move.moveId, t('configuration.shards.cancel'), `#${move.moveId}`, 'danger') : '–' }
      ] })}`, { text: t('configuration.shards.moves_text') })}<div data-steps></div>`;
      const find = (id) => shards.find((shard) => shard.shardId === id);
      wireActions(root, {
        refresh: () => reload(),
        drain: (id) => {
          const draining = find(id).state !== 'draining';
          const word = (state) => t(`configuration.shards.state.${state}`);
          return changeSomething({
            title: `${t(draining ? 'configuration.shards.drain' : 'configuration.shards.undrain')}: ${id}`, text: t('configuration.shards.drain_text'), seen, command: true, reload,
            rows: [[id, word(find(id).state), word(draining ? 'draining' : 'active')]],
            request: () => ({ path: `/api/admin/shards/${encodeURIComponent(id)}/drain`, body: { draining } })
          });
        },
        schema: (id) => showSteps($('[data-steps]', root), id, reload),
        move: () => askMove({}),
        cancel: (id) => {
          const move = moves.find((one) => String(one.moveId) === id);
          return changeSomething({
            title: t('configuration.shards.cancel'), text: t('configuration.shards.cancel_text'), seen, command: true, reload, danger: true, confirm: t('configuration.shards.cancel'),
            rows: [[`#${id}`, wordFor('configuration.shards.phase', move.phase), t('configuration.shards.phase.cancelled')]], request: () => ({ path: `/api/admin/shards/moves/${id}/cancel` })
          });
        }
      });
      async function askMove(wanted) {
          // Not from the reports above: those do not know the newest universe yet.
          let universes;
          try { universes = (await readPlaces()).universes.filter(({ mergedInto }) => !mergedInto).map(({ id, name, shardId }) => [String(id), `${name} (${shardId})`]); }
          catch (error) { return notify({ tone: 'danger', text: error.message }); }
          const values = await askFields({
            title: t('configuration.shards.move'), text: t('configuration.shards.move_text'), confirm: t('configuration.next'), values: wanted,
            fields: [{ name: 'universeId', label: t('configuration.shards.universe'), type: 'choice', options: universes }, { name: 'targetShardId', label: t('configuration.shards.to'), type: 'choice', options: shards.filter(({ state }) => state === 'active').map(({ shardId }) => [shardId, shardId]) }]
          });
          if (!values) return;
          let plan;
          try { plan = await staffApi(`/api/admin/shards/move-plan?${new URLSearchParams(values)}`); }
          catch (error) { return notify({ tone: 'danger', text: error.message }); }
          if (plan.blockers.length) return showDetails(t('configuration.shards.blocked'), `<ul class="attention">${plan.blockers.map((blocker) => `<li>${statusChip(blocker.count ? formatNumber(blocker.count) : '!', 'danger')}<span>${escapeHtml(wordFor('configuration.shards.blocker', blocker.code))}${blocker.tables?.length ? ` <small>${escapeHtml(blocker.tables.join(', '))}</small>` : ''}</span></li>`).join('')}</ul>`);
          const name = universes.find(([key]) => key === values.universeId)[1];
          return changeSomething({
            title: t('configuration.shards.move'), text: t('configuration.shards.plan', { players: plan.players, rows: plan.rows }), seen, command: true, reload, confirm: t('configuration.shards.move'), danger: true,
            rows: [[name, plan.sourceShardId, plan.targetShardId]],
            request: () => ({ path: '/api/admin/shards/moves', body: { universeId: Number(values.universeId), targetShardId: values.targetShardId } })
          }, t('configuration.shards.move_started'));
      }
      // The page for merges sends staff here to move a universe first.
      const wanted = staffAddress().searchParams;
      if (wanted.has('move') && !moveOffered) {
        moveOffered = true;
        askMove({ universeId: wanted.get('move'), targetShardId: wanted.get('to') });
      }
    });
    return load();
  });
  /** Unix seconds or a text, whichever the server sends. */
  const shardTime = (value) => typeof value === 'number' ? when(value) : value ? formatDateTime(Date.parse(value)) : '–';

  function showSteps(target, shardId, reloadAll) {
    return loadPanel(target, () => staffApi(`/api/admin/shards/${encodeURIComponent(shardId)}/migrations`), ({ applied, pending, runs }, seen) => {
      const step = (rows, caption, empty) => dataTable({ caption, rows, empty, columns: [
        { label: t('configuration.shards.number'), number: true, value: (one) => String(one.version) },
        { label: t('configuration.name'), value: (one) => one.name },
        { label: t('configuration.when'), value: (one) => shardTime(one.appliedAt) }
      ] });
      // A server that has never answered: not the same as one with nothing to do.
      const known = applied !== null && pending !== null;
      target.innerHTML = section(t('configuration.shards.steps_of', { shard: shardId }), `${!known ? `<p class="callout">${escapeHtml(t('configuration.shards.steps_unknown'))}</p>` : pending.length ?`<div class="button-row"><button type="button" data-act="run">${escapeHtml(t('configuration.shards.run'))}</button></div>${step(pending, t('configuration.shards.pending_caption'), '')}` : `<p class="all-clear">${icon('check')}<span>${escapeHtml(t('configuration.shards.up_to_date'))}</span></p>`}
        ${runs.length ? dataTable({ caption: t('configuration.shards.runs'), rows: runs, empty: '', columns: [
          { label: t('configuration.shards.requested'), value: (run) => shardTime(run.requestedAt) },
          { label: t('configuration.payments.state'), html: (run) => `${statusChip(t(`configuration.shards.run.${run.state}`), { done: 'good', failed: 'danger' }[run.state] || 'warn')}${run.error ? `<span class="row-note">${escapeHtml(run.error)}</span>` : ''}` }
        ] }) : ''}${known ? `<details><summary>${escapeHtml(t('configuration.shards.applied', { count: applied.length }))}</summary>${step(applied, t('configuration.shards.applied_caption'), '')}</details>` : ''}`, { text: t('configuration.shards.steps_text') });
      const heading = $('h2', target);
      heading.tabIndex = -1;
      heading.focus();
      wireActions(target, {
        run: () => changeSomething({
          title: t('configuration.shards.run'), text: t('configuration.shards.steps_text'), seen, command: true, reload: reloadAll,
          rows: pending.map((one) => [`${one.version}`, t('configuration.shards.not_applied'), one.name]), request: () => ({ path: `/api/admin/shards/${encodeURIComponent(shardId)}/migrations/run` })
        }, t('configuration.shards.run_ordered'))
      });
    });
  }
