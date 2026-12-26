
  // --- The state of the services ----------------------------------------------------

  const refreshButton = () => `<button type="button" class="secondary compact-button" data-act="refresh">${escapeHtml(t('overview.refresh'))}</button>`;
  const count = (value, tone) => value > 0 && tone ? statusChip(formatNumber(value), tone) : escapeHtml(orDash(value));
  const ago = (seconds) => seconds === null || seconds === undefined ? t('configuration.mcp.never') : t('watch.monitoring.ago', { time: formatDuration(seconds) });
  const megabytes = (bytes) => new Intl.NumberFormat(language, { style: 'unit', unit: 'megabyte', maximumFractionDigits: 0 }).format(bytes / 1e6);

  // A newer worker can report jobs this admin build hasn't seen yet.
  function scheduledTaskName(task) {
    const key = `watch.monitoring.job.${task}`;
    const label = Object.prototype.hasOwnProperty.call(texts, key) ? t(key) : t('watch.monitoring.other_task');
    return `${escapeHtml(label)}<code class="row-note long-text" dir="ltr">${escapeHtml(task)}</code>`;
  }

  function shardState(shard) {
    const title = t('watch.monitoring.server', { name: shard.shardId });
    if (!shard.answers) return section(title, `<p class="callout" role="alert">${escapeHtml(t('watch.monitoring.silent'))}</p>`);
    const { work, payments, antiabuse, deletion, database } = shard;
    return section(title, `${dataTable({ caption: t('watch.monitoring.work_caption', { name: shard.shardId }), rows: work, columns: [
      { label: t('watch.monitoring.kind'), value: (one) => wordFor('watch.monitoring.kind', one.kind) },
      { label: t('watch.monitoring.waiting'), number: true, value: (one) => formatNumber(one.waiting) },
      { label: t('watch.monitoring.late'), number: true, html: (one) => count(one.late, 'warn') },
      { label: t('watch.monitoring.oldest'), number: true, value: (one) => one.oldestLateSeconds ? formatDuration(one.oldestLateSeconds) : '–' },
      { label: t('watch.monitoring.failing'), number: true, html: (one) => count(one.failing, 'warn') },
      { label: t('watch.monitoring.dead'), number: true, html: (one) => count(one.dead, 'danger') },
      { label: t('watch.monitoring.dead_hour'), number: true, html: (one) => count(one.deadLastHour, 'danger') }
    ] })}${facts([
      [t('watch.monitoring.not_credited'), count(payments.paidNotCredited, 'danger')],
      [t('watch.monitoring.differences'), count(payments.differencesOpen, 'warn')],
      [t('watch.monitoring.reconciled'), escapeHtml(ago(payments.reconciledSecondsAgo))],
      [t('watch.monitoring.refunds_failed'), count(payments.refundsFailed, 'danger')],
      [t('watch.monitoring.antiabuse'), escapeHtml(ago(antiabuse.lagSeconds))],
      [t('watch.monitoring.findings'), count(antiabuse.findingsOpen)],
      [t('watch.monitoring.privacy_overdue'), count(shard.privacyRequestsOverdue, 'danger')],
      [t('watch.monitoring.retention'), escapeHtml(ago(shard.retentionSecondsAgo))],
      [t('watch.monitoring.deletion'), escapeHtml(ago(deletion.secondsAgo))],
      [t('watch.monitoring.deletion_failures'), count(deletion.failures, 'danger')],
      [t('watch.monitoring.connections'), escapeHtml(t('watch.monitoring.of', { used: formatNumber(database.connections), all: formatNumber(database.connectionsAllowed) }))],
      [t('watch.monitoring.size'), escapeHtml(megabytes(database.sizeBytes))]
    ])}`);
  }

  // Nothing can be changed here.
  registerView('monitoring', (root) => loadPanel(root, () => staffApi('/api/admin/monitoring'), ({ shards, tasks, unavailableShards = [] }, seen, reload) => {
    // With several servers each has tasks of its own.
    const several = tasks.some(({ shardId }) => shardId !== undefined);
    root.innerHTML = `<div class="toolbar"><p>${escapeHtml(t('watch.monitoring.text', { time: when(Date.now() / 1000) }))}</p>${refreshButton()}</div>
      ${shards.map(shardState).join('')}
      ${section(t('watch.monitoring.tasks'), `${unavailableShards.length ? `<p class="callout" role="alert">${escapeHtml(t('watch.monitoring.tasks_missing', { names: unavailableShards.join(', ') }))}</p>` : ''}${dataTable({ caption: t('watch.monitoring.tasks_caption'), rows: tasks, empty: t('watch.monitoring.no_tasks'), columns: [
        { label: t('watch.monitoring.task'), html: (task) => scheduledTaskName(task.task) },
        ...(several ? [{ label: t('configuration.shards.shard'), value: (task) => task.shardId }] : []),
        { label: t('watch.monitoring.waiting'), number: true, value: (task) => formatNumber(task.waiting) },
        { label: t('watch.monitoring.delay'), number: true, value: (task) => task.delaySeconds ? formatDuration(task.delaySeconds) : '–' },
        { label: t('watch.monitoring.failed'), number: true, html: (task) => count(task.failed, 'danger') },
        { label: t('watch.monitoring.last_done'), value: (task) => orDash(task.lastCompletedAtUnix, when) },
        { label: t('watch.monitoring.last_error'), html: (task) => task.lastError ? `<span class="long-text">${escapeHtml(task.lastError)}</span>` : '–' }
      ] })}`)}`;
    wireActions(root, { refresh: reload });
  }));

  // --- Statistics about players -------------------------------------------------------

  // Every answer to a period is about whole days, and what is about too few
  // people is withheld by the server (ANA-003). The page shows what it gets.
  registerView('statistics', (root) => loadPanel(root, serverNames, (servers) => {
    const periods = [7, 30, 90, 184];
    const asked = new URLSearchParams(window.location.search);
    const wanted = Number(asked.get('days'));
    const days = periods.includes(wanted) ? wanted : 30;
    const server = servers.includes(asked.get('shard')) ? asked.get('shard') : '';
    root.innerHTML = `<div class="toolbar">${serverChoice('statistics-server', servers, server, t('watch.statistics.all_servers'))}<label for="statistics-days">${escapeHtml(t('watch.statistics.period'))}<select id="statistics-days">${periods.map((one) => `<option value="${one}"${one === days ? ' selected' : ''}>${escapeHtml(t('watch.statistics.days', { count: one }))}</option>`).join('')}</select></label></div><div data-panel></div>`;
    const few = `<span class="muted">${escapeHtml(t('watch.statistics.few'))}</span>`;
    const people = (value) => value === null ? few : escapeHtml(formatNumber(value));
    const monthName = (month) => new Intl.DateTimeFormat(language, { month: 'long', year: 'numeric' }).format(new Date(`${month}-15T12:00:00`));
    const chosen = () => ({ days: $('#statistics-days', root).value, shard: $('#statistics-server', root)?.value || '' });
    const show = ({ days: period, shard } = chosen()) => loadPanel($('[data-panel]', root), () => staffApi(`/api/admin/analytics?days=${period}`, { headers: shard ? shardOf({ shardId: shard }) : {} }), (found) => {
      // Something else was chosen meanwhile, and its answer comes or is here.
      if (period !== chosen().days || shard !== chosen().shard) return;
      const missing = found.unavailableShards || [];
      const table = (key, rows, first) => section(t(`watch.statistics.${key}`), dataTable({ caption: t(`watch.statistics.${key}_caption`), rows, columns: [
        first,
        { label: t('watch.statistics.registrations'), number: true, value: (row) => formatNumber(row.registrations) },
        { label: t('watch.statistics.active'), number: true, html: (row) => people(row.active) }
      ] }));
      $('[data-panel]', root).innerHTML = `${missing.length ? `<p class="callout" role="alert">${escapeHtml(t('watch.statistics.incomplete', { names: missing.join(', ') }))}</p>` : ''}
        <div class="callout"><p>${escapeHtml(t('watch.statistics.consent'))}</p><p>${escapeHtml(t('watch.statistics.few_text', { count: found.smallestGroup }))}${servers.length > 1 && !shard ? ` ${escapeHtml(t('watch.statistics.sum_text'))}` : ''}</p></div>
        ${table('months', [...found.months].reverse(), { label: t('watch.statistics.month'), value: (row) => monthName(row.month) })}
        ${section(t('watch.statistics.retention'), dataTable({ caption: t('watch.statistics.retention_caption'), rows: found.retention, columns: [
          { label: t('watch.statistics.after'), value: (row) => t('watch.statistics.days', { count: row.days }) },
          { label: t('watch.statistics.registered'), number: true, html: (row) => people(row.registered) },
          { label: t('watch.statistics.returned'), number: true, html: (row) => people(row.returned) }
        ] }), { text: t('watch.statistics.retention_text') })}
        ${section(t('watch.statistics.features'), dataTable({ caption: t('watch.statistics.features_caption', { count: found.featureDays }), rows: found.features, empty: t('watch.statistics.no_features'), columns: [
          { label: t('watch.statistics.feature'), value: (row) => pretty(row.feature) },
          { label: t('watch.statistics.uses'), number: true, html: (row) => people(row.uses) }
        ] }))}
        ${found.pageViews?.length ? section(t('watch.statistics.views'), dataTable({ caption: t('watch.statistics.views_caption'), rows: found.pageViews, columns: [
          { label: t('watch.statistics.page'), value: (row) => pretty(row.page) },
          { label: t('watch.statistics.views'), number: true, value: (row) => formatNumber(row.views) }
        ] })) : ''}
        ${table('days_table', [...found.days].reverse(), { label: t('watch.statistics.day'), value: (row) => showDay(row.day) })}`;
    });
    $$('select', root).forEach((field) => field.addEventListener('change', () => {
      const address = new URL(window.location.href);
      Object.entries(chosen()).forEach(([name, value]) => value ? address.searchParams.set(name, value) : address.searchParams.delete(name));
      history.replaceState(null, '', address);
      show();
    }));
    show();
  }));

  // --- Incidents on the public status page ----------------------------------------------

  const INCIDENT_TONES = { detected: 'danger', investigating: 'warn', monitoring: 'info', resolved: 'good' };
  const SEVERITY_TONES = { low: '', medium: 'info', high: 'warn', critical: 'danger' };

  registerView('incidents', (root) => loadPanel(root, async () => (await staffApi('/api/admin/status')).incidents, (incidents, seen, reload) => {
    const writes = can('monitoring:write');
    const states = Object.keys(INCIDENT_TONES).map((state) => [state, t(`watch.incidents.state.${state}`)]);
    const severities = Object.keys(SEVERITY_TONES).map((severity) => [severity, t(`watch.incidents.severity.${severity}`)]);
    const fields = [
      { name: 'title', label: t('watch.incidents.name'), max: 200, hint: t('watch.incidents.public_hint') },
      { name: 'description', label: t('watch.incidents.description'), type: 'area', rows: 5, max: 4000, optional: true, hint: t('watch.incidents.public_hint') },
      { name: 'status', label: t('watch.incidents.state'), type: 'choice', options: states, hint: t('watch.incidents.state_hint') },
      { name: 'severity', label: t('watch.incidents.severity'), type: 'choice', options: severities, hint: t('watch.incidents.internal_hint') },
      { name: 'components', label: t('watch.incidents.components'), type: 'lines', optional: true, hint: t('watch.incidents.components_hint') }
    ];
    // As the status page of the players shows it.
    const preview = ({ title, description, status }) => `<section class="preview" aria-label="${escapeHtml(t('watch.incidents.preview'))}"><h3>${escapeHtml(t('watch.incidents.preview'))}</h3><div class="written"><strong dir="auto">${escapeHtml(title)}</strong> ${statusChip(t(`watch.incidents.state.${status}`), INCIDENT_TONES[status])}${description ? `<p dir="auto">${escapeHtml(description)}</p>` : ''}</div><p class="callout">${escapeHtml(t('watch.incidents.public_text'))}</p></section>`;
    const body = ({ description, components, ...values }) => ({ ...values, description: description || '', components: components || [] });
    const shared = { text: t('watch.incidents.form_text'), fields, preview, seen, reload, command: true, confirm: t('watch.incidents.publish') };
    root.innerHTML = section(t('watch.incidents.title'), dataTable({ caption: t('watch.incidents.caption'), rows: incidents, empty: t('watch.incidents.none'), columns: [
      { label: t('watch.incidents.name'), html: (one) => `<span dir="auto">${escapeHtml(one.title)}</span>${one.description ? `<span class="row-note" dir="auto">${escapeHtml(one.description)}</span>` : ''}` },
      { label: t('watch.incidents.state'), html: (one) => statusChip(t(`watch.incidents.state.${one.status}`), INCIDENT_TONES[one.status]) },
      { label: t('watch.incidents.severity'), html: (one) => `${statusChip(t(`watch.incidents.severity.${one.severity}`), SEVERITY_TONES[one.severity])}${one.components.length ? `<span class="row-note">${escapeHtml(one.components.join(', '))}</span>` : ''}` },
      { label: t('watch.incidents.started'), value: (one) => when(one.startedAtUnix) },
      { label: t('watch.incidents.ended'), value: (one) => orDash(one.endedAtUnix, when) },
      ...(writes ? [{ label: t('configuration.actions'), html: (one) => actButton('change', one.id, t('watch.incidents.change'), one.title) }] : [])
    ] }), { text: t('watch.incidents.text'), action: writes ? `<button type="button" class="secondary compact-button" data-act="create">${icon('plus')}${escapeHtml(t('watch.incidents.create'))}</button>` : '' });
    const values = ({ title, description, status, severity, components }) => ({ title, description: description || null, status, severity, components });
    wireActions(root, {
      create: () => changeSomething({
        ...shared, title: t('watch.incidents.create'), isNew: true,
        values: { title: '', description: null, status: 'investigating', severity: null, components: [] },
        request: (chosen) => ({ path: '/api/admin/status/incidents', body: body(chosen) })
      }, t('watch.incidents.published')),
      change: (id) => {
        const incident = incidents.find((one) => String(one.id) === id);
        return changeSomething({
          ...shared, title: t('watch.incidents.change'), values: values(incident),
          request: (chosen) => ({ path: `/api/admin/status/incidents/${Number(id)}`, method: 'PATCH', body: body(chosen) }),
          current: async () => values((await staffApi('/api/admin/status')).incidents.find((one) => one.id === incident.id))
        }, t('watch.incidents.published'));
      }
    });
  }));
