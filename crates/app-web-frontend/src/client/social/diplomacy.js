  // --- Alliance: wars, pacts and peace --------------------------------------------------

  const proposalItem = (item, may) => `<li><span>${allianceLink(item.allianceId, item.tag, item.name)}<small>${escapeHtml(t(`social.proposal.${item.kind}_${item.incoming ? 'in' : 'out'}`))} · ${escapeHtml(t('social.alliance.until'))} ${momentOf(item.expiresAt)}</small></span>${item.incoming && may ? `<span class="button-row"><button type="button" class="compact-button" data-proposal="accept" data-id="${escapeHtml(item.id)}">${escapeHtml(t('social.accept'))}</button><button type="button" class="secondary compact-button" data-proposal="refuse" data-id="${escapeHtml(item.id)}">${escapeHtml(t('social.decline'))}</button></span>` : ''}</li>`;

  function wireProposals(root, reload) {
    wireDeeds(root, '[data-proposal]', async ({ dataset }) => {
      await send(`/api/alliance/diplomacy/proposals/${id(dataset.id)}/${dataset.proposal}`);
      return t(dataset.proposal === 'accept' ? 'social.proposal.accepted' : 'social.proposal.refused');
    }, reload);
  }

  const loadDiplomacy = (root) => loadForMembers(root, async (_, alliance, reload) => {
    const { pacts, proposals } = await api('/api/alliance/diplomacy');
    const may = mayDo(alliance, 'manage_diplomacy');
    const published = Array.isArray(alliance.publicRelations);
    const offers = proposals.filter((item) => item.kind === 'pact');
    root.innerHTML = `<div class="columns"><section class="panel">${panelHead(t('social.pact.title'), pacts.length)}<p>${escapeHtml(t('social.pact.about'))}</p>${pacts.length ? `<ul class="plain-list">${pacts.map((pact) => `<li><span>${allianceLink(pact.allianceId, pact.tag, pact.name)}<small>${escapeHtml(t('social.since'))} ${momentOf(pact.since)}</small></span>${may ? `<button type="button" class="danger compact-button" data-end-pact="${escapeHtml(pact.allianceId)}" data-name="${escapeHtml(pact.name)}">${escapeHtml(t('social.pact.end'))}</button>` : ''}</li>`).join('')}</ul>` : emptyState(t('social.pact.none'))}${may ? `<p><a class="button secondary" href="/alliance/find">${escapeHtml(t('social.pact.find'))}</a></p>` : ''}</section>
      <section class="panel">${panelHead(t('social.proposal.title'), offers.length)}${offers.length ? `<ul class="plain-list">${offers.map((item) => proposalItem(item, may)).join('')}</ul>` : emptyState(t('social.proposal.none'))}</section></div>`;
    if (may && !meta('staff-view')) {
      root.insertAdjacentHTML('beforeend', `<section class="panel"><h2>${escapeHtml(t('social.ops.public'))}</h2>
        <p>${escapeHtml(t('social.ops.public_hint'))}</p>
        <button type="button" class="secondary" data-publish-relations>${escapeHtml(t(published ? 'social.ops.hide' : 'social.ops.publish'))}</button></section>`);
      wireDeeds(root, '[data-publish-relations]', async () => {
        await send('/api/alliance/operations', { action: 'publish', allianceId: alliance.id, enabled: !published });
        return t('social.saved');
      }, reload);
    }
    wireProposals(root, reload);
    wireDeeds(root, '[data-end-pact]', async ({ dataset }) => {
      const sure = await confirmAction({ title: t('social.pact.end_title', { name: dataset.name }), text: t('social.pact.end_text'), confirm: t('social.pact.end'), danger: true });
      if (!sure) return '';
      await api(`/api/alliance/diplomacy/pacts/${id(dataset.endPact)}`, { method: 'DELETE' });
      return t('social.pact.ended', { name: dataset.name });
    }, reload);
  });

  function warBrief(front, may) {
    if (!front) return '';
    return `<section><div class="panel-heading"><h4>${escapeHtml(t('social.ops.orders'))}</h4>
      ${may ? `<button type="button" class="secondary compact-button" data-war-orders="${id(front.warId)}">${escapeHtml(t('social.ops.edit'))}</button>` : ''}</div>
      ${front.orders ? `<blockquote dir="auto">${escapeHtml(front.orders).replaceAll('\n', '<br>')}</blockquote>` : emptyState(t('social.ops.none'))}
      <details><summary>${escapeHtml(t('social.ops.enemies'))} · ${formatNumber(front.enemies.length)}</summary>
      <ul class="plain-list">${front.enemies.map(enemy => `<li>${playerLink(enemy.id, enemy.username)}</li>`).join('')}</ul></details></section>`;
  }

  function sharedIntelligence(reports) {
    return `<section class="panel">${panelHead(t('social.ops.intel'), reports.length, `<a class="button secondary compact-button" href="/reports?tab=spy">${escapeHtml(t('gameplay.reports.spying'))}</a>`)}
      <p class="field-hint">${escapeHtml(t('social.ops.intel_hint'))}</p>
      ${reports.length ? `<ul class="plain-list">${reports.map(report => `<li><span>${playerLink(report.targetId, report.username)}
        <small>${escapeHtml(report.author)} · ${momentOf(report.createdAt)}</small></span>
        <a href="/reports?spy=${id(report.reportId)}">${escapeHtml(place(report))} · ${escapeHtml(placeKind(report.kind))}</a></li>`).join('')}</ul>` : emptyState(t('social.ops.no_reports'))}</section>`;
  }

  function warCard(war, may, front) {
    const over = Boolean(war.endedAt);
    const waiting = !over && unixOf(war.startedAt) * 1000 > serverNow();
    const state = over ? statusChip(t(`social.war.result_${war.result || 'draw'}`), { won: 'good', lost: 'danger' }[war.result] || '')
      : waiting ? statusChip(t('social.war.waiting'), 'warn') : statusChip(t('social.war.active'), 'danger');
    const ours = numeric(war.destroyedByUs); const theirs = numeric(war.destroyedByThem);
    return `<li class="war${over ? ' is-over' : ''}"><div class="panel-heading"><h3>${allianceLink(war.allianceId, war.tag, war.name)}</h3>${state}</div>
      <p class="field-hint">${escapeHtml(t(war.declaredByUs ? 'social.war.by_us' : 'social.war.by_them'))} · ${over ? `${momentOf(war.startedAt)} – ${momentOf(war.endedAt)}` : waiting ? `${escapeHtml(t('social.war.starts_in'))} ${countdown(unixOf(war.startedAt))}` : `${escapeHtml(t('social.war.ends_in'))} ${countdown(unixOf(war.endsAt))}`}</p>${war.declaration ? `<blockquote dir="auto">${escapeHtml(war.declaration)}</blockquote>` : ''}
      ${over ? '' : warBrief(front, may)}<dl class="war-score"><div><dt>${escapeHtml(t('social.war.ours'))}</dt><dd>${formatNumber(ours)}</dd></div><div><dt>${escapeHtml(t('social.war.theirs'))}</dt><dd>${formatNumber(theirs)}</dd></div><div><dt>${escapeHtml(t('social.war.battles'))}</dt><dd>${formatNumber(war.battles)}</dd></div></dl>
      ${ours + theirs ? `<progress max="${ours + theirs}" value="${ours}" aria-label="${escapeHtml(t('social.war.share'))}"></progress>` : ''}${!over && may ? `<button type="button" class="secondary compact-button" data-peace="${escapeHtml(war.allianceId)}">${escapeHtml(t('social.war.offer_peace'))}</button>` : ''}</li>`;
  }

  const loadWars = (root) => loadForMembers(root, async (_, alliance, reload) => {
    const [{ wars, proposals }, board] = await Promise.all([api('/api/alliance/diplomacy'), meta('staff-view') ? { allianceId: alliance.id, fronts: [] } : api('/api/alliance/operations')]);
    if (board.allianceId !== alliance.id) throw new Error(t('social.alliance.none'));
    const may = mayDo(alliance, 'declare_war') || mayDo(alliance, 'manage_diplomacy');
    const offers = proposals.filter((item) => item.kind === 'peace');
    const running = wars.filter((war) => !war.endedAt);
    const past = wars.filter((war) => war.endedAt);
    root.innerHTML = `${offers.length ? `<section class="panel">${panelHead(t('social.proposal.peace_title'), offers.length)}<ul class="plain-list">${offers.map((item) => proposalItem(item, may)).join('')}</ul></section>` : ''}
      <section class="panel">${panelHead(t('social.war.title'), running.length, mayDo(alliance, 'declare_war') ? `<a class="button secondary compact" href="/alliance/find">${escapeHtml(t('social.war.find'))}</a>` : '')}<p>${escapeHtml(t('social.war.about'))}</p>${running.length ? `<ul class="war-list">${running.map((war) => warCard(war, may, board.fronts.find(front => front.warId === war.id))).join('')}</ul>` : emptyState(t('social.war.none'))}</section>
      ${board.reports ? sharedIntelligence(board.reports) : ''}
      <section class="panel">${panelHead(t('social.war.past'), past.length)}${past.length ? `<ul class="war-list">${past.map((war) => warCard(war, false)).join('')}</ul>` : emptyState(t('social.war.no_past'))}</section>`;
    wireProposals(root, reload);
    if (may) $$('[data-war-orders]', root).forEach(button => button.addEventListener('click', () => {
      const front = board.fronts.find(item => item.warId === Number(button.dataset.warOrders));
      if (!front) return;
      formDialog({
        title: t('social.ops.edit'), text: t('social.ops.private'), submit: t('social.save'),
        fields: fieldHtml({ fieldId: 'war-orders', name: 'orders', label: t('social.ops.orders'), kind: 'textarea', max: 1000, value: front.orders, required: false }),
        task: async fields => {
          await send('/api/alliance/operations', { action: 'orders', allianceId: alliance.id, warId: front.warId, orders: fields.orders.value.trim(), previous: front.orders });
          reload();
          return t('social.saved');
        }
      });
    }));
    wireDeeds(root, '[data-peace]', async ({ dataset }) => { await send('/api/alliance/diplomacy/peace', { allianceId: numeric(dataset.peace) }); return t('social.war.peace_offered'); }, reload);
    startCountdowns(root, soon(reloadView));
  });

  // --- Alliance: treasury ---------------------------------------------------------------

  const TREASURY_PAGE = 30;

  const loadTreasury = (root) => loadForMembers(root, async (_, alliance, reload) => {
    const { planet, planets } = await chosenPlanet(root);
    const treasury = mayDo(alliance, 'view_treasury') || alliance.myRank === 'founder' ? await api(`/api/alliance/treasury?limit=${TREASURY_PAGE}`) : null;
    const keys = root._treasuryKeys ||= { deposit: orderKeys(), withdraw: orderKeys() };
    const pays = Boolean(treasury?.mayWithdraw);
    const form = (kind, title, text) => `<section class="panel"><h2>${escapeHtml(title)}</h2><p>${escapeHtml(text)}</p><form method="post" class="roomy-form" data-treasury="${kind}" novalidate>${planetChoice(`${kind}-from`, planets, planet)}<div class="field-grid">${TRADE_GOODS.map((name) => fieldHtml({ fieldId: `${kind}-${name}`, name, label: RESOURCE_LABELS[name](), kind: 'number', required: false, more: 'min="0" step="1" inputmode="numeric" placeholder="0"' })).join('')}</div><fieldset><legend>${escapeHtml(t('social.market.ships'))}</legend>${shipFields(kind, planet)}</fieldset><p class="form-feedback" role="status"></p><button type="submit">${escapeHtml(title)}</button></form></section>`;
    const entry = (item) => `<li><span><strong>${escapeHtml(named(`social.treasury.kind_${item.kind}`, item.kind))}</strong> ${item.username ? playerLink(item.userId, item.username) : ''}<small>${momentOf(item.createdAt)}</small></span>${costSigned(item)}</li>`;
    root.innerHTML = `${treasury ? `<section class="panel treasury-head">${panelHead(t('social.treasury.stock'))}<ul class="treasury-stock">${TRADE_GOODS.map((name) => `<li class="resource-${name}">${icon(name)}<span>${escapeHtml(RESOURCE_LABELS[name]())}</span><strong class="big-number">${formatNumber(treasury[name])}</strong></li>`).join('')}</ul><p class="field-hint">${treasury.place ? `${escapeHtml(t('social.treasury.place'))} ${place(treasury.place)} · ` : ''}${escapeHtml(t('social.treasury.left_deposit'))} ${limitText(treasury.depositRemaining)}${pays ? ` · ${escapeHtml(t('social.treasury.left_withdrawal'))} ${limitText(treasury.withdrawalRemaining)}` : ''}</p></section>` : `<p class="callout">${escapeHtml(t('social.treasury.hidden'))}</p>`}
      ${treasury?.deliveries.length ? `<section class="panel">${panelHead(t('social.treasury.deliveries'), treasury.deliveries.length)}<ul class="delivery-list">${treasury.deliveries.map((item) => `<li>${icon('m-transport')}<span><strong>${escapeHtml(t(`social.treasury.direction_${item.direction}`))}</strong> ${item.username ? playerLink(item.userId, item.username) : ''} ${costList(item)}</span>${countdown(unixOf(item.arrivesAt))}</li>`).join('')}</ul></section>` : ''}
      <div class="columns">${form('deposit', t('social.treasury.deposit'), t('social.treasury.deposit_text'))}${pays ? form('withdraw', t('social.treasury.withdraw'), t('social.treasury.withdraw_text')) : ''}</div>
      ${treasury ? `<section class="panel">${panelHead(t('social.treasury.log'))}${treasury.entries.length ? `<ul class="plain-list" id="treasury-log">${treasury.entries.map(entry).join('')}</ul>${olderButton(treasury.entries, TREASURY_PAGE)}` : emptyState(t('social.treasury.no_log'))}</section>` : ''}`;
    $$('[data-treasury]', root).forEach((node) => {
      const kind = node.dataset.treasury;
      node.elements.from.addEventListener('change', () => {
        const from = planets.find((item) => String(item.id) === node.elements.from.value);
        ['small_cargo', 'large_cargo'].forEach((ship) => { $(`#${kind}-${ship}-hint`, node).textContent = t('social.market.ships_here', { count: held(from, ship) }); });
      });
      whenSent(node, async (fields) => {
        const goods = Object.fromEntries(TRADE_GOODS.map((name) => [name, Math.floor(numeric(fields[name].value))]));
        const ships = shipsFrom(fields);
        if (!sum(goods)) throw new Error(t('social.treasury.nothing'));
        if (!sum(ships)) throw new Error(t('social.market.no_ships'));
        const answer = await send(`/api/alliance/treasury/${kind}`, keys[kind].sign({ planetId: numeric(fields.from.value), ...goods, ships }));
        keys[kind].done();
        const arrival = answer.delivery?.arrivesAt;
        notify({ tone: 'good', id: 'treasury', text: isMoment(arrival) ? t('social.treasury.sent', { time: shortOf(arrival) }) : t('social.treasury.sent_now') });
        page.edited = false;
        shell.refresh();
        reload();
      });
    });
    wireOlder(root, '[data-older]', () => $('#treasury-log', root), async (before) => (await api(`/api/alliance/treasury?limit=${TREASURY_PAGE}&before=${id(before)}`)).entries, entry, TREASURY_PAGE);
    startCountdowns(root, soon(reloadView));
  });

  /** Amounts of a booking: what left has a minus. */
  const costSigned = (item) => `<ul class="cost">${TRADE_GOODS.filter((name) => numeric(item[name])).map((name) => `<li class="resource-${name}">${icon(name)}<span class="sr-only">${escapeHtml(RESOURCE_LABELS[name]())}</span>${escapeHtml(signed(['withdrawal', 'payout'].includes(item.kind) ? -numeric(item[name]) : numeric(item[name])))}</li>`).join('')}</ul>`;
  /** What is left of a daily limit: one number, or one for each resource. */
  function limitText(left) {
    if (left === null || left === undefined) return escapeHtml(t('social.treasury.no_limit'));
    return typeof left === 'object' ? costList(left) : formatNumber(left);
  }

