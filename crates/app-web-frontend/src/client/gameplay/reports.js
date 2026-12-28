
  // --- Reports ----------------------------------------------------------------

  const REPORT_TABS = {
    battle: { path: '/api/reports/combat', title: () => t('gameplay.reports.battles'), empty: () => t('gameplay.reports.no_battles'), row: battleRow, show: showBattle },
    // What members show to the own alliance (CMB-018).
    shared: { path: '/api/reports/combat/shared', title: () => t('gameplay.reports.shared'), empty: () => t('gameplay.reports.no_shared'), row: battleRow },
    spy: { path: '/api/reports/espionage', title: () => t('gameplay.reports.spying'), empty: () => t('gameplay.reports.no_spying'), row: (report) => spyRow(report), show: showSpying },
    missile: { path: '/api/missiles/reports', title: () => t('gameplay.missiles.attacks'), empty: () => t('gameplay.missiles.no_reports'), row: missileRow, show: showMissiles }
  };
  const REPORT_PAGE = 20;

  const reportRow = ({ kind, report, symbol, tone, title, text, at }) => `<li><a class="report-row" href="/reports?${kind}=${id(report)}"><span class="order-icon ${tone}">${icon(symbol)}</span><span class="report-text"><strong dir="auto">${markBots(title)}</strong><small dir="auto">${escapeHtml(text)}</small></span><small>${escapeHtml(shortMoment(at))}</small></a></li>`;

  /** Won, lost or neither, seen from the player. */
  const battleEnd = (report) => (report.winner === report.role ? 'won' : report.winner === 'draw' ? 'draw' : 'lost');
  const END_TONE = { won: 'is-good', lost: 'is-bad', draw: '' };
  function battleRow(report) {
    const end = battleEnd(report);
    if (report.sharedBy) {
      return reportRow({
        kind: 'battle', report: report.reportId, symbol: 'm-attack', tone: END_TONE[end], at: report.foughtAt,
        title: `${t(`gameplay.battle.${end}`)} · ${report.sharedBy} – ${report.opponent ?? t('gameplay.reports.unknown_player')}`, text: place(report.target)
      });
    }
    return reportRow({
      kind: 'battle', report: report.reportId, symbol: 'm-attack', tone: END_TONE[end], at: report.foughtAt,
      title: `${t(`gameplay.battle.${end}`)} · ${report.opponent ?? t('gameplay.reports.unknown_player')}`,
      text: `${t(`gameplay.battle.as_${report.role}`)} ${place(report.target)}${report.target.kind === 'moon' ? ` · ${placeKind('moon')}` : ''}`
    });
  }
  const spyRow = (report) => reportRow({
    kind: 'spy', report: report.reportId, symbol: 'm-espionage', tone: '', at: report.createdAt,
    title: report.target.username ?? t('gameplay.reports.unknown_player'), text: `${place(report.target)} · ${placeKind(report.target.kind)}`
  });
  function missileRow(report) {
    const hit = numeric(report.missiles) - numeric(report.intercepted);
    return reportRow({
      kind: 'missile', report: report.reportId, symbol: 'missiles', tone: report.role === 'defender' && sum(report.destroyed) ? 'is-bad' : '', at: report.resolvedAt,
      title: `${t(report.role === 'attacker' ? 'gameplay.missiles.sent_at' : 'gameplay.missiles.received_from', { name: report.opponent ?? t('gameplay.reports.unknown_player') })}`,
      text: `${place(report.target)} · ${t('gameplay.missiles.hits', { hits: hit, total: numeric(report.missiles) })}`
    });
  }

  async function loadReports(root) {
    const reload = () => loadReports(root);
    root._replay?.();
    delete root._replay;
    loading(root, t('gameplay.loading'));
    try {
      const wanted = query();
      const kind = Object.keys(REPORT_TABS).find((name) => REPORT_TABS[name].show && wanted.get(name));
      if (kind) {
        const report = await api(`${REPORT_TABS[kind].path}/${id(wanted.get(kind))}`);
        root.innerHTML = `<p class="back-link"><a href="/reports?tab=${report.sharedBy ? 'shared' : kind}">${escapeHtml(t('gameplay.reports.back'))}</a></p><div id="report"></div>`;
        REPORT_TABS[kind].show($('#report', root), report, root);
        return finish(root);
      }
      const chosen = root.dataset.tab || (REPORT_TABS[wanted.get('tab')] ? wanted.get('tab') : 'battle');
      const lists = await Promise.all(Object.values(REPORT_TABS).map((tab) => api(`${tab.path}?limit=${REPORT_PAGE}`)));
      root.innerHTML = `<div class="tabs" role="tablist" aria-label="${escapeHtml(t('page.reports'))}">${Object.entries(REPORT_TABS).map(([name, tab]) => `<button type="button" class="tab" role="tab" id="tab-${name}" aria-controls="panel-${name}" aria-selected="${name === chosen}" data-tab="${name}">${escapeHtml(tab.title())}</button>`).join('')}</div>${Object.entries(REPORT_TABS).map(([name, tab], index) => `<div id="panel-${name}" role="tabpanel" aria-labelledby="tab-${name}"${name === chosen ? '' : ' hidden'}><section class="panel">${lists[index].length ? `<ul class="report-list">${lists[index].map(tab.row).join('')}</ul>${lists[index].length === REPORT_PAGE ? `<button type="button" class="secondary compact-button" data-more="${name}" data-before="${escapeHtml(lists[index].at(-1).reportId)}">${escapeHtml(t('gameplay.reports.older'))}</button>` : ''}` : emptyState(tab.empty())}</section></div>`).join('')}`;
      wireTabs($('.tabs', root), (tab) => { root.dataset.tab = tab.dataset.tab; });
      $$('[data-more]', root).forEach((button) => button.addEventListener('click', () => withButtonLock(button, async () => {
        const tab = REPORT_TABS[button.dataset.more];
        try {
          const older = await api(`${tab.path}?limit=${REPORT_PAGE}&before=${id(button.dataset.before)}`);
          button.previousElementSibling.insertAdjacentHTML('beforeend', older.map(tab.row).join(''));
          if (older.length < REPORT_PAGE) button.remove(); else button.dataset.before = older.at(-1).reportId;
        } catch (error) { notify({ tone: 'danger', id: 'reports', text: error.message }); }
      })));
      finish(root);
    } catch (error) { failure(root, error, reload); }
  }

  /** New reports appear in the lists. An open report never changes. */
  const refreshReports = (root) => { if (!$('#report', root)) loadReports(root); };

  const fightAgain = (at, kind) => `<a class="button secondary compact" href="/fleet?mission=attack&to=${placeKey(at)}&kind=${kind}">${icon('m-attack')}<span>${escapeHtml(missionName('attack'))}</span></a>`;

  /** Everyone who fought on a side, the leader or owner first. An old report knows only one. */
  function partiesOf(report, name) {
    const parts = (report.participants || []).filter((part) => part.side === name);
    return parts.length ? parts : [report[name] || {}];
  }

  /** Who showed it, or the button to show it to the own alliance. */
  function sharingHtml(report) {
    if (report.sharedBy) return `<p>${markBots(t('gameplay.battle.shared_by', { name: report.sharedBy }))}</p>`;
    if (!report.sharing?.inAlliance) return '';
    const { shared } = report.sharing;
    return `<div class="button-row"><button type="button" class="secondary" data-share>${escapeHtml(t(shared ? 'gameplay.battle.stop_sharing' : 'gameplay.battle.share'))}</button></div><p class="field-hint">${escapeHtml(t(shared ? 'gameplay.battle.is_shared' : 'gameplay.battle.share_text'))}</p>`;
  }
  function wireSharing(target, report, root) {
    const button = $('[data-share]', target);
    button?.addEventListener('click', () => withButtonLock(button, async () => {
      const { shared } = report.sharing;
      try {
        await api(`/api/reports/combat/${id(report.reportId)}/share`, { method: shared ? 'DELETE' : 'PUT' });
        notify({ tone: 'good', id: 'reports', text: t(shared ? 'gameplay.battle.sharing_ended' : 'gameplay.battle.is_shared') });
        await loadReports(root);
        $('[data-share]', root)?.focus();
      } catch (error) { notify({ tone: 'danger', id: 'reports', text: error.message }); }
    }));
  }

  function showBattle(target, report, root) {
    const end = battleEnd(report);
    const mine = report.role;
    const nameOf = (party) => party.username ?? t('gameplay.reports.unknown_player');
    const names = (name) => markBots(listFormat.format(partiesOf(report, name).map(nameOf)));
    const share = (report.participants || []).map((party) => party.ownLoot).find((loot) => sum(loot));
    const moon = report.moonCreation;
    const facts = [
      sum(report.loot) ? [t(mine === 'attacker' || report.sharedBy ? 'gameplay.battle.loot_won' : 'gameplay.battle.loot_lost'), costList(report.loot)] : null,
      share && partiesOf(report, 'attacker').length > 1 ? [t('gameplay.battle.loot_share'), costList(share)] : null,
      sum(report.debris) ? [t('gameplay.battle.debris'), `${costList(report.debris)}<a href="/fleet?mission=harvest&to=${placeKey(report.target)}">${escapeHtml(missionName('harvest'))}</a>`] : null,
      report.moonDestruction ? [t('gameplay.battle.moon'), escapeHtml(t(report.moonDestruction.moonDestroyed ? 'gameplay.battle.moon_destroyed' : 'gameplay.battle.moon_survived', { percent: numeric(report.moonDestruction.destroyChancePercent) }))] : null,
      report.moonDestruction?.deathstarsLost ? [unitName('deathstar'), escapeHtml(t('gameplay.battle.deathstars_lost', { count: numeric(report.moonDestruction.deathstarsLost) }))] : null,
      moon && numeric(moon.chancePercent) > 0 ? [t('gameplay.battle.moon'), escapeHtml(moon.created ? t('gameplay.battle.moon_made') : t('gameplay.battle.moon_not_made', { percent: numeric(moon.chancePercent) }))] : null,
      sum(report.defensesRebuilt) ? [t('gameplay.battle.rebuilt'), escapeHtml(t('gameplay.battle.rebuilt_count', { count: sum(report.defensesRebuilt) }))] : null
    ].filter(Boolean);
    target.innerHTML = `<section class="battle-head ${END_TONE[end]}"><p>${moment(report.foughtAt)} · ${galaxyLink(report.target)}${report.target.kind === 'moon' ? ` · ${escapeHtml(placeKind('moon'))}` : ''}</p><h2>${escapeHtml(t(`gameplay.battle.${end}`))}</h2><p class="versus"><span dir="auto">${names('attacker')}</span> ${icon('m-attack')} <span dir="auto">${names('defender')}</span></p>${sharingHtml(report)}</section>
      ${facts.length ? `<dl class="battle-facts">${facts.map(([label, value]) => `<div class="panel"><dt>${escapeHtml(label)}</dt><dd>${value}</dd></div>`).join('')}</dl>` : ''}
      ${report.rounds.length ? `<section class="panel replay" aria-labelledby="replay-title"><div class="panel-heading"><h2 id="replay-title">${escapeHtml(t('gameplay.battle.replay'))}</h2><div class="button-row"><button type="button" class="secondary compact-button" data-step="-1">${escapeHtml(t('gameplay.battle.previous'))}</button><button type="button" class="compact-button" data-play>${escapeHtml(t('gameplay.battle.play'))}</button><button type="button" class="secondary compact-button" data-step="1">${escapeHtml(t('gameplay.battle.next'))}</button></div></div><label class="sr-only" for="round-range">${escapeHtml(t('gameplay.battle.round_choice'))}</label><input type="range" id="round-range" min="1" max="${report.rounds.length + 1}" step="1" value="1"><div id="round" aria-live="polite"></div></section>` : ''}
      <div class="columns">${['attacker', 'defender'].map((name) => `<div class="battle-side">${partiesOf(report, name).map((party, index) => `<section class="panel"><h2 dir="auto">${markBots(t(`gameplay.battle.${name}_named`, { name: nameOf(party) }))}</h2>${technologyLine(party.technology)}${lossTable(party, name === 'defender' && !index ? report.defensesRebuilt : null)}</section>`).join('')}</div>`).join('')}</div>`;
    wireSharing(target, report, root);
    if (report.rounds.length) wireReplay(target, report, root);
  }

  function technologyLine(technology) {
    const levels = Object.entries(technology || {});
    return levels.length ? `<ul class="tech-line">${levels.map(([key, level]) => `<li>${icon(`t-${ruleKey(key)}`)}<span>${escapeHtml(techName(key))}</span> <strong>${formatNumber(level)}</strong></li>`).join('')}</ul>` : '';
  }

  function lossTable(side, rebuilt) {
    const losses = new Map(presentUnits(side.losses));
    const again = new Map(presentUnits(rebuilt));
    return dataTable({
      caption: t('gameplay.battle.forces_caption'), rows: presentUnits(side.forces), empty: t('gameplay.battle.no_forces'), columns: [
        { label: t('gameplay.battle.unit'), html: ([key]) => `<span class="unit-name">${icon(`u-${key}`)}${escapeHtml(unitName(key))}</span>` },
        { label: t('gameplay.battle.before'), number: true, value: ([, count]) => formatNumber(count) },
        { label: t('gameplay.battle.lost_units'), number: true, html: ([key]) => (losses.get(key) ? `<span class="negative">${formatNumber(losses.get(key))}</span>` : '0') },
        ...(again.size ? [{ label: t('gameplay.battle.rebuilt'), number: true, value: ([key]) => formatNumber(again.get(key) || 0) }] : [])
      ]
    });
  }

  /** One step per round, and one for what was left at the end. */
  function wireReplay(target, report, root) {
    const range = $('#round-range', target);
    const play = $('[data-play]', target);
    const last = report.rounds.length + 1;
    let timer = 0;
    const total = (parties) => (parties?.forces || []).reduce((all, forces) => {
      presentUnits(forces).forEach(([key, count]) => { all[key] = (all[key] || 0) + count; });
      return all;
    }, {});
    const survivors = (name) => total({ forces: partiesOf(report, name).map((party) => {
      const lost = new Map(presentUnits(party.losses));
      return Object.fromEntries(presentUnits(party.forces).map(([key, count]) => [key, count - (lost.get(key) || 0)]));
    }) });
    const firstOf = { attackers: total(report.rounds[0].attackers), defenders: total(report.rounds[0].defenders) };
    const stateAt = (number, name) => (number <= report.rounds.length ? total(report.rounds[number - 1][name]) : survivors(name === 'attackers' ? 'attacker' : 'defender'));

    function bars(number, name) {
      const now = stateAt(number, name);
      const next = number < last ? stateAt(number + 1, name) : now;
      const round = report.rounds[number - 1]?.[name];
      const strength = Math.max(1, sum(firstOf[name]));
      return `<div class="replay-side"><div class="replay-total"><strong>${escapeHtml(t(name === 'attackers' ? 'gameplay.battle.attackers' : 'gameplay.battle.defenders'))}</strong><span>${escapeHtml(t('gameplay.battle.units_left', { count: sum(now) }))}</span></div><progress max="${strength}" value="${sum(now)}" aria-hidden="true"></progress><ul>${Object.entries(firstOf[name]).map(([key, start]) => {
        const count = now[key] || 0;
        const fallen = count - (next[key] || 0);
        return `<li class="${count ? '' : 'is-gone'}">${icon(`u-${key}`)}<span>${escapeHtml(unitName(key))}</span><progress max="${start}" value="${count}" aria-hidden="true"></progress><strong>${formatNumber(count)}</strong><span class="negative">${fallen > 0 ? `<span aria-hidden="true">−${formatNumber(fallen)}</span><span class="sr-only">${escapeHtml(t('gameplay.battle.falls', { count: fallen }))}</span>` : ''}</span></li>`;
      }).join('')}</ul>${round && round.firepower !== undefined ? `<p class="field-hint">${escapeHtml(t('gameplay.battle.shots', { shots: numeric(round.shots), power: formatCompact(round.firepower), absorbed: formatCompact(round.absorbed) }))}</p>` : ''}</div>`;
    }
    function draw() {
      const number = Number(range.value);
      $('#round', target).innerHTML = `<h3>${escapeHtml(number === last ? t('gameplay.battle.end') : t('gameplay.battle.round', { number, total: report.rounds.length }))}</h3><div class="replay-sides">${bars(number, 'attackers')}${bars(number, 'defenders')}</div>`;
      range.setAttribute('aria-valuetext', number === last ? t('gameplay.battle.end') : t('gameplay.battle.round', { number, total: report.rounds.length }));
      $('[data-step="-1"]', target).disabled = number === 1;
      $('[data-step="1"]', target).disabled = number === last;
    }
    const stop = () => { window.clearInterval(timer); timer = 0; play.textContent = t('gameplay.battle.play'); };
    root._replay = stop;
    const goTo = (number) => { range.value = number; draw(); };
    range.addEventListener('input', () => { stop(); draw(); });
    $$('[data-step]', target).forEach((button) => button.addEventListener('click', () => { stop(); goTo(Number(range.value) + Number(button.dataset.step)); }));
    play.addEventListener('click', () => {
      if (timer) return stop();
      if (Number(range.value) === last) goTo(1);
      play.textContent = t('gameplay.battle.pause');
      timer = window.setInterval(() => {
        if (!range.isConnected || Number(range.value) >= last) return stop();
        goTo(Number(range.value) + 1);
        if (Number(range.value) >= last) stop();
      }, 1200);
    });
    draw();
  }

  function showSpying(target, report, root) {
    const part = (title, contents, hidden) => `<section class="panel"><h2>${escapeHtml(title)}</h2>${hidden ? `<p class="plan-hint">${icon('lock')}<span>${escapeHtml(t('gameplay.reports.not_seen'))}</span></p>` : contents}</section>`;
    const levels = (values, prefix, nameOf) => {
      const entries = presentUnits(values);
      return entries.length ? `<ul class="unit-tiles">${entries.map(([key, level]) => `<li>${icon(`${prefix}-${key}`)}<span>${thingLink(`${prefix}-${key}`, nameOf(key))}</span><strong>${formatNumber(level)}</strong></li>`).join('')}</ul>` : emptyState(t('gameplay.reports.nothing'));
    };
    const at = report.target;
    const hides = (name) => report.unknown.includes(name);
    target.innerHTML = `<section class="battle-head"><p>${moment(report.createdAt)} · ${galaxyLink(at)} · ${escapeHtml(placeKind(at.kind))}</p><h2 dir="auto">${markBots(at.username ?? t('gameplay.reports.unknown_player'))}</h2><p>${escapeHtml(t('gameplay.reports.probes', { count: numeric(report.probesSent) }))}</p><div class="button-row">${fightAgain(at, at.kind)}<a class="button secondary compact" href="/simulator?spy=${id(report.reportId)}">${escapeHtml(t('page.simulator'))}</a><a class="button secondary compact" href="/fleet?mission=espionage&to=${placeKey(at)}&kind=${escapeHtml(at.kind)}">${icon('m-espionage')}<span>${escapeHtml(missionName('espionage'))}</span></a></div></section>
      <div class="columns">${part(t('gameplay.reports.resources'), costList(report.resources || {}), !report.resources)}${part(t('gameplay.fleet.ships_label'), unitTiles(report.ships, t('gameplay.reports.nothing')), hides('ships'))}${part(t('page.defences'), unitTiles(report.defenses, t('gameplay.reports.nothing')), hides('defenses'))}${part(t('page.buildings'), levels(report.buildings, 'b', buildingName), hides('buildings'))}${part(t('page.research'), levels(report.research, 't', techName), hides('research'))}</div>`;
    const share = report.allianceShare;
    if (!share) return;
    const label = t(share.shared ? 'social.ops.unshare' : 'social.ops.share');
    $('.battle-head .button-row', target).insertAdjacentHTML('beforeend', `<a class="button secondary compact" href="/alliance/wars">${escapeHtml(t('social.ops.intel'))}</a>
      ${share.mine ? `<button type="button" class="secondary compact" data-share-spy>${escapeHtml(label)}</button>` : ''}`);
    if (share.mine) wireDeeds(target, '[data-share-spy]', async () => {
      if (!share.shared && !await confirmAction({ title: label, text: t('social.ops.consent'), confirm: label })) return '';
      await send('/api/alliance/operations', { action: 'share', allianceId: share.allianceId, reportId: report.reportId, enabled: !share.shared });
      return t('social.saved');
    }, () => loadReports(root));
  }

  function showMissiles(target, report) {
    const hits = numeric(report.missiles) - numeric(report.intercepted);
    const opponent = report.opponent ?? t('gameplay.reports.unknown_player');
    target.innerHTML = `<section class="battle-head"><p>${moment(report.resolvedAt)} · ${galaxyLink(report.origin)} → ${galaxyLink(report.target)}</p><h2 dir="auto">${markBots(t(report.role === 'attacker' ? 'gameplay.missiles.sent_at' : 'gameplay.missiles.received_from', { name: opponent }))}</h2></section>
      <dl class="battle-facts"><div class="panel"><dt>${escapeHtml(t('gameplay.missiles.count'))}</dt><dd>${formatNumber(report.missiles)}</dd></div><div class="panel"><dt>${escapeHtml(t('gameplay.missiles.intercepted'))}</dt><dd>${formatNumber(report.intercepted)}</dd></div><div class="panel"><dt>${escapeHtml(t('gameplay.missiles.hit'))}</dt><dd>${formatNumber(hits)}</dd></div>${report.primaryTarget ? `<div class="panel"><dt>${escapeHtml(t('gameplay.missiles.primary'))}</dt><dd>${escapeHtml(unitName(report.primaryTarget))}</dd></div>` : ''}</dl>
      <section class="panel"><h2>${escapeHtml(t('gameplay.missiles.destroyed'))}</h2>${unitTiles(report.destroyed, t('gameplay.missiles.nothing_destroyed'))}</section>`;
  }
