  // --- Overview ---------------------------------------------------------------

  /** Who this is, and what waits for them. Asked once for each page. */
  let waitingAnswer = null;
  const countAgain = () => { waitingAnswer = null; };
  const whatWaits = () => (waitingAnswer ||= staffApi('/api/admin/waiting').catch((error) => { countAgain(); throw error; }));

  const WAITING = [
    ['anticheatCases', 'overview.waiting.anticheat', '/anticheat', 'warn'],
    ['cases', 'overview.waiting.cases', '/reports', 'warn'],
    ['appeals', 'overview.waiting.appeals', '/appeals', 'warn'],
    ['privacyRequests', 'overview.waiting.privacy', '/privacy', 'warn'],
    ['mcpApprovals', 'overview.waiting.approvals', '/approvals', 'warn'],
    ['grants', 'overview.waiting.grants', '/payments?tab=given', 'warn'],
    ['fleetsStuck', 'overview.problem.fleets_stuck', '/repairs', 'danger'],
    ['refundsOwed', 'overview.waiting.refunds', '/repairs', 'danger'],
    ['ordersDelayed', 'overview.waiting.delayed', '/repairs', 'warn'],
    ['deadMessages', 'overview.problem.mail_dead', '/deliveries', 'danger']
  ];

  registerView('overview', async (root) => {
    if (!$('[data-refresh]', root)) loading(root, t('overview.loading'));
    countAgain();
    let waiting;
    let figures;
    try {
      [waiting, figures] = await Promise.all([whatWaits(), can('monitoring:read') ? staffApi('/api/admin/dashboard') : null]);
    } catch (error) { return failure(root, error); }
    const own = WAITING.filter(([name]) => waiting[name] !== null && waiting[name] !== undefined);
    const problems = [
      ...own.map(([name, key, path, tone]) => [waiting[name], key, tone, path]),
      ...(figures ? [
        [figures.incidentsOpen, 'overview.problem.incidents', 'danger', '/incidents'],
        [figures.tasks.failed, 'overview.problem.tasks_failed', 'danger', '/monitoring'],
        [figures.tasks.overdue, 'overview.problem.tasks_overdue', 'warn', '/monitoring'],
        [figures.fleets.overdue, 'overview.problem.fleets_overdue', 'warn'],
        [figures.orders.overdue, 'overview.problem.orders_overdue', 'warn'],
        // Counted above for those who can open the list.
        ...(waiting.fleetsStuck === null ? [[figures.fleets.stuck, 'overview.problem.fleets_stuck', 'danger']] : []),
        ...(waiting.refundsOwed === null ? [[figures.orders.refundsOwed, 'overview.waiting.refunds', 'danger']] : []),
        ...(waiting.cases === null ? [[figures.casesOpen, 'overview.problem.cases', 'warn']] : [])
      ] : [])
    ].filter(([count]) => count > 0).sort((a, b) => Number(b[2] === 'danger') - Number(a[2] === 'danger'));
    const text = ([count, key, , path]) => {
      const words = escapeHtml(t(key, { count }));
      return path && $$('.rail .nav-link').some(link => link.pathname === apiPrefix + path.split('?')[0]) ? `<a href="${escapeHtml(`${apiPrefix}${path}`)}">${words}</a>` : `<span>${words}</span>`;
    };
    const shortcuts = ['/players', '/universes', '/bots', '/settings', '/monitoring', '/approvals'];
    const links = shortcuts.map(path => $$('.rail .nav-link').find(link => link.pathname === apiPrefix + path))
      .filter(Boolean).map(link => `<a href="${escapeHtml(link.getAttribute('href'))}">${link.innerHTML}</a>`).join('');
    const attention = problems.length
      ? `<ul class="attention">${problems.map((entry) => `<li>${statusChip(formatNumber(entry[0]), entry[2])}${text(entry)}</li>`).join('')}</ul>`
      : own.length || figures ? `<p class="all-clear">${icon('check')}<span>${escapeHtml(t('overview.all_clear'))}</span></p>` : `<p>${escapeHtml(t('overview.no_figures'))}</p>`;
    const group = (title, entries) => `<section class="panel"><h2>${escapeHtml(t(title))}</h2><dl class="figures">${entries.map(([label, value, about]) => `<div><dt>${tipWord(escapeHtml(t(label)), about && tipText(about))}</dt><dd>${escapeHtml(formatNumber(value))}</dd></div>`).join('')}</dl></section>`;
    const view = waiting.view;
    const missing = [...new Set([...(waiting.unavailableShards || []), ...(figures?.unavailableShards || [])])];
    root.innerHTML = `${links ? `<nav class="overview-links" aria-label="${escapeHtml(t('admin.shortcuts'))}">${links}</nav>` : ''}${missing.length ? `<p class="callout" role="alert">${escapeHtml(t('configuration.shards_missing', { shards: missing.join(', ') }))}</p>` : ''}${view ? `<section class="callout"><p>${escapeHtml(t('overview.view', { time: formatDateTime(view.endsAtUnix * 1000) }))} <a href="${escapeHtml(`${apiPrefix}/players?id=${Number(view.playerId)}`)}"><span dir="auto">${escapeHtml(view.playerName)}</span></a></p></section>` : ''}<section class="panel"><div class="panel-heading"><h2>${escapeHtml(t('overview.attention'))}</h2><button type="button" class="secondary compact-button" data-refresh>${icon('refresh')}${escapeHtml(t('overview.refresh'))}</button></div>${attention}<p class="field-hint">${escapeHtml(t('overview.as_of', { time: formatDateTime(Date.now()) }))}</p></section>
      ${figures ? `<div class="columns overview-figures">${[
        group('overview.players', [['overview.players.all', figures.players], ['overview.players.online', figures.online, t('tooltips.players.online')], ['overview.players.active', figures.activeToday, t('tooltips.players.active')], ['overview.players.new', figures.registeredToday, t('tooltips.players.new')],['overview.players.banned', figures.banned]]),
        group('overview.game', [['overview.game.planets', figures.planets], ['overview.game.fleets', figures.fleets.inFlight]]),
        group('overview.work', [['overview.work.tasks', figures.tasks.waiting, t('tooltips.work.tasks')], ['overview.work.mail', figures.mail.waiting, t('tooltips.work.mail')], ['overview.work.orders', figures.orders.open, t('tooltips.work.orders')]])
      ].join('')}</div>` : ''}`;
    $('[data-refresh]', root).addEventListener('click', (event) => withButtonLock(event.currentTarget, () => views.get('overview').load(root)));
    finish(root);
  });

