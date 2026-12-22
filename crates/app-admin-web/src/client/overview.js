  // --- Overview ---------------------------------------------------------------

  registerView('overview', async (root) => {
    if (!can('monitoring:read')) {
      root.innerHTML = emptyState(t('overview.no_figures'));
      return finish(root);
    }
    loading(root, t('overview.loading'));
    let figures;
    try { figures = await staffApi('/api/admin/dashboard'); }
    catch (error) { return failure(root, error); }
    const { fleets, orders, tasks, mail } = figures;
    const problems = [
      [figures.incidentsOpen, 'overview.problem.incidents', 'danger'],
      [tasks.failed, 'overview.problem.tasks_failed', 'danger'],
      [tasks.overdue, 'overview.problem.tasks_overdue', 'warn'],
      [fleets.stuck, 'overview.problem.fleets_stuck', 'danger'],
      [fleets.overdue, 'overview.problem.fleets_overdue', 'warn'],
      [mail.dead, 'overview.problem.mail_dead', 'danger'],
      [orders.refundsOwed, 'overview.problem.refunds', 'danger'],
      [orders.overdue, 'overview.problem.orders_overdue', 'warn'],
      [figures.casesOpen, 'overview.problem.cases', 'warn']
    ].filter(([count]) => count > 0);
    const attention = problems.length
      ? `<ul class="attention">${problems.map(([count, key, tone]) => `<li>${statusChip(formatNumber(count), tone)}<span>${escapeHtml(t(key, { count }))}</span></li>`).join('')}</ul>`
      : `<p class="all-clear">${icon('check')}<span>${escapeHtml(t('overview.all_clear'))}</span></p>`;
    const group = (title, entries) => `<section class="panel"><h2>${escapeHtml(t(title))}</h2><dl class="figures">${entries.map(([label, value]) => `<div><dt>${escapeHtml(t(label))}</dt><dd>${escapeHtml(formatNumber(value))}</dd></div>`).join('')}</dl></section>`;
    root.innerHTML = `<section class="panel"><div class="panel-heading"><h2>${escapeHtml(t('overview.attention'))}</h2><button type="button" class="secondary compact-button" data-refresh>${icon('refresh')}${escapeHtml(t('overview.refresh'))}</button></div>${attention}<p class="field-hint">${escapeHtml(t('overview.as_of', { time: formatDateTime(Date.now()) }))}</p></section>
      <div class="columns overview-figures">${[
        group('overview.players', [['overview.players.all', figures.players], ['overview.players.online', figures.online], ['overview.players.active', figures.activeToday], ['overview.players.new', figures.registeredToday], ['overview.players.banned', figures.banned]]),
        group('overview.game', [['overview.game.planets', figures.planets], ['overview.game.fleets', fleets.inFlight]]),
        group('overview.work', [['overview.work.tasks', tasks.waiting], ['overview.work.mail', mail.waiting], ['overview.work.orders', orders.open]])
      ].join('')}</div>`;
    $('[data-refresh]', root).addEventListener('click', (event) => withButtonLock(event.currentTarget, () => views.get('overview').load(root)));
    finish(root);
  });

