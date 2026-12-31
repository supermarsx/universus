  // --- Payments ------------------------------------------------------------------

  const ORDER_STATES = ['created', 'pending', 'paid', 'failed', 'cancelled', 'expired', 'partly_refunded', 'refunded', 'disputed', 'chargeback_won', 'chargeback_lost'];
  const ORDER_TONES = { paid: 'good', chargeback_won: 'good', disputed: 'danger', chargeback_lost: 'danger', failed: 'danger', refunded: 'warn', partly_refunded: 'warn' };
  /** What a person should look at: codes, or one of them with a value. */
  const attentionWords = (list) => (list || []).map((one) => typeof one === 'string' ? wordFor('configuration.payments.why', one) : Object.entries(one).map(([code, value]) => `${wordFor('configuration.payments.why', code)}: ${value}`).join()).join(', ');
  /** The few values of a JSON object as text. */
  const detailText = (detail) => detail && typeof detail === 'object' ? Object.entries(detail).map(([name, value]) => `${pretty(name)}: ${typeof value === 'object' ? JSON.stringify(value) : value}`).join(', ') : detail || '';
  const orderState = (order) => statusChip(wordFor('configuration.payments.status', order.status), ORDER_TONES[order.status] || '');
  /** The number, and the name where the right allows it. */
  const buyer = ({ username, userId }) => username ? `<span class="row-title">${escapeHtml(username)}</span><span class="row-note">#${escapeHtml(userId)}</span>` : escapeHtml(`#${userId}`);
  const GATEWAYS = { stripe: 'Stripe', paypal: 'PayPal', adyen: 'Adyen', mollie: 'Mollie' };
  const gatewayName = (name) => GATEWAYS[name] || pretty(name);
  const when = (unix) => unix ? formatDateTime(unix * 1000) : '–';
  const darkMatter = (amount) => t('configuration.dark_matter', { count: amount });
  const matterPicture = amount => icon('darkMatter') + ' ' + escapeHtml(darkMatter(amount));

  function paymentGiftFacts({ gift, credited }) {
    if (!gift) return [];
    const delivery = gift.mode === 'direct' ? t('configuration.payments.gift_direct')
      : gift.redeemedAt ? t('configuration.payments.gift_redeemed') : t('configuration.payments.gift_unclaimed');
    const rows = [[t('configuration.payments.delivery'), escapeHtml(delivery)]];
    if (gift.userId) rows.push([t('configuration.payments.recipient'), buyer(gift)]);
    if (gift.redeemedAt) rows.push([t('configuration.payments.redeemed_at'), escapeHtml(when(gift.redeemedAt))]);
    rows.push([t('configuration.payments.credited'), matterPicture(credited)]);
    return rows;
  }

  registerView('payments', (root) => tabbedView(root, t('configuration.payments.title'), [
    { name: 'orders', title: t('configuration.payments.orders'), needs: ['payments:read'], load: showOrders },
    { name: 'reconciliation', title: t('configuration.payments.reconciliation'), needs: ['payments:reconcile'], load: showReconciliation },
    { name: 'packs', title: t('configuration.payments.packs'), needs: ['payments:read'], load: showPacks },
    { name: 'given', title: t('configuration.given'), needs: ['payments:read'], load: showGiven },
    { name: 'seller', title: t('configuration.payments.seller'), needs: ['payments:read'], load: showSeller }
  ]));

  function showOrders(target) {
    const query = staffAddress().searchParams;
    const wanted = query.get('order');
    const universeId = query.get('universe');
    const filter = { userId: '', reference: '', which: '', status: '' };
    target.innerHTML = `${section(t('configuration.payments.orders'), `<form class="toolbar" method="post" data-find novalidate>
      <label for="orders-reference">${escapeHtml(t('configuration.payments.reference'))}<input id="orders-reference" name="reference" maxlength="100" autocomplete="off"></label>
      <label for="orders-user">${escapeHtml(t('configuration.player_number'))}<input id="orders-user" name="userId" inputmode="numeric" pattern="[0-9]*" maxlength="10" autocomplete="off"></label>
      <label for="orders-which">${escapeHtml(t('configuration.payments.show'))}<select id="orders-which" name="which"><option value="">${escapeHtml(t('configuration.all'))}</option><option value="attention">${escapeHtml(t('configuration.payments.needs_attention'))}</option><option value="review">${escapeHtml(t('configuration.payments.waiting_review'))}</option></select></label>
      <label for="orders-status">${escapeHtml(t('configuration.payments.state'))}<select id="orders-status" name="status"><option value="">${escapeHtml(t('configuration.all'))}</option>${ORDER_STATES.map((state) => `<option value="${state}">${escapeHtml(t(`configuration.payments.status.${state}`))}</option>`).join('')}</select></label>
      <button type="submit" class="secondary">${escapeHtml(t('configuration.search'))}</button></form><div data-orders></div>`, { text: t('configuration.payments.orders_text') })}<div data-order></div>`;
    const list = $('[data-orders]', target);
    const load = () => {
      const query = new URLSearchParams();
      if (filter.reference) query.set('reference', filter.reference);
      if (filter.status) query.set('status', filter.status);
      if (filter.userId) query.set('userId', filter.userId);
      if (filter.which === 'attention') query.set('attention', 'true');
      if (filter.which === 'review') query.set('review', 'waiting');
      let number = 0;
      const page = shardPages({
        size: 50,
        at: (order) => order.createdAt,
        load: async ({ from, limit, headers }) => {
          query.set('limit', limit);
          if (from) query.set('before', from); else query.delete('before');
          return listed(await staffApi(`/api/admin/payments/orders?${query}`, { headers }), 'orders');
        }
      });
      const show = () => loadPanel(list, () => page(number), ({ rows: orders, more, missing }) => {
        list.innerHTML = `${missingShards(missing)}${dataTable({
          caption: t('configuration.payments.orders_caption'),
          rows: orders,
          empty: t('configuration.payments.no_orders'),
          columns: [
            { label: t('configuration.payments.reference'), html: (order) => `<code>${escapeHtml(order.reference)}</code>${order.isTest ? ` ${statusChip(t('configuration.payments.test'), 'info')}` : ''}` },
            { label: t('configuration.payments.player'), html: buyer },
            { label: t('configuration.payments.amount'), number: true, html: (order) => `${escapeHtml(formatMoney(order.amountMinor, order.currency))}<span class="row-note">${matterPicture(order.darkMatter)}</span>` },
            { label: t('configuration.payments.state'), html: (order) => `${orderState(order)}${order.attention?.length ? ` ${statusChip(t('configuration.payments.attention'), 'danger')}` : ''}${order.review === 'waiting' ? ` ${statusChip(t('configuration.payments.review_open'), 'warn')}` : ''}` },
            { label: t('configuration.payments.gateway'), value: (order) => gatewayName(order.provider) },
            { label: t('configuration.when'), value: (order) => when(order.createdAt) },
            { label: t('configuration.actions'), html: (order) => actButton('open', order.id, t('configuration.open'), order.reference) }
          ]
        })}${pageButtons(number, more)}`;
        wireActions(list, {
          open: (id) => showOrder($('[data-order]', target), orders.find((order) => String(order.id) === id), load),
          first: () => load(),
          next: () => { number += 1; return show(); }
        });
      });
      return show();
    };
    $('[data-find]', target).addEventListener('submit', (event) => {
      event.preventDefault();
      if (!validateForm(event.target)) return;
      Object.assign(filter, Object.fromEntries(new FormData(event.target)));
      load();
    });
    const loaded = load();
    if (/^\d+$/.test(wanted || '') && (universeId === null || /^[1-9]\d*$/.test(universeId))) {
      showOrder($('[data-order]', target), { id: wanted, universeId }, load);
    }
    return loaded;
  }

  /** Shards that did not answer. What they hold is missing in the list above. */
  const missingShards = (shards = []) => shards.length ? `<p class="callout" role="alert">${escapeHtml(t('configuration.shards_missing', { shards: shards.join(', ') }))}</p>` : '';

  function showOrder(target, row, reloadList) {
    // A linked support order is local to the universe's shard.
    const shard = row.shardId == null ? universeOf(row) : shardOf(row);
    return loadPanel(target, async () => { const { order, ...more } = await staffApi(`/api/admin/payments/orders/${row.id}`, { headers: shard }); return { ...order, ...more }; }, (order, seen, again) => {
      const reload = () => Promise.all([again(), reloadList()]);
      const money = (minor) => formatMoney(minor, order.currency);
      target.innerHTML = section(t('configuration.payments.order', { reference: order.reference }), `
        <p>${orderState(order)}${order.review === 'waiting' ? ` ${statusChip(t('configuration.payments.review_open'), 'warn')}` : ''}${order.isTest ? ` ${statusChip(t('configuration.payments.test'), 'info')}` : ''}${order.attention?.length ? ` ${statusChip(t('configuration.payments.attention'), 'danger')} ${escapeHtml(attentionWords(order.attention))}` : ''}</p>
        ${facts([
          [t('configuration.payments.amount'), escapeHtml(money(order.amountMinor))],
          [t('configuration.payments.content'), matterPicture(order.darkMatter)],
          [t('configuration.payments.buyer'), buyer(order)],
          ...paymentGiftFacts(order),
          [t('configuration.payments.pack'), escapeHtml(order.pack)],
          [t('configuration.payments.gateway'), escapeHtml(gatewayName(order.provider))],
          [t('configuration.payments.payment_id'), escapeHtml(order.paymentId || '–')],
          [t('configuration.payments.country'), escapeHtml(order.country || '–')],
          [t('configuration.payments.ordered'), escapeHtml(when(order.createdAt))],
          [t('configuration.payments.paid_at'), escapeHtml(when(order.paidAt))],
          [t('configuration.payments.can_refund'), escapeHtml(money(order.refundable))]
        ])}
        <div class="button-row">${order.review === 'waiting' && can('payments:refund') ? actButton('approve', order.id, t('configuration.payments.approve')) + actButton('reject', order.id, t('configuration.payments.reject'), '', 'danger') : ''}${can('payments:reconcile') ? actButton('check', order.id, t('configuration.payments.check')) : ''}${order.refundable > 0 && can('payments:refund') ? actButton('refund', order.id, t('configuration.payments.refund'), '', 'danger') : ''}</div>
        ${dataTable({ caption: t('configuration.payments.refunds'), rows: order.refunds, empty: t('configuration.payments.no_refunds'), columns: [
          { label: t('configuration.when'), value: (refund) => when(refund.createdAt) },
          { label: t('configuration.payments.amount'), number: true, value: (refund) => money(refund.amount) },
          { label: t('configuration.payments.state'), value: (refund) => wordFor('configuration.payments.refund_state', refund.state) },
          { label: t('admin.field.reason'), value: (refund) => refund.reason || '–' },
          { label: t('configuration.payments.error'), value: (refund) => refund.error || '–' }
        ] })}
        ${dataTable({ caption: t('configuration.payments.ledger'), rows: order.ledger, empty: t('configuration.payments.no_ledger'), columns: [
          { label: t('configuration.when'), value: (entry) => when(entry.createdAt) },
          { label: t('configuration.payments.booking'), value: (entry) => wordFor('configuration.payments.booking', entry.kind) },
          { label: t('configuration.payments.content'), number: true, value: (entry) => new Intl.NumberFormat(language, { signDisplay: 'exceptZero' }).format(entry.amount) },
          { label: t('configuration.payments.balance'), number: true, value: (entry) => formatNumber(entry.balanceAfter) }
        ] })}
        ${dataTable({ caption: t('configuration.payments.notices'), rows: order.notices, empty: t('configuration.payments.no_notices'), columns: [
          { label: t('configuration.when'), value: (notice) => when(notice.receivedAt) },
          { label: t('configuration.payments.notice'), html: (notice) => `<code>${escapeHtml(notice.key)}</code>` },
          { label: t('configuration.payments.arrivals'), number: true, value: (notice) => formatNumber(notice.arrivals) },
          { label: t('configuration.payments.outcome'), value: (notice) => wordFor('configuration.payments.outcome', notice.outcome) + (notice.error ? `: ${notice.error}` : '') }
        ] })}
        ${order.differences.length ? dataTable({ caption: t('configuration.payments.differences'), rows: order.differences, empty: '', columns: [
          { label: t('configuration.payments.difference'), value: (one) => wordFor('configuration.payments.kind', one.kind) },
          { label: t('configuration.payments.detail'), value: (one) => detailText(one.detail) },
          { label: t('configuration.payments.state'), value: (one) => t(one.open ? 'configuration.payments.still_open' : 'configuration.payments.settled') }
        ] }) : ''}`);
      const base = { seen, shard, seenOnShard: true, command: true, reload };
      const review = (approve) => () => changeSomething({
        ...base, title: t(approve ? 'configuration.payments.approve' : 'configuration.payments.reject'),
        text: t(approve ? 'configuration.payments.approve_text' : 'configuration.payments.reject_text'), danger: !approve,
        confirm: t(approve ? 'configuration.payments.approve' : 'configuration.payments.reject'),
        rows: [[order.reference, t('configuration.payments.review_open'), t(approve ? 'configuration.payments.approved' : 'configuration.payments.rejected')]],
        request: () => ({ path: `/api/admin/payments/orders/${order.id}/review`, body: { approve } })
      });
      wireActions(target, {
        approve: review(true),
        reject: review(false),
        check: () => changeSomething({
          ...base, title: t('configuration.payments.check'), text: t('configuration.payments.check_text'), confirm: t('configuration.payments.check'),
          rows: [[order.reference, wordFor('configuration.payments.status', order.status), t('configuration.payments.as_gateway')]],
          request: () => ({ path: `/api/admin/payments/orders/${order.id}/check` })
        }, t('configuration.payments.checked')),
        refund: () => changeSomething({
          ...base, title: t('configuration.payments.refund'), text: t('configuration.payments.refund_text'), confirm: t('configuration.payments.refund'), danger: true, isNew: true,
          fields: [{ name: 'amountMinor', label: t('configuration.payments.refund_amount', { currency: order.currency }), type: 'units', digits: currencyDigits(order.currency), currency: order.currency, min: 1, max: order.refundable, hint: t('configuration.payments.refund_hint', { amount: money(order.refundable) }) }],
          request: ({ amountMinor }) => ({ path: `/api/admin/payments/orders/${order.id}/refund`, body: { amountMinor } })
        }, t('configuration.payments.refund_sent'))
      });
      if (!row.reference && !row.universeId) return;
      const heading = $('h2', target);
      heading.tabIndex = -1;
      heading.focus();
    }, shard);
  }

  function showReconciliation(target) {
    return loadPanel(target, () => staffApi('/api/admin/payments/reconciliation'), (found, seen, reload) => {
      const open = found.differences.filter((one) => !one.resolvedAt);
      target.innerHTML = `${missingShards(found.unavailableShards)}${section(t('configuration.payments.differences'), `${found.waitingNotices ? `<p class="callout">${escapeHtml(t('configuration.payments.waiting_notices', { count: found.waitingNotices }))}</p>` : ''}${dataTable({
        caption: t('configuration.payments.differences_caption'), rows: found.differences, empty: t('configuration.payments.no_differences'), columns: [
          { label: t('configuration.payments.difference'), html: (one) => `<span class="row-title">${escapeHtml(wordFor('configuration.payments.kind', one.kind))}</span><span class="row-note">${escapeHtml(detailText(one.detail))}</span>` },
          { label: t('configuration.payments.gateway'), value: (one) => gatewayName(one.provider) },
          { label: t('configuration.payments.subject'), html: (one) => `<code>${escapeHtml(one.subject || '–')}</code>` },
          { label: t('configuration.payments.found'), value: (one) => when(one.foundAt) },
          { label: t('configuration.payments.state'), html: (one) => one.resolvedAt ? `${statusChip(t('configuration.payments.settled'), 'good')} ${escapeHtml(one.resolution || '')}` : statusChip(t('configuration.payments.still_open'), 'warn') },
          { label: t('configuration.actions'), html: (one) => one.resolvedAt ? '–' : actButton('resolve', one.id, t('configuration.payments.resolve'), one.subject || '') }
        ] })}`, { text: t('configuration.payments.differences_text') })}
      ${section(t('configuration.payments.runs'), dataTable({ caption: t('configuration.payments.runs_caption'), rows: found.runs, empty: t('configuration.payments.no_runs'), columns: [
        { label: t('configuration.payments.day'), value: (run) => run.day },
        { label: t('configuration.payments.gateway'), value: (run) => gatewayName(run.provider) },
        { label: t('configuration.payments.checked_orders'), number: true, value: (run) => formatNumber(run.checked) },
        { label: t('configuration.payments.completed_orders'), number: true, value: (run) => formatNumber(run.completed) },
        { label: t('configuration.payments.failed_orders'), number: true, value: (run) => formatNumber(run.failed) },
        { label: t('configuration.payments.state'), html: (run) => run.finished ? statusChip(t('configuration.payments.finished'), 'good') : statusChip(t('configuration.payments.running'), 'warn') }
      ] }))}
      ${section(t('configuration.payments.reports'), `<form class="stacked-form" method="post" data-report novalidate>
        <div class="field-grid"><div class="field"><label for="report-provider">${escapeHtml(t('configuration.payments.gateway'))}</label><select id="report-provider" name="provider" required aria-describedby="report-provider-error"><option value="" selected disabled>${escapeHtml(t('configuration.choose'))}</option>${['stripe', 'paypal', 'mollie', 'adyen'].map((name) => `<option value="${name}">${escapeHtml(gatewayName(name))}</option>`).join('')}</select><p class="field-error" id="report-provider-error" hidden></p></div>
        <div class="field"><label for="report-name">${escapeHtml(t('configuration.payments.report_name'))}</label><input id="report-name" name="name" required maxlength="200" autocomplete="off" aria-describedby="report-name-hint report-name-error"><p class="field-hint" id="report-name-hint">${escapeHtml(t('configuration.payments.report_hint'))}</p><p class="field-error" id="report-name-error" hidden></p></div></div>
        <div><button type="submit">${escapeHtml(t('configuration.payments.fetch_report'))}</button></div><p class="form-feedback" role="status"></p></form>${dataTable({ caption: t('configuration.payments.reports_caption'), rows: found.reports, empty: t('configuration.payments.no_reports'), columns: [
          { label: t('configuration.when'), value: (report) => when(report.importedAt) },
          { label: t('configuration.payments.gateway'), value: (report) => gatewayName(report.provider) },
          { label: t('configuration.payments.report_name'), html: (report) => `<span class="long-text">${escapeHtml(report.name)}</span>` },
          { label: t('configuration.payments.lines'), number: true, value: (report) => formatNumber(report.lines) },
          { label: t('configuration.payments.changed'), number: true, value: (report) => formatNumber(report.changed) },
          { label: t('configuration.payments.unknown'), number: true, value: (report) => formatNumber(report.unknown) }
        ] })}`, { text: t('configuration.payments.reports_text') })}`;
      const form = $('[data-report]', target);
      form.addEventListener('submit', (event) => {
        event.preventDefault();
        if (!validateForm(form)) return;
        submitForm(form, t('configuration.payments.fetching'), async () => {
          const done = await staffApi('/api/admin/payments/reports', { method: 'POST', body: jsonBody({ provider: form.elements.provider.value, name: form.elements.name.value.trim() }) });
          notify({ tone: 'good', text: t('configuration.payments.report_done', done) });
          await reload();
        });
      });
      wireActions(target, {
        resolve: (id) => {
          const one = open.find((difference) => String(difference.id) === id);
          return changeSomething({
            title: t('configuration.payments.resolve'), text: t('configuration.payments.resolve_text'), seen, shard: shardOf(one), command: true, reload, confirm: t('configuration.payments.resolve'),
            rows: [[wordFor('configuration.payments.kind', one.kind), t('configuration.payments.still_open'), t('configuration.payments.settled')]],
            request: () => ({ path: `/api/admin/payments/differences/${id}/resolve` })
          });
        }
      });
    });
  }

  // --- Dark Matter from staff ------------------------------------------------------

  const GRANT_TONES = { waiting: 'warn', refused: 'danger', done: 'good', approved: 'good' };

  /** What kind of gift it is, and which achievement, badge or reward. */
  function grantKind({ action, entry, change }) {
    const label = wordFor('configuration.given.action', action);
    if (change?.Reward?.SetEventEnabled) return t('configuration.timed.enable');
    if (change?.Reward?.CreateEvent) return t('configuration.timed.create');
    const gift = change?.ShopGrant;
    if (gift) {
      const name = gift.cosmetic ? t('configuration.shop.category.cosmetic') : wordFor('name.item', gift.code.replaceAll('-', '_'));
      const item = gift.snapshot;
      const effects = Object.entries(item?.effects || {}).map(entry => effectText(item, entry));
      return [label, name, item?.name, gift.code,
        item?.durationHours && t('configuration.hours', { count: item.durationHours }),
        ...effects, gift.planet_id && `${t('people.planet')} #${gift.planet_id}`].filter(Boolean).join(' · ');
    }
    return entry ? `${label}: ${entryName(action === 'player.badge' ? 'badge' : 'achievement', { code: entry })}` : label;
  }

  /** Who gets it, or what everybody can earn it with. */
  function grantFor({ player, change, action, entry, universeId }) {
    if (change?.ShopGrant) {
      return [player?.name, `#${change.ShopGrant.user_id}`, universeId && `${t('people.universe')} #${universeId}`].filter(Boolean).join(' · ');
    }
    if (player) return player.name || `#${player.id}`;
    const { Code: code, Reward: reward } = change || {};
    const event = reward?.CreateEvent || reward?.SetEventEnabled;
    if (event) return [t('people.universe') + ' #' + universeId, event.title || '#' + event.id,
      reward.CreateEvent && eventDeadline(event.endsAt), event.condition && eventConditionText(event.condition), event.playerIds?.join(', ')].filter(Boolean).join(' · ');
    const season = reward?.CreateSeason;
    return code ? `${t('configuration.code')}: ${code.code}`
      : season ? `${t('configuration.given.season')}: ${season.name}`
        : reward?.Achievement ? `${t('configuration.given.achievement')}: ${entry ? entryName('achievement', { code: entry }) : `#${reward.Achievement.id}`}` : wordFor('configuration.given.action', action);
  }

  function showGiven(target) {
    return loadPanel(target, () => staffApi('/api/admin/grants'), ({ grants, unavailableShards = [] }, seen, reload) => {
      const person = (one) => one ? `<bdi>${escapeHtml(one.name || `#${one.id}`)}</bdi>` : '–';
      const id = (grant) => `${grant.shardId ?? ''}/${grant.id}`;
      const decidable = (grant) => grant.state === 'waiting' && (!grant.own || grant.soleAdminMayApprove) && can('payments:refund') && can(grant.permission);
      target.innerHTML = `${missingShards(unavailableShards)}${section(t('configuration.given'), dataTable({ caption: t('configuration.given.caption'), rows: grants, empty: t('configuration.given.none'), columns: [
        { label: t('configuration.given.what'), html: (grant) => `${matterPicture(grant.darkMatter)}<span class="row-note">${escapeHtml(grantKind(grant))}${grant.openEnded ? `, ${escapeHtml(t('configuration.given.each'))}` : ''}</span>` },
        { label: t('configuration.given.for'), html: (grant) => `<bdi>${escapeHtml(grantFor(grant))}</bdi>` },
        { label: t('configuration.given.by'), html: (grant) => `${person(grant.requestedBy)}<span class="row-note">${escapeHtml(when(grant.createdAtUnix))}</span>` },
        { label: t('admin.field.reason'), html: (grant) => `<span class="long-text">${escapeHtml(grant.reason)}</span>` },
        { label: t('configuration.payments.state'), html: (grant) => `${statusChip(wordFor('configuration.given.state', grant.state), GRANT_TONES[grant.state] || '')}${grant.decidedBy ? `<span class="row-note">${person(grant.decidedBy)}, ${escapeHtml(when(grant.decidedAtUnix))}: ${escapeHtml(grant.decisionReason)}</span>` : ''}${grant.state === 'waiting' && grant.own ? `<span class="row-note">${escapeHtml(t(grant.soleAdminMayApprove ? 'configuration.given.sole_admin' : 'configuration.given.own'))}</span>` : ''}` },
        { label: t('configuration.actions'), html: (grant) => decidable(grant) ? actions(actButton('approve', id(grant), t('configuration.given.approve'), grantFor(grant)), grant.own ? '' : actButton('refuse', id(grant), t('configuration.given.refuse'), grantFor(grant), 'danger')) : '–' }
      ] }), { text: t('configuration.given.text') })}`;
      const decide = (approve) => (wanted) => {
        const grant = grants.find((one) => id(one) === wanted);
        const verdict = t(approve ? 'configuration.given.approve' : 'configuration.given.refuse');
        return changeSomething({
          title: `${verdict}: ${darkMatter(grant.darkMatter)}`, text: `${grantFor(grant)}. ${grant.reason}${grant.soleAdminMayApprove ? ' ' + t('configuration.given.sole_admin') : ''}`, shard: shardOf(grant), seen, command: true, reload, confirm: verdict, danger: !approve,
          rows: [[grantKind(grant), t('configuration.given.state.waiting'), t(approve ? 'configuration.given.state.approved' : 'configuration.given.state.refused')]],
          request: () => ({ path: `/api/admin/grants/${grant.id}/decision`, body: { approve } })
        });
      };
      wireActions(target, { approve: decide(true), refuse: decide(false) });
    });
  }

  const readShop = () => staffApi('/api/admin/payments/settings');

  function showPacks(target) {
    return loadPanel(target, readShop, ({ packs, limits }, seen, reload) => {
      const currencies = limits.map(({ currency }) => currency);
      const allowed = can('payments:prices');
      target.innerHTML = `${section(t('configuration.payments.packs'), dataTable({ caption: t('configuration.payments.packs_caption'), rows: packs, empty: t('configuration.payments.no_packs'), columns: [
        { label: t('configuration.payments.pack'), html: (pack) => productCell(pack.code, "pack", `<code>${escapeHtml(pack.code)}</code>`) },
        { label: t('configuration.payments.content'), number: true, html: (pack) => matterPicture(pack.darkMatter) },
        ...currencies.map((currency) => ({ label: currency, number: true, value: (pack) => pack.prices[currency] ? formatMoney(pack.prices[currency], currency) : '–' })),
        { label: t('configuration.payments.state'), html: (pack) => onSale(pack.active) },
        ...(allowed ? [{ label: t('configuration.actions'), html: (pack) => actButton('pack', pack.code, t('configuration.change'), pack.code) }] : [])
      ] }), { text: t('configuration.payments.packs_text'), action: allowed ? `<button type="button" class="secondary compact-button" data-act="new-pack">${escapeHtml(t('configuration.payments.new_pack'))}</button>` : '' })}
      ${section(t('configuration.payments.limits'), dataTable({ caption: t('configuration.payments.limits_caption'), rows: limits, empty: '', columns: [
        { label: t('configuration.payments.currency'), value: (limit) => limit.currency },
        { label: t('configuration.payments.daily'), number: true, value: (limit) => formatMoney(limit.dailyMinor, limit.currency) },
        { label: t('configuration.payments.monthly'), number: true, value: (limit) => formatMoney(limit.monthlyMinor, limit.currency) },
        { label: t('configuration.payments.review_above'), number: true, value: (limit) => formatMoney(limit.reviewAboveMinor, limit.currency) },
        ...(allowed ? [{ label: t('configuration.actions'), html: (limit) => actButton('limit', limit.currency, t('configuration.change'), limit.currency) }] : [])
      ] }), { text: t('configuration.payments.limits_text'), action: allowed ? `<button type="button" class="secondary compact-button" data-act="new-currency">${escapeHtml(t('configuration.payments.new_currency'))}</button>` : '' })}`;
      const flat = (pack) => ({ code: pack.code, darkMatter: pack.darkMatter, active: pack.active, ...Object.fromEntries(currencies.map((currency) => [currency, pack.prices[currency] ?? null])) });
      const packFields = [
        { name: 'darkMatter', label: t('configuration.payments.content'), type: 'whole', min: 1, max: 1000000 },
        ...currencies.map((currency) => ({ name: currency, label: t('configuration.payments.price_in', { currency }), type: 'units', digits: currencyDigits(currency), currency, min: 1, max: 99999999, optional: true, none: t('configuration.payments.not_sold') })),
        { name: 'active', label: t('configuration.payments.on_sale'), type: 'check' }
      ];
      const savePack = (code) => (values) => ({
        path: `/api/admin/payments/packs/${encodeURIComponent(code || values.code)}`, method: 'PUT',
        body: { darkMatter: values.darkMatter, active: values.active, prices: Object.fromEntries(currencies.filter((currency) => values[currency] !== null).map((currency) => [currency, values[currency]])) }
      });
      const limitFields = (currency) => [['dailyMinor', 'daily'], ['monthlyMinor', 'monthly'], ['reviewAboveMinor', 'review_above']].map(([name, key]) => ({ name, label: t(`configuration.payments.${key}`), type: 'units', digits: currencyDigits(currency), currency, min: 1, max: 99999999 }));
      const saveLimit = (currency) => ({ dailyMinor, monthlyMinor, reviewAboveMinor }) => ({ path: `/api/admin/payments/limits/${currency}`, method: 'PUT', body: { dailyMinor, monthlyMinor, reviewAboveMinor } });
      const wrongLimit = (error) => ({ monthly: 'monthlyMinor', daily: 'dailyMinor' }[error.code] || error.code);
      wireActions(target, {
        pack: (code) => changeSomething({
          title: `${t('configuration.payments.pack')}: ${code}`, seen, command: true, reload, fields: packFields, values: flat(packs.find((pack) => pack.code === code)), request: savePack(code),
          current: async () => flat((await readShop()).packs.find((pack) => pack.code === code))
        }),
        'new-pack': () => changeSomething({
          title: t('configuration.payments.new_pack'), seen, command: true, reload, isNew: true,
          fields: [{ name: 'code', label: t('configuration.code'), max: 40, hint: t('configuration.code_hint'), check: (code) => freeCode(code, packs) }, ...packFields],
          values: { darkMatter: null, active: false }, request: savePack('')
        }),
        limit: (currency) => {
          const pick = ({ dailyMinor, monthlyMinor, reviewAboveMinor }) => ({ dailyMinor, monthlyMinor, reviewAboveMinor });
          return changeSomething({
            title: `${t('configuration.payments.limits')}: ${currency}`, seen, command: true, reload, fields: limitFields(currency), values: pick(limits.find((limit) => limit.currency === currency)), request: saveLimit(currency),
            current: async () => pick((await readShop()).limits.find((limit) => limit.currency === currency)), wrong: wrongLimit
          });
        },
        'new-currency': async () => {
          const known = Intl.supportedValuesOf('currency').filter((code) => !currencies.includes(code));
          const names = new Intl.DisplayNames([language], { type: 'currency' });
          const currency = await choose(t('configuration.payments.new_currency'), t('configuration.payments.currency'), known.map((code) => [code, `${code} – ${names.of(code)}`]));
          if (!currency) return;
          return changeSomething({ title: `${t('configuration.payments.new_currency')}: ${currency}`, text: t('configuration.payments.new_currency_text'), seen, command: true, reload, isNew: true, fields: limitFields(currency), request: saveLimit(currency), wrong: wrongLimit });
        }
      });
    });
  }

  const onSale = (active) => statusChip(t(active ? 'configuration.payments.on_sale' : 'configuration.payments.off_sale'), active ? 'good' : '');
  /** A code that exists would be replaced, not created. */
  const freeCode = (code, known) => known.some((one) => one.code.toLowerCase() === code.toLowerCase()) ? t('configuration.code_taken') : '';

  const sellerFields = () => [
    { name: 'sellerName', label: t('configuration.payments.seller_name'), max: 200, optional: true },
    { name: 'sellerAddress', label: t('configuration.payments.seller_address'), type: 'area', max: 500, optional: true },
    { name: 'sellerContact', label: t('configuration.payments.seller_contact'), max: 200, optional: true },
    { name: 'sellerTaxId', label: t('configuration.payments.seller_tax'), max: 60, optional: true },
    { name: 'allowedCountries', label: t('configuration.payments.countries'), type: 'lines', optional: true, hint: t('configuration.payments.countries_hint'), check: (codes) => codes.every((code) => /^[A-Z]{2}$/.test(code)) ? '' : t('configuration.payments.countries_wrong') },
    { name: 'minimumAge', label: t('configuration.payments.minimum_age'), type: 'whole', min: 13, max: 21, optional: true },
    { name: 'termsVersion', label: t('configuration.payments.terms'), max: 40, optional: true, hint: t('configuration.payments.terms_hint') },
    { name: 'financialRetentionMonths', label: t('configuration.payments.retention'), type: 'whole', min: 1, max: 240, optional: true, hint: t('configuration.payments.retention_hint') }
  ];
  const sellerValues = ({ settings }) => ({ ...settings, allowedCountries: settings.allowedCountries || [] });
  const editSeller = (found, seen, reload, only = null) => {
    const wanted = sellerFields().filter(({ name }) => !only || only.includes(name));
    return changeSomething({
      title: only ? t('configuration.payments.retention') : t('configuration.payments.seller'), seen, command: true, reload, fields: wanted, values: sellerValues(found),
      request: (values) => {
        const all = { ...sellerValues(found), ...values };
        // No country is "not filled in", not "sold nowhere".
        return { path: '/api/admin/payments/settings', method: 'PUT', body: { ...all, allowedCountries: all.allowedCountries.length ? all.allowedCountries : null } };
      },
      current: async () => { found = await readShop(); return sellerValues(found); }
    });
  };

  function showSeller(target) {
    return loadPanel(target, readShop, (found, seen, reload) => {
      const values = sellerValues(found);
      target.innerHTML = `${section(t('configuration.payments.gateways'), dataTable({ caption: t('configuration.payments.gateways_caption'), rows: found.gateways, empty: t('configuration.payments.no_gateways'), columns: [
        { label: t('configuration.payments.gateway'), value: (gateway) => gatewayName(gateway.provider) },
        { label: t('configuration.payments.mode'), html: (gateway) => statusChip(wordFor('configuration.payments.mode', gateway.mode || 'off'), { live: 'good', test: 'info' }[gateway.mode] || '') },
        { label: t('configuration.payments.problem'), value: (gateway) => gateway.problem ? wordFor('configuration.payments.gateway_problem', gateway.problem) : '–' }
      ] }), { text: t('configuration.payments.gateways_text') })}
      ${section(t('configuration.payments.live'), found.missingForLive.length ? `<p>${escapeHtml(t('configuration.payments.missing'))}</p><ul class="missing-list">${found.missingForLive.map((name) => `<li>${statusChip('!', 'warn')}<span>${escapeHtml(wordFor('configuration.payments.missing', name))}</span></li>`).join('')}</ul>` : `<p class="all-clear">${icon('check')}<span>${escapeHtml(t('configuration.payments.complete'))}</span></p>`)}
      ${section(t('configuration.payments.seller'), facts(sellerFields().map((field) => [field.label, `<span class="long-text">${escapeHtml(showValue(field, values[field.name]))}</span>`])), { text: t('configuration.payments.seller_text'), action: can('payments:retention') ? `<button type="button" class="secondary compact-button" data-act="edit">${escapeHtml(t('configuration.change'))}</button>` : '' })}`;
      wireActions(target, { edit: () => editSeller(found, seen, reload) });
    });
  }

  // --- Shop: items, cosmetics, codes, sales, Matrix --------------------------------

  const COSMETIC_KINDS = ['ship_skin', 'building_skin', 'theme', 'decoration', 'badge', 'avatar'];
  // Each light effect is an existing, named art asset. Price, level, rarity
  // and availability can be edited. Its fixed style cannot be reassigned.
  const LIGHT_EFFECTS = new Set(['fleet_beam', 'defense_beam', 'dome_shield']);
  const RARITIES = ['common', 'rare', 'epic', 'legendary'];
  const readPromotions = () => staffApi('/api/admin/promotions');

  function productCell(code, category, content) {
    return `<span class="product-cell">${shopArt(code, category)}<span>${content}</span></span>`;
  }

  registerView('shop', (root) => tabbedView(root, t('configuration.shop.title'), [
    { name: 'items', title: t('configuration.shop.items'), needs: ['payments:read'], load: showItems },
    { name: 'cosmetics', title: t('configuration.shop.cosmetics'), needs: ['shop:analytics'], load: showCosmetics },
    { name: 'codes', title: t('configuration.shop.codes'), needs: ['shop:analytics'], load: showCodes },
    { name: 'sales', title: t('configuration.shop.sales'), needs: ['shop:analytics'], load: showSales },
    { name: 'matrix', title: t('configuration.shop.matrix'), needs: ['shop:analytics'], load: showMatrix },
    { name: 'purchases', title: t('configuration.shop.purchases'), needs: ['payments:read'], load: showPurchases }
  ]));

  // A resource pack gives amounts, everything else percents or counts.
  const effectName = (item, name) => item.category === 'resource_pack' ? t(`shell.resource.${name}`) : wordFor('configuration.shop.effect', name);
  const effectText = (item, [name, value]) => name === 'ad_free' ? t('configuration.shop.effect.ad_free') : `${effectName(item, name)}: ${formatNumber(value)}`;

  function showItems(target) {
    return loadPanel(target, readShop, ({ items }, seen, reload) => {
      const allowed = can('game:config');
      target.innerHTML = section(t('configuration.shop.items'), dataTable({ caption: t('configuration.shop.items_caption'), rows: items, empty: t('configuration.shop.no_items'), columns: [
        { label: t('configuration.shop.item'), html: (item) => productCell(item.code, item.category, `<code>${escapeHtml(item.code)}</code><span class="row-note">${escapeHtml(wordFor('configuration.shop.category', item.category))}</span>`) },
        { label: t('configuration.shop.price'), number: true, html: (item) => matterPicture(item.price) },
        { label: t('configuration.shop.duration'), number: true, value: (item) => item.durationHours ? t('configuration.hours', { count: item.durationHours }) : '–' },
        { label: t('configuration.shop.effects'), html: (item) => Object.entries(item.effects).map((entry) => `<span class="row-note">${escapeHtml(effectText(item, entry))}</span>`).join('') || '–' },
        { label: t('configuration.payments.state'), html: (item) => onSale(item.active) },
        ...(allowed ? [{ label: t('configuration.actions'), html: (item) => actButton('edit', item.code, t('configuration.change'), item.code) }] : [])
      ] }), { text: t('configuration.shop.items_text') });
      const flat = (item) => ({ price: item.price, durationHours: item.durationHours, active: item.active, ...Object.fromEntries(Object.entries(item.effects).map(([name, value]) => [`effect_${name}`, String(value)])) });
      wireActions(target, {
        edit: (code) => {
          const item = items.find((one) => one.code === code);
          const effects = Object.keys(item.effects);
          return changeSomething({
            title: `${t('configuration.shop.item')}: ${code}`, seen, command: true, reload, values: flat(item),
            fields: [
              { name: 'price', label: t('configuration.shop.price_dm'), type: 'whole', min: 1, max: 1000000 },
              ...(item.category === 'resource_pack' ? [] : [{ name: 'durationHours', label: t('configuration.shop.duration_hours'), type: 'whole', min: 1, max: 8760 }]),
              ...effects.map((name) => ({ name: `effect_${name}`, label: effectName(item, name), check: (value) => /^\d+(\.\d+)?$/.test(value) && Number(value) > 0 ? '' : t('configuration.settings.number') })),
              { name: 'active', label: t('configuration.payments.on_sale'), type: 'check' }
            ],
            request: (values) => ({
              path: `/api/admin/shop/items/${encodeURIComponent(code)}`, method: 'PATCH',
              body: { price: values.price, active: values.active, ...(values.durationHours === undefined ? {} : { durationHours: values.durationHours }), ...(effects.length ? { effects: Object.fromEntries(effects.map((name) => [name, Number(values[`effect_${name}`])])) } : {}) }
            }),
            current: async () => flat((await readShop()).items.find((one) => one.code === code))
          });
        }
      });
    });
  }

  const kindOptions = () => COSMETIC_KINDS.map((kind) => [kind, t(`configuration.shop.kind.${kind}`)]);
  const newButton = (allowed, act, label) => allowed ? `<button type="button" class="secondary compact-button" data-act="${act}">${icon('plus')}${escapeHtml(label)}</button>` : '';

  function avatarStock(item) {
    if (item.kind !== 'avatar') return '–';
    const used = t('configuration.shop.distributed', { amount: formatNumber(item.stockUsed ?? 0) });
    const left = item.stockLimit == null ? escapeHtml(t('configuration.unlimited'))
      : item.stockRemaining === 0 ? statusChip(t('configuration.shop.out_of_stock'), 'warn')
        : escapeHtml(t('configuration.shop.remaining', { amount: formatNumber(item.stockRemaining) }));
    return `${left}<span class="row-note">${escapeHtml(used)}${item.stockLimit == null ? '' : ' / ' + escapeHtml(formatNumber(item.stockLimit))}</span>`;
  }

  function showCosmetics(target) {
    return loadPanel(target, readPromotions, ({ cosmetics }, seen, reload) => {
      const allowed = can('shop:config');
      target.innerHTML = section(t('configuration.shop.cosmetics'), dataTable({ caption: t('configuration.shop.cosmetics_caption'), rows: cosmetics, empty: t('configuration.shop.no_cosmetics'), columns: [
        { label: t('configuration.name'), html: (one) => productCell(one.code, "cosmetic", `<span class="row-title">${escapeHtml(one.name)}</span><code>${escapeHtml(one.code)}</code>`) },
        { label: t('configuration.shop.kind'), value: (one) => t(`configuration.shop.kind.${one.kind}`) },
        { label: t('configuration.shop.rarity'), value: (one) => t(`configuration.shop.rarity.${one.rarity}`) },
        { label: t('configuration.shop.price'), number: true, html: (one) => one.price ? matterPicture(one.price) : '–' },
        { label: t('configuration.shop.avatar_stock'), html: avatarStock },
        { label: t('configuration.shop.matrix_level'), number: true, value: (one) => one.matrixLevel ? formatNumber(one.matrixLevel) : '–' },
        { label: t('configuration.payments.state'), html: (one) => onSale(one.active) },
        ...(allowed ? [{ label: t('configuration.actions'), html: (one) => actButton('edit', one.code, t('configuration.change'), one.name) }] : [])
      ] }), { text: t('configuration.shop.cosmetics_text'), action: newButton(allowed, 'create', t('configuration.shop.new_cosmetic')) });
      const pick = ({ kind, rarity, name, description, style, target: worn, price, matrixLevel, stockLimit, active }) => ({ kind, rarity, name, description: description || null, style, target: worn ?? null, price: price ?? null, matrixLevel: matrixLevel ?? null, stockLimit: stockLimit ?? null, active });
      const fields = (isNew, item) => [
        ...(isNew ? [{ name: 'code', label: t('configuration.code'), max: 60, hint: t('configuration.shop.slug_hint'), check: (code) => freeCode(code, cosmetics) }, { name: 'kind', label: t('configuration.shop.kind'), type: 'choice', options: kindOptions() }] : []),
        { name: 'name', label: t('configuration.name'), max: 80 },
        { name: 'description', label: t('configuration.description'), type: 'area', max: 300, optional: true },
        { name: 'rarity', label: t('configuration.shop.rarity'), type: 'choice', options: RARITIES.map((rarity) => [rarity, t(`configuration.shop.rarity.${rarity}`)]) },
        { name: 'style', label: t('configuration.shop.style'), max: 60, fixed: LIGHT_EFFECTS.has(item?.kind),
          hint: t(LIGHT_EFFECTS.has(item?.kind) ? 'configuration.shop.fixed_effect' : 'configuration.shop.style_hint') },
        ...(LIGHT_EFFECTS.has(item?.kind) ? [] : [
          { name: 'target', label: t('configuration.shop.target'), max: 40, optional: true, hint: t('configuration.shop.target_hint') }
        ]),
        { name: 'price', label: t('configuration.shop.price_dm'), type: 'whole', min: 1, max: 1000000, optional: true, none: t('configuration.payments.not_sold') },
        { name: 'matrixLevel', label: t('configuration.shop.matrix_level'), type: 'whole', min: 1, max: 10, optional: true },
        ...(isNew || item.kind === 'avatar' ? [{
          name: 'stockLimit', label: t('configuration.shop.stock_limit'), type: 'whole',
          min: Math.max(item?.stockUsed ?? 0, 1), max: 1000000000, optional: true,
          ...(isNew ? { onlyIf: ['kind', 'avatar'] } : {}),
          none: t('configuration.unlimited'),
          hint: t('configuration.shop.stock_hint', { amount: formatNumber(item?.stockUsed ?? 0) })
        }] : []),
        { name: 'active', label: t('configuration.shop.offered'), type: 'check' }
      ];
      const save = (known) => ({ code, ...values }) => ({ path: `/api/admin/promotions/cosmetics/${encodeURIComponent(known || code)}`, method: 'PUT', body: { ...values, description: values.description || '' } });
      wireActions(target, {
        create: () => changeSomething({ title: t('configuration.shop.new_cosmetic'), seen, command: true, reload, isNew: true, fields: fields(true), values: { active: false }, request: save('') }),
        edit: (code) => {
          const cosmetic = cosmetics.find((one) => one.code === code);
          return changeSomething({
            title: `${t('configuration.change')}: ${cosmetic.name}`, seen, command: true, reload, fields: fields(false, cosmetic), values: pick(cosmetic),
            request: (values) => save(code)({ kind: cosmetic.kind, ...values,
              ...(LIGHT_EFFECTS.has(cosmetic.kind) ? { style: cosmetic.code, target: null } : {}) }),
            current: async () => pick((await readPromotions()).cosmetics.find((one) => one.code === code))
          });
        }
      });
    });
  }

  /** What a code can give. Each of them has fields of its own. */
  const codeVariant = (code) => code.kind === 'fixed' && code.currency ? `fixed:${code.currency}` : ['percent', 'fixed'].includes(code.kind) ? `${code.kind}:${code.area}` : code.kind;

  function showCodes(target) {
    return loadPanel(target, async () => ({ ...await readPromotions(), shop: can('payments:read') ? await readShop() : { items: [], packs: [], limits: [] } }), ({ codes, cosmetics, attemptsPerHour, codePolicy, shop }, seen, reload) => {
      const allowed = can('shop:config');
      const prices = can('payments:prices');
      const gives = (code) => code.kind === 'percent' ? t(code.area === 'payment' ? 'configuration.shop.percent_payment' : 'configuration.shop.percent_shop', { percent: code.percent })
        : code.kind === 'fixed' ? t('configuration.shop.amount_off', { amount: code.currency ? formatMoney(code.amount, code.currency) : darkMatter(code.amount) })
          : code.kind === 'dark_matter' ? darkMatter(code.amount) : code.reward;
      target.innerHTML = section(t('configuration.shop.codes'), `<p>${escapeHtml(t('configuration.shop.attempts_now', { count: attemptsPerHour }))} ${allowed ? actButton('attempts', '', t('configuration.change'), t('configuration.shop.attempts')) : ''}</p>${dataTable({ caption: t('configuration.shop.codes_caption'), rows: codes, empty: t('configuration.shop.no_codes'), columns: [
        { label: t('configuration.code'), html: (code) => `<code>${escapeHtml(code.code)}</code><span class="row-note">${escapeHtml(code.description)}</span>` },
        { label: t('configuration.shop.gives'), html: code => productCell(code.reward || ':code', code.kind, escapeHtml(gives(code))) },
        { label: t('configuration.shop.period'), value: (code) => `${when(code.startsAt)} – ${when(code.endsAt)}` },
        { label: t('configuration.shop.uses'), number: true, value: (code) => `${formatNumber(code.uses)}${code.maxUses ? ` / ${formatNumber(code.maxUses)}` : ''}${code.reserved ? ` (${t('configuration.shop.reserved', { count: code.reserved })})` : ''}` },
        { label: t('configuration.payments.state'), html: (code) => activeNow(code) },
        ...(allowed || prices ? [{ label: t('configuration.actions'), html: (code) => (code.area === 'payment' ? prices : allowed) ? actButton('edit', code.code, t('configuration.change'), code.code) : '–' }] : [])
      ] })}`, { text: t('configuration.shop.codes_text'), action: newButton(allowed || prices, 'create', t('configuration.shop.new_code')) });
      const fields = (variant, isNew) => {
        const [kind, area] = variant.split(':');
        const isMoney = kind === 'fixed' && area !== 'shop';
        const forPayments = isMoney || area === 'payment';
        const own = {
          percent: () => [{ name: 'percent', label: t('configuration.shop.percent'), type: 'whole', min: 1, max: forPayments ? 99 : 100 }],
          fixed: () => [isMoney ? { name: 'amount', label: t('configuration.shop.off_in', { currency: area }), type: 'units', digits: currencyDigits(area), currency: area, min: 1, max: 99999999 } : { name: 'amount', label: t('configuration.shop.off_dm'), type: 'whole', min: 1, max: 1000000 }],
          dark_matter: () => [{ name: 'amount', label: t('configuration.shop.gift_dm'), type: 'whole', min: 1, max: 100000 }],
          cosmetic: () => [{ name: 'reward', label: t('configuration.shop.reward'), type: 'choice', options: cosmetics.map((one) => [one.code, one.name]) }],
          booster: () => [{ name: 'reward', label: t('configuration.shop.reward'), type: shop.items.length ? 'choice' : 'text', options: shop.items.filter((item) => item.active && item.category !== 'resource_pack').map((item) => [item.code, item.code]) }]
        }[kind]();
        return [
          ...(isNew ? [{ name: 'code', label: t('configuration.code'), max: 40, hint: t('configuration.shop.code_hint'), check: (code) => freeCode(code, codes) }] : []),
          ...own,
          ...(area ? [{ name: 'items', label: t('configuration.shop.only_for'), type: 'lines', optional: true, hint: t(forPayments ? 'configuration.shop.only_packs' : 'configuration.shop.only_items'), none: t('configuration.shop.everything') }] : []),
          ...(area && !forPayments ? [{ name: 'allowFree', label: t('configuration.shop.allow_free'), type: 'check' }] : []),
          { name: 'description', label: t('configuration.shop.shown_text'), max: 200, optional: true },
          { name: 'isPublic', label: t('configuration.shop.is_public'), type: 'check', hint: t('configuration.shop.public_hint') },
          { name: 'startsAt', label: t('configuration.starts'), type: 'time' },
          { name: 'endsAt', label: t('configuration.ends'), type: 'time' },
          { name: 'maxUses', label: t('configuration.shop.max_uses'), type: 'whole', min: 1, max: 1000000, optional: true, none: t('configuration.unlimited') },
          { name: 'maxUsesPerPlayer', label: t('configuration.shop.max_per_player'), type: 'whole', min: 1, max: 1000 },
          { name: 'active', label: t('configuration.shop.active'), type: 'check' }
        ];
      };
      const flat = (code) => ({ ...code, items: code.items || [], description: code.description || null });
      const save = (variant, known) => ({ code, ...values }) => {
        const [kind, area] = variant.split(':');
        const isMoney = kind === 'fixed' && area !== 'shop';
        return {
          path: `/api/admin/${isMoney || area === 'payment' ? 'payments' : 'promotions'}/codes/${encodeURIComponent(known || code)}`, method: 'PUT',
          body: { ...values, kind, area: area ? (isMoney || area === 'payment' ? 'payment' : 'shop') : null, currency: isMoney ? area : null, items: values.items?.length ? values.items : null, description: values.description || '' }
        };
      };
      wireActions(target, {
        create: async () => {
          const variant = await choose(t('configuration.shop.new_code'), t('configuration.shop.gives'), [
            ...(allowed ? [['percent:shop', t('configuration.shop.variant.percent_shop')], ['fixed:shop', t('configuration.shop.variant.fixed_shop')]] : []),
            ...(prices ? [['percent:payment', t('configuration.shop.variant.percent_payment')], ...shop.limits.map(({ currency }) => [`fixed:${currency}`, t('configuration.shop.variant.fixed_payment', { currency })])] : []),
            ...(allowed ? [['dark_matter', t('configuration.shop.variant.dark_matter')], ['cosmetic', t('configuration.shop.variant.cosmetic')], ['booster', t('configuration.shop.variant.booster')]] : [])
          ]);
          if (!variant) return;
          const now = Math.floor(Date.now() / 60000) * 60;
          return changeSomething({ title: t('configuration.shop.new_code'), seen, command: true, reload, isNew: true, fields: fields(variant, true), values: { startsAt: now, endsAt: now + 7 * 86400, maxUsesPerPlayer: 1, active: false, items: [] }, request: save(variant, '') });
        },
        edit: (known) => {
          const code = codes.find((one) => one.code === known);
          const variant = codeVariant(code);
          return changeSomething({
            title: `${t('configuration.code')}: ${known}`, seen, command: true, reload, fields: fields(variant, false), values: flat(code), request: save(variant, known),
            current: async () => flat((await readPromotions()).codes.find((one) => one.code === known))
          });
        },
        attempts: () => changeSomething({
          title: t('configuration.shop.attempts'), text: t('configuration.shop.attempts_text'), seen, command: true, reload,
          fields: [
            ['attemptsPerHour', t('configuration.shop.attempts'), 1, 100], ['lockThreshold', t('configuration.shop.threshold'), 1, 1000],
            ['lockHours', t('configuration.shop.lock_hours'), 1, 144], ['maxLockHours', t('configuration.shop.lock_cap'), 1, 144],
            ['newAccountDays', t('configuration.shop.new_account_days'), 0, 365]
          ].map(([name, label, min, max]) => ({ name, label, type: 'whole', min, max })),
          values: codePolicy || { attemptsPerHour },
          request: (values) => ({ path: '/api/admin/promotions/attempts', method: 'PUT', body: values }),
          current: async () => (await readPromotions()).codePolicy
        })
      });
    });
  }

  function activeNow({ active, startsAt, endsAt }) {
    const now = Date.now() / 1000;
    if (!active) return statusChip(t('configuration.shop.state.off'));
    if (now < startsAt) return statusChip(t('configuration.shop.state.planned'), 'info');
    if (endsAt && now >= endsAt) return statusChip(t('configuration.shop.state.over'));
    return statusChip(t('configuration.shop.state.running'), 'good');
  }

  function showSales(target) {
    return loadPanel(target, async () => ({ ...await readPromotions(), shop: can('payments:read') ? await readShop() : { items: [], packs: [] } }), ({ sales, cosmetics, shop }, seen, reload) => {
      const allowed = can('shop:config');
      const prices = can('payments:prices');
      const price = (sale, amount) => sale.currency ? formatMoney(amount, sale.currency) : darkMatter(amount);
      target.innerHTML = section(t('configuration.shop.sales'), dataTable({ caption: t('configuration.shop.sales_caption'), rows: sales, empty: t('configuration.shop.no_sales'), columns: [
        { label: t('configuration.shop.item'), html: (sale) => productCell(sale.code, sale.type, `<code>${escapeHtml(sale.code)}</code><span class="row-note">${escapeHtml(t(`configuration.shop.sale_of.${sale.type}`))}</span>`) },
        { label: t('configuration.shop.sale_price'), number: true, value: (sale) => price(sale, sale.price) },
        { label: t('configuration.shop.period'), value: (sale) => `${when(sale.startsAt)} – ${when(sale.endsAt)}` },
        { label: t('configuration.shop.sold'), number: true, value: (sale) => `${formatNumber(sale.sold)}${sale.stock ? ` / ${formatNumber(sale.stock)}` : ''}` },
        { label: t('configuration.payments.state'), html: (sale) => activeNow(sale) },
        ...(allowed || prices ? [{ label: t('configuration.actions'), html: (sale) => (sale.type === 'pack' ? prices : allowed) ? actButton('edit', sale.saleId, t('configuration.change'), sale.code) : '–' }] : [])
      ] }), { text: t('configuration.shop.sales_text'), action: newButton(allowed || prices,'create', t('configuration.shop.new_sale')) });
      const fields = (currency) => [
        currency ? { name: 'price', label: t('configuration.payments.price_in', { currency }), type: 'units', digits: currencyDigits(currency), currency, min: 1, max: 99999999 } : { name: 'price', label: t('configuration.shop.price_dm'), type: 'whole', min: 1, max: 1000000 },
        { name: 'startsAt', label: t('configuration.starts'), type: 'time' },
        { name: 'endsAt', label: t('configuration.ends'), type: 'time' },
        { name: 'stock', label: t('configuration.shop.stock'), type: 'whole', min: 1, max: 1000000, optional: true, none: t('configuration.unlimited') },
        { name: 'active', label: t('configuration.shop.active'), type: 'check' }
      ];
      const pick = ({ price: amount, startsAt, endsAt, stock, active }) => ({ price: amount, startsAt, endsAt, stock: stock ?? null, active });
      const things = [
        ...(allowed ? shop.items : []).map((item) => [`item:${item.code}:`, `${item.code} (${darkMatter(item.price)})`]),
        ...(allowed ? cosmetics : []).filter((one) => one.price).map((one) => [`cosmetic:${one.code}:`, `${one.name} (${darkMatter(one.price)})`]),
        ...(prices ? shop.packs : []).flatMap((pack) => Object.entries(pack.prices).map(([currency, amount]) => [`pack:${pack.code}:${currency}`, `${pack.code} (${formatMoney(amount, currency)})`]))
      ];
      wireActions(target, {
        create: async () => {
          const thing = await choose(t('configuration.shop.new_sale'), t('configuration.shop.item'), things);
          if (!thing) return;
          const [type, code, currency] = thing.split(':');
          const now = Math.floor(Date.now() / 60000) * 60;
          return changeSomething({
            title: `${t('configuration.shop.new_sale')}: ${code}`, text: t('configuration.shop.regular', { price: things.find(([key]) => key === thing)[1] }), seen, command: true, reload, isNew: true, fields: fields(currency), values: { startsAt: now, endsAt: now + 7 * 86400, active: false },
            request: (values) => ({ path: `/api/admin/${type === 'pack' ? 'payments' : 'promotions'}/sales`, body: { type, code, currency: currency || null, ...values } })
          });
        },
        edit: (id) => {
          const sale = sales.find((one) => String(one.saleId) === id);
          return changeSomething({
            title: `${t('configuration.shop.sale')}: ${sale.code}`, seen, command: true, reload, fields: fields(sale.currency), values: pick(sale),
            request: (values) => ({ path: `/api/admin/${sale.type === 'pack' ? 'payments' : 'promotions'}/sales/${id}`, method: 'PUT', body: { type: sale.type, code: sale.code, currency: sale.currency ?? null, ...values } }),
            current: async () => pick((await readPromotions()).sales.find((one) => String(one.saleId) === id))
          });
        }
      });
    });
  }

  function showMatrix(target) {
    return loadPanel(target, async () => ({ ...await readPromotions(), shop: can('payments:read') ? await readShop() : { items: [] } }), ({ matrix, cosmetics, shop }, seen, reload) => {
      const allowed = can('shop:config');
      const reward = (level) => level.cosmetic ? cosmetics.find((one) => one.code === level.cosmetic)?.name || level.cosmetic : level.booster || t('configuration.none');
      target.innerHTML = section(t('configuration.shop.matrix'), `${facts(matrix.sources.map((source) => [t(`configuration.shop.source.${source.source}`), escapeHtml(t(source.source === 'visit' ? 'configuration.shop.points_a_visit' : 'configuration.shop.points_per', { count: source.points, per: source.per }))]))}${dataTable({ caption: t('configuration.shop.matrix_caption'), rows: matrix.levels, empty: '', columns: [
        { label: t('configuration.shop.level'), value: (level) => formatNumber(level.level) },
        { label: t('configuration.shop.points'), number: true, value: (level) => formatNumber(level.points) },
        { label: t('configuration.shop.reward'), html: level => level.cosmetic || level.booster ? productCell(level.cosmetic || level.booster, level.cosmetic ? 'cosmetic' : 'booster', escapeHtml(reward(level))) : escapeHtml(reward(level)) }
      ] })}`, { text: t('configuration.shop.matrix_text'), action: allowed ? `<button type="button" class="secondary compact-button" data-act="edit">${escapeHtml(t('configuration.change'))}</button>` : '' });
      const boosters = shop.items.filter((item) => item.active && item.category === 'booster' && item.durationHours <= 72);
      const rewards = [
        ...cosmetics.map((one) => [`cosmetic:${one.code}`, one.name]),
        ...[...new Set([...boosters.map(({ code }) => code), ...matrix.levels.map(({ booster }) => booster).filter(Boolean)])].map((code) => [`booster:${code}`, code])
      ];
      const flat = ({ sources, levels }) => ({ sources, levels: levels.map(({ level, points, cosmetic, booster }) => ({ level, points, reward: cosmetic ? `cosmetic:${cosmetic}` : booster ? `booster:${booster}` : null })) });
      wireActions(target, {
        edit: () => changeSomething({
          title: t('configuration.shop.matrix'), text: t('configuration.shop.matrix_rules'), seen, command: true, reload, values: flat(matrix),
          fields: [
            { name: 'sources', label: t('configuration.shop.sources'), type: 'table', fixed: true, rowTitle: ({ source }) => t(`configuration.shop.source.${source}`), showRow: ({ source, points, per }) => `${t(`configuration.shop.source.${source}`)}: ${t('configuration.shop.points_per', { count: points, per })}`, columns: [{ name: 'points', label: t('configuration.shop.points'), type: 'whole', min: 0, max: 10000 }, { name: 'per', label: t('configuration.shop.per'), type: 'whole', min: 1, max: 1000000000 }] },
            { name: 'levels', label: t('configuration.shop.levels'), type: 'table', fixed: true, rowTitle: ({ level }) => t('configuration.shop.level_number', { level }), showRow: ({ level, points, reward: given }) => `${t('configuration.shop.level_number', { level })}: ${formatNumber(points)}, ${rewards.find(([key]) => key === given)?.[1] || given || t('configuration.none')}`, columns: [{ name: 'points', label: t('configuration.shop.points'), type: 'whole', min: 1 }, { name: 'reward', label: t('configuration.shop.reward'), type: 'choice', optional: true, options: rewards }] }
          ],
          request: ({ sources, levels }) => ({
            path: '/api/admin/promotions/matrix', method: 'PUT',
            body: { sources, levels: levels.map(({ level, points, reward: given }) => ({ level, points, cosmetic: given?.startsWith('cosmetic:') ? given.slice(9) : null, booster: given?.startsWith('booster:') ? given.slice(8) : null })) }
          }),
          current: async () => flat((await readPromotions()).matrix), wrong: (error) => ({ levels: 'levels', levels_out_of_reach: 'levels', reward: 'levels', sources: 'sources' }[error.code])
        })
      });
    });
  }

  function showPurchases(target) {
    target.innerHTML = `${section(t('configuration.shop.purchases'), `<form class="toolbar" method="post" novalidate><div class="field"><label for="purchases-user">${escapeHtml(t('configuration.player_number'))}</label><input id="purchases-user" name="userId" required inputmode="numeric" pattern="[0-9]+" maxlength="10" autocomplete="off" aria-describedby="purchases-user-error"><p class="field-error" id="purchases-user-error" hidden></p></div><button type="submit" class="secondary">${escapeHtml(t('configuration.search'))}</button></form><div data-found></div>`, { text: t('configuration.shop.purchases_text') })}`;
    const form = $('form', target);
    const found = $('[data-found]', target);
    form.addEventListener('submit', (event) => {
      event.preventDefault();
      if (!validateForm(form)) return;
      const userId = form.elements.userId.value;
      let before = null;
      const load = () => loadPanel(found, () => staffApi(`/api/admin/shop/purchases?userId=${userId}${before ? `&before=${before.id}` : ''}`, { headers: shardOf(before) }), ({ purchases }, seen, reload) => {
        found.innerHTML = `${dataTable({ caption: t('configuration.shop.purchases_caption', { id: userId }), rows: purchases, empty: t('configuration.shop.no_purchases'), columns: [
          { label: t('configuration.when'), value: (one) => when(one.createdAt) },
          { label: t('configuration.shop.item'), html: (one) => productCell(one.item, "gift", `<code>${escapeHtml(one.item)}</code>${one.isGift ? ` ${statusChip(t('configuration.shop.gift'), 'info')}` : ''}`) },
          { label: t('configuration.shop.paid'), number: true, value: (one) => darkMatter(one.paid) },
          { label: t('configuration.code'), value: (one) => one.promoCode || '–' },
          { label: t('configuration.payments.state'), html: (one) => one.refundedAt ? statusChip(t('configuration.shop.refunded'), 'warn') : '–' },
          { label: t('configuration.actions'), html: (one) => one.refundable && !one.refundedAt && can('payments:refund') ? actButton('refund', one.id, t('configuration.shop.take_back'), one.item, 'danger') : '–' }
        ] })}${before || purchases.length === 100 ? `<div class="dialog-actions">${before ? `<button type="button" class="secondary" data-act="first">${escapeHtml(t('configuration.first_page'))}</button>` : ''}${purchases.length === 100 ? `<button type="button" class="secondary" data-act="older">${escapeHtml(t('configuration.next_page'))}</button>` : ''}</div>` : ''}`;
        wireActions(found, {
          first: () => { before = null; return load(); },
          // One player's purchases are on one shard. Later pages do not name it.
          older: () => { before = { ...purchases.at(-1), shardId: purchases.at(-1).shardId ?? before?.shardId }; return load(); },
          refund: (id) => {
            const one = purchases.find((purchase) => String(purchase.id) === id);
            return changeSomething({
              shard: shardOf({ shardId: one.shardId ?? before?.shardId }), title: t('configuration.shop.take_back'), text: t('configuration.shop.take_back_text', { amount: darkMatter(one.paid) }), seen, command: true, reload, danger: true, confirm: t('configuration.shop.take_back'),
              rows: [[one.item, t('configuration.shop.owned'), t('configuration.shop.refunded')]], request: () => ({ path: `/api/admin/shop/purchases/${id}/refund` })
            });
          }
        });
      });
      load();
    });
  }

  // --- Ads ---------------------------------------------------------------------------

  const readAds = () => staffApi('/api/admin/ads');

  registerView('ads', (root) => tabbedView(root, t('configuration.ads.title'), [
    { name: 'campaigns', title: t('configuration.ads.campaigns'), needs: ['ads:manage'], load: showCampaigns },
    { name: 'networks', title: t('configuration.ads.networks'), needs: ['ads:manage'], load: showNetworks },
    { name: 'pictures', title: t('configuration.ads.pictures'), needs: ['ads:manage'], load: showPictures },
    { name: 'counts', title: t('configuration.ads.counts'), needs: ['ads:manage'], load: showCounts },
    { name: 'consent', title: t('configuration.ads.consent'), needs: ['ads:consent'], load: showConsent }
  ]));

  const placementName = (code) => wordFor('configuration.ads.placement', code);
  const adPageName = (code) => wordFor('configuration.ads.page', code);

  function showCampaigns(target) {
    return loadPanel(target, readAds, (ads, seen, reload) => {
      const off = !ads.settings.enabled;
      target.innerHTML = `${off ? `<p class="callout">${escapeHtml(t('configuration.ads.off'))}</p>` : ''}${section(t('configuration.ads.campaigns'), dataTable({ caption: t('configuration.ads.campaigns_caption'), rows: ads.campaigns, empty: t('configuration.ads.no_campaigns'), columns: [
        { label: t('configuration.name'), html: (one) => `<span class="row-title">${escapeHtml(one.name)}</span><span class="row-note">${escapeHtml(one.house ? one.house.title : ads.networks.find(({ id }) => id === one.network.networkId)?.name || '')}</span>` },
        { label: t('configuration.ads.placements'), value: (one) => one.placements.map(placementName).join(', ') || t('configuration.none') },
        { label: t('configuration.shop.period'), value: (one) => `${when(one.startsAtUnix)} – ${one.endsAtUnix ? when(one.endsAtUnix) : t('configuration.ads.no_end')}` },
        { label: t('configuration.ads.cap'), number: true, value: (one) => one.dailyCap ? formatNumber(one.dailyCap) : t('configuration.unlimited') },
        { label: t('configuration.ads.weight'), number: true, value: (one) => formatNumber(one.weight) },
        { label: t('configuration.ads.shown'), number: true, value: (one) => formatNumber(one.shown) },
        { label: t('configuration.ads.clicked'), number: true, value: (one) => formatNumber(one.clicked) },
        { label: t('configuration.payments.state'), html: (one) => activeNow({ active: one.enabled, startsAt: one.startsAtUnix, endsAt: one.endsAtUnix }) },
        { label: t('configuration.actions'), html: (one) => actButton('edit', one.id, t('configuration.change'), one.name) }
      ] }), { text: t('configuration.ads.campaigns_text'), action: `<div class="button-row">${newButton(true, 'create-house', t('configuration.ads.new_house'))}${ads.networks.length ? newButton(true, 'create-network', t('configuration.ads.new_frame')) : ''}</div>` })}
      ${section(t('configuration.ads.placements'), dataTable({ caption: t('configuration.ads.placements_caption'), rows: ads.placements, empty: '', columns: [
        { label: t('configuration.ads.placement'), value: (one) => placementName(one.code) },
        { label: t('configuration.payments.state'), html: (one) => statusChip(t(one.enabled ? 'configuration.on' : 'configuration.off'), one.enabled ? 'good' : '') },
        { label: t('configuration.actions'), html: (one) => actButton('placement', one.code, t(one.enabled ? 'configuration.turn_off' : 'configuration.turn_on'), placementName(one.code)) }
      ] }))}
      ${section(t('configuration.ads.settings'), facts([
        [t('configuration.ads.enabled'), escapeHtml(t(ads.settings.enabled ? 'configuration.on' : 'configuration.off'))],
        [t('configuration.ads.third_party'), escapeHtml(t(ads.settings.thirdPartyEnabled ? 'configuration.on' : 'configuration.off'))],
        [t('configuration.ads.adult_age'), escapeHtml(formatNumber(ads.settings.adultAge))],
        [t('configuration.ads.purchase_removes'), escapeHtml(t(ads.settings.purchaseRemovesAds ? 'configuration.on' : 'configuration.off'))],
        [t('configuration.ads.link_hosts'), escapeHtml(ads.settings.linkHosts.join(', ') || t('configuration.none'))]
      ]), { action: `<button type="button" class="secondary compact-button" data-act="settings">${escapeHtml(t('configuration.change'))}</button>` })}`;

      const fields = (isHouse) => [
        { name: 'name', label: t('configuration.name'), max: 80, hint: t('configuration.ads.name_hint') },
        ...(isHouse ? [
          { name: 'language', label: t('configuration.ads.language'), type: 'choice', options: ads.languages.map((locale) => [locale, languageName(locale)]) },
          { name: 'title', label: t('configuration.ads.ad_title'), max: 40 },
          { name: 'body', label: t('configuration.ads.ad_body'), max: 120, optional: true },
          { name: 'action', label: t('configuration.ads.ad_action'), max: 24 },
          { name: 'linkUrl', label: t('configuration.ads.link'), max: 500, hint: t('configuration.ads.link_hint') },
          { name: 'imageId', label: t('configuration.ads.picture'), type: 'choice', optional: true, options: ads.images.map((image) => [image.id, t('configuration.ads.picture_number', { id: image.id, width: image.width, height: image.height })]), hint: t('configuration.ads.picture_hint') },
          { name: 'imageText', label: t('configuration.ads.picture_text'), max: 200, optional: true, hint: t('configuration.ads.picture_text_hint') }
        ] : [
          { name: 'networkId', label: t('configuration.ads.network'), type: 'choice', options: ads.networks.map((network) => [network.id, network.name]) },
          { name: 'frameUrl', label: t('configuration.ads.frame'), max: 1000, hint: t('configuration.ads.frame_hint') }
        ]),
        { name: 'placements', label: t('configuration.ads.placements'), type: 'several', options: ads.placements.map(({ code }) => [code, placementName(code)]) },
        { name: 'pages', label: t('configuration.ads.pages'), type: 'several', options: ads.pages.map((code) => [code, adPageName(code)]), hint: t('configuration.ads.pages_hint') },
        { name: 'languages', label: t('configuration.ads.languages'), type: 'several', options: ads.languages.map((locale) => [locale, languageName(locale)]), hint: t('configuration.ads.languages_hint') },
        { name: 'startsAtUnix', label: t('configuration.starts'), type: 'time' },
        { name: 'endsAtUnix', label: t('configuration.ends'), type: 'time', optional: true, none: t('configuration.ads.no_end') },
        { name: 'dailyCap', label: t('configuration.ads.cap'), type: 'whole', min: 1, max: 1000, optional: true, none: t('configuration.unlimited'), hint: t('configuration.ads.cap_hint') },
        { name: 'weight', label: t('configuration.ads.weight'), type: 'whole', min: 1, max: 100, hint: t('configuration.ads.weight_hint') },
        { name: 'enabled', label: t('configuration.shop.active'), type: 'check' }
      ];
      const flat = ({ house, network, id, shown, clicked, ...campaign }) => ({ ...campaign, ...(house || network) });
      const save = (isHouse, id) => ({ language: adLanguage, title, body, action, linkUrl, imageId, imageText, networkId, frameUrl, ...campaign }) => ({
        path: `/api/admin/ads/campaigns${id ? `/${id}` : ''}`, method: id ? 'PUT' : 'POST',
        body: { ...campaign, house: isHouse ? { language: adLanguage, title, body, action, linkUrl, imageId, imageText } : null, network: isHouse ? null : { networkId, frameUrl } }
      });
      const wrong = (error) => ({ link_host_not_allowed: 'linkUrl', frame_host_not_allowed: 'frameUrl' }[error.code] || error.code);
      const create = (isHouse) => () => changeSomething({
        title: t(isHouse ? 'configuration.ads.new_house' : 'configuration.ads.new_frame'), seen, command: true, reload, isNew: true, fields: fields(isHouse), request: save(isHouse, null), wrong,
        values: { language, placements: [], pages: [], languages: [], startsAtUnix: Math.floor(Date.now() / 60000) * 60, weight: 1, enabled: false }
      });
      const settingFields = [
        { name: 'enabled', label: t('configuration.ads.enabled'), type: 'check' },
        { name: 'thirdPartyEnabled', label: t('configuration.ads.third_party'), type: 'check', hint: t('configuration.ads.third_party_hint') },
        { name: 'adultAge', label: t('configuration.ads.adult_age'), type: 'whole', min: 18, max: 21, hint: t('configuration.ads.adult_hint') },
        { name: 'purchaseRemovesAds', label: t('configuration.ads.purchase_removes'), type: 'check' },
        { name: 'linkHosts', label: t('configuration.ads.link_hosts'), type: 'lines', optional: true, hint: t('configuration.ads.link_hosts_hint') }
      ];
      wireActions(target, {
        'create-house': create(true),
        'create-network': create(false),
        edit: (id) => {
          const campaign = ads.campaigns.find((one) => String(one.id) === id);
          return changeSomething({
            title: `${t('configuration.change')}: ${campaign.name}`, seen, command: true, reload, fields: fields(Boolean(campaign.house)), values: flat(campaign), request: save(Boolean(campaign.house), id),
            current: async () => flat((await readAds()).campaigns.find((one) => String(one.id) === id)), wrong
          });
        },
        placement: (code) => {
          const { enabled } = ads.placements.find((one) => one.code === code);
          const word = (on) => t(on ? 'configuration.on' : 'configuration.off');
          return changeSomething({
            title: placementName(code), seen, command: true, reload, rows: [[placementName(code), word(enabled), word(!enabled)]],
            request: () => ({ path: `/api/admin/ads/placements/${code}`, method: 'PUT', body: { enabled: !enabled } }),
            current: async () => ({ [placementName(code)]: word((await readAds()).placements.find((one) => one.code === code).enabled) })
          });
        },
        settings: () => changeSomething({
          title: t('configuration.ads.settings'), seen, command: true, reload, fields: settingFields, values: ads.settings,
          request: (values) => ({ path: '/api/admin/ads/settings', method: 'PUT', body: { ...values, linkHosts: values.linkHosts || [] } }),
          current: async () => (await readAds()).settings
        })
      });
    });
  }

  function showNetworks(target) {
    return loadPanel(target, readAds, ({ networks }, seen, reload) => {
      target.innerHTML = section(t('configuration.ads.networks'), dataTable({ caption: t('configuration.ads.networks_caption'), rows: networks, empty: t('configuration.ads.no_networks'), columns: [
        { label: t('configuration.name'), value: (one) => one.name },
        { label: t('configuration.ads.hosts'), value: (one) => one.hosts.join(', ') },
        { label: t('configuration.ads.privacy_url'), html: (one) => `<span class="long-text">${escapeHtml(one.privacyUrl)}</span>` },
        { label: t('configuration.payments.state'), html: (one) => statusChip(t(one.enabled ? 'configuration.on' : 'configuration.off'), one.enabled ? 'good' : '') },
        { label: t('configuration.actions'), html: (one) => actButton('edit', one.id, t('configuration.change'), one.name) }
      ] }), { text: t('configuration.ads.networks_text'), action: newButton(true, 'create', t('configuration.ads.new_network')) });
      const fields = [
        { name: 'name', label: t('configuration.name'), max: 80 },
        { name: 'privacyUrl', label: t('configuration.ads.privacy_url'), max: 500, hint: t('configuration.ads.https') },
        { name: 'hosts', label: t('configuration.ads.hosts'), type: 'lines', hint: t('configuration.ads.hosts_hint') },
        { name: 'enabled', label: t('configuration.on'), type: 'check' }
      ];
      const pick = ({ name, privacyUrl, hosts, enabled }) => ({ name, privacyUrl, hosts, enabled });
      const wrong = (error) => ({ own_site: 'hosts' }[error.code] || error.code);
      wireActions(target, {
        create: () => changeSomething({ title: t('configuration.ads.new_network'), seen, command: true, reload, isNew: true, fields, values: { hosts: [], enabled: false }, request: (body) => ({ path: '/api/admin/ads/networks', body }), wrong }),
        edit: (id) => changeSomething({
          title: t('configuration.ads.network'), seen, command: true, reload, fields, values: pick(networks.find((one) => String(one.id) === id)),
          request: (body) => ({ path: `/api/admin/ads/networks/${id}`, method: 'PUT', body }),
          current: async () => pick((await readAds()).networks.find((one) => String(one.id) === id)), wrong
        })
      });
    });
  }

  const LARGEST_PICTURE = 1000000;

  function showPictures(target) {
    return loadPanel(target, readAds, ({ images }, seen, reload) => {
      target.innerHTML = `${section(t('configuration.ads.upload'), `<form class="stacked-form" method="post" novalidate><div class="field"><label for="ad-picture">${escapeHtml(t('configuration.ads.file'))}</label><input id="ad-picture" name="file" type="file" accept="image/png,image/jpeg,image/webp" required aria-describedby="ad-picture-hint ad-picture-error"><p class="field-hint" id="ad-picture-hint">${escapeHtml(t('configuration.ads.file_hint'))}</p><p class="field-error" id="ad-picture-error" hidden></p></div>${reasonField('ad-picture-reason')}<div><button type="submit">${escapeHtml(t('configuration.ads.upload'))}</button></div><p class="form-feedback" role="status"></p></form>`)}
      ${section(t('configuration.ads.pictures'), images.length ? `<ul class="picture-list">${images.map((image) => `<li><img src="${escapeHtml(apiPrefix)}/api/admin/ads/images/${image.id}" alt="${escapeHtml(t('configuration.ads.picture_number', { id: image.id, width: image.width, height: image.height }))}" loading="lazy"><p>${escapeHtml(t('configuration.ads.picture_number', { id: image.id, width: image.width, height: image.height }))}</p>${image.inUse ? statusChip(t('configuration.ads.in_use'), 'good') : actButton('delete', image.id, t('configuration.delete'), t('configuration.ads.picture_number', { id: image.id, width: image.width, height: image.height }), 'danger')}</li>`).join('')}</ul>` : emptyState(t('configuration.ads.no_pictures')))}`;
      const form = $('form', target);
      form.addEventListener('submit', (event) => {
        event.preventDefault();
        if (!validateForm(form)) return;
        const input = form.elements.file;
        const [file] = input.files;
        if (file.size > LARGEST_PICTURE) return fieldError(input, t('shell.error.image_too_large'));
        submitForm(form, t('configuration.ads.uploading'), async () => {
          const bytes = new Uint8Array(await file.arrayBuffer());
          let text = '';
          // In pieces: a call takes only so many arguments.
          for (let at = 0; at < bytes.length; at += 32768) text += String.fromCharCode(...bytes.subarray(at, at + 32768));
          await staffApi('/api/admin/ads/images', { method: 'POST', body: jsonBody({ commandId: crypto.randomUUID(), reason: form.elements.reason.value.trim(), content: btoa(text) }) });
          notify({ tone: 'good', text: t('configuration.ads.uploaded') });
          await reload();
        });
      });
      wireActions(target, {
        delete: (id) => changeSomething({
          title: t('configuration.ads.delete_picture'), seen, command: true, reload, danger: true, confirm: t('configuration.delete'),
          rows: [[`#${id}`, t('configuration.ads.stored'), t('configuration.ads.deleted')]], request: () => ({ path: `/api/admin/ads/images/${id}/delete` })
        })
      });
    });
  }

  function showCounts(target) {
    let days = 30;
    const load = () => loadPanel(target, async () => {
      const [counts, ads] = [await staffApi(`/api/admin/ads/counts?days=${days}`), await readAds()];
      return { counts, ads };
    }, ({ counts, ads }) => {
      const rate = ({ shown, clicked }) => shown ? new Intl.NumberFormat(language, { style: 'percent', maximumFractionDigits: 2 }).format(clicked / shown) : '–';
      target.innerHTML = section(t('configuration.ads.counts'), `<div class="toolbar"><label for="ad-days">${escapeHtml(t('configuration.ads.days'))}<select id="ad-days">${[7, 30, 90, 366].map((count) => `<option value="${count}"${count === days ? ' selected' : ''}>${escapeHtml(t('configuration.days', { count }))}</option>`).join('')}</select></label></div>${dataTable({ caption: t('configuration.ads.counts_caption'), rows: counts, empty: t('configuration.ads.no_counts'), columns: [
        { label: t('configuration.payments.day'), value: (one) => one.day },
        { label: t('configuration.ads.campaign'), value: (one) => ads.campaigns.find(({ id }) => id === one.campaignId)?.name || `#${one.campaignId}` },
        { label: t('configuration.ads.placement'), value: (one) => placementName(one.placement) },
        { label: t('configuration.ads.shown'), number: true, value: (one) => formatNumber(one.shown) },
        { label: t('configuration.ads.clicked'), number: true, value: (one) => formatNumber(one.clicked) },
        { label: t('configuration.ads.rate'), number: true, value: rate }
      ] })}`, { text: t('configuration.ads.counts_text') });
      $('#ad-days', target).addEventListener('change', (event) => { days = Number(event.target.value); load(); });
    });
    return load();
  }

  function showConsent(target) {
    return loadPanel(target, () => staffApi('/api/admin/ads/consent'), (consent) => {
      target.innerHTML = section(t('configuration.ads.consent'), facts([
        ...['granted', 'outdated', 'denied', 'withdrawn'].map((name) => [t(`configuration.ads.${name}`), escapeHtml(formatNumber(consent[name]))]),
        [t('configuration.ads.consent_version'), escapeHtml(formatNumber(consent.version))],
        [t('configuration.ads.adult_age'), escapeHtml(formatNumber(consent.adultAge))],
        [t('configuration.ads.asked_since'), escapeHtml(when(consent.askedSinceUnix))]
      ]), { text: t('configuration.ads.consent_text') });
    });
  }
