  // --- Fleets and orders that got stuck -------------------------------------------

  async function loadStuckFleets(target) {
    const again = () => loadStuckFleets(target);
    loading(target, t('people.stuck.loading'));
    let fleets;
    try { ({ fleets } = await staffApi('/api/admin/fleets/stuck')); }
    catch (error) { return failure(target, error, again); }
    target.innerHTML = dataTable({
      caption: t('people.stuck'), rows: fleets, empty: t('people.stuck.none'), columns: [
        { label: t('people.fleet'), value: (row) => `${pretty(row.missionType)} ${row.fleetId}` },
        { label: t('people.owner'), html: (row) => player(row.userId) },
        { label: t('people.universe'), value: (row) => String(row.universeId), number: true },
        { label: t('people.state'), html: (row) => `${escapeHtml(pretty(row.status))} ${statusChip(t('people.failed_tries', { count: numeric(row.failedAttempts) }), 'danger')}` },
        { label: t('people.next_try'), html: (row) => time(row.nextAttemptAtUnix) },
        { label: t('people.cargo'), html: (row) => costList(row.cargo) },
        { label: t('people.ships'), html: (row) => `<details><summary>${say('people.show')}</summary>${details(row.ships)}</details>` },
        { label: t('people.action'), html: (row) => row.marketListingId || row.treasuryAllianceId
          ? `${button('retry', t('people.retry'), { id: row.fleetId, about: String(row.fleetId) })}<p class="field-hint">${say('people.agreed')}</p>`
          : `<span class="button-row">${button('retry', t('people.retry'), { id: row.fleetId, about: String(row.fleetId) })}${button('send-home', t('people.send_home'), { id: row.fleetId, about: String(row.fleetId) })}</span>` }
      ]
    });
    const about = (id) => { const row = fleets.find((fleet) => String(fleet.fleetId) === id); return `${escapeHtml(`${pretty(row.missionType)} ${id}`)} &middot; ${player(row.userId)}`; };
    wireActions(target, {
      retry: async ({ dataset: { id } }) => {
        if (await change(`/api/admin/fleets/${id}/retry`, { title: t('people.retry.title', { id }), target: about(id), effect: t('people.retry.effect'), confirm: t('people.retry'), tone: '' })) { done(t('people.retry.done')); await again(); }
      },
      'send-home': async ({ dataset: { id } }) => {
        if (await change(`/api/admin/fleets/${id}/send-home`, { title: t('people.send_home.title', { id }), target: about(id), effect: t('people.send_home.effect'), confirm: t('people.send_home') })) { done(t('people.send_home.done')); await again(); }
      }
    });
    finish(target);
  }

  async function loadFailedOrders(target) {
    const again = () => loadFailedOrders(target);
    loading(target, t('people.failed.loading'));
    let orders;
    let delayed;
    try { ({ orders, delayed } = await staffApi('/api/admin/orders/failed')); }
    catch (error) { return failure(target, error, again); }
    target.innerHTML = `${orders.length >= 200 ? `<p class="callout">${say('people.failed.limit')}</p>` : ''}${dataTable({
      caption: t('people.failed'), rows: orders, empty: t('people.failed.none'), columns: [
        { label: t('people.item'), value: (row) => `${pretty(row.item)}${row.targetLevel ? ` ${row.targetLevel}` : ''}${row.quantity ? ` ${row.delivered ?? 0}/${row.quantity}` : ''}` },
        { label: t('people.owner'), html: (row) => player(row.userId) },
        { label: t('people.kind'), value: (row) => pretty(row.kind) },
        { label: t('people.failure'), html: (row) => row.failure ? written(row.failure) : nothing },
        { label: t('people.owed'), html: (row) => costList(row.owed) },
        { label: t('people.action'), html: (row) => row.refunded ? statusChip(t('people.refunded'), 'good') : button('refund', t('people.refund'), { id: row.orderId, value: row.kind, about: String(row.orderId) }) }
      ]
    })}${delayed ? `<h3>${say('people.delayed')}</h3><p class="field-hint">${say('people.delayed.text')}</p>${dataTable({
      caption: t('people.delayed'), rows: delayed, empty: t('people.delayed.none'), columns: [
        { label: t('people.item'), value: (row) => pretty(row.item) },
        { label: t('people.owner'), html: (row) => player(row.userId) },
        { label: t('people.kind'), value: (row) => pretty(row.kind) },
        { label: t('people.tries'), value: (row) => formatNumber(row.attempts), number: true },
        { label: t('people.next_try'), html: (row) => time(row.nextAttemptAtUnix) },
        { label: t('people.cause'), html: (row) => written(row.failure) }
      ]
    })}` : ''}`;
    wireActions(target, {
      refund: async ({ dataset: { id, value } }) => {
        const row = orders.find((order) => String(order.orderId) === id && order.kind === value);
        if (await change(`/api/admin/orders/${value}/${id}/refund`, { title: t('people.refund.title'), target: `${player(row.userId)} ${costList(row.owed)}`, effect: t('people.refund.effect'), confirm: t('people.refund') })) { done(t('people.refund.done')); await again(); }
      }
    });
    finish(target);
  }

  registerView('repairs', async (root) => {
    const loads = [];
    [['fleet:manage', '[data-fleets]', loadStuckFleets], ['game:resources', '[data-orders]', loadFailedOrders]].forEach(([permission, selector, load]) => {
      const part = $(selector, root);
      if (can(permission)) loads.push(load($('[data-list]', part)));
      else part.remove();
    });
    await Promise.all(loads);
    root.setAttribute('aria-busy', 'false');
  });

