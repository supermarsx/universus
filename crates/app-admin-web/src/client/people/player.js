  // --- One player ---------------------------------------------------------------

  const RESOURCES = ['metal', 'crystal', 'deuterium'];
  const SHIPS = ['small_cargo', 'large_cargo', 'light_fighter', 'heavy_fighter', 'cruiser', 'battleship', 'battlecruiser', 'bomber', 'destroyer', 'deathstar', 'recycler', 'espionage_probe', 'colony_ship', 'salvager', 'surveyor', 'solar_satellite', 'excavator'];
  const DEFENCES = ['rocket_launcher', 'light_laser', 'heavy_laser', 'gauss_cannon', 'ion_cannon', 'plasma_turret', 'small_shield_dome', 'large_shield_dome', 'anti_ballistic_missile', 'interplanetary_missile'];
  const BUILDINGS = ['metal_mine', 'crystal_mine', 'deuterium_synthesizer', 'solar_plant', 'fusion_reactor', 'metal_storage', 'crystal_storage', 'deuterium_tank', 'robotics_factory', 'shipyard', 'research_lab', 'nanite_factory', 'terraformer', 'missile_silo', 'alliance_depot', 'space_dock', 'lunar_base', 'sensor_phalanx', 'jump_gate'];
  const MUTE_CHOICES = [300, 900, 1800, 3600, 6 * 3600, DAY, 7 * DAY, 30 * DAY];

  /** What of `keys` stands on a planet or moon. Columns it lacks do not count. */
  const standing = (site, keys) => keys.filter((key) => numeric(site[key]) > 0);
  const amounts = (site, keys) => {
    const found = standing(site, keys);
    return found.length ? `<ul class="amounts">${found.map((key) => `<li><span>${escapeHtml(pretty(key))}</span> <strong>${escapeHtml(formatNumber(site[key]))}</strong></li>`).join('')}</ul>` : nothing;
  };
  const siteName = (site, moon) => `${written(site.name || t(moon ? 'people.moon' : 'people.planet'))} ${moon ? '' : place(site)}`;

  function colonyActions({ site, moon, planet }, own) {
    const kind = moon ? 'moon' : 'planet';
    const about = `${site.name || t('people.' + kind)} ${planet ? place(planet) : ''}`;
    const tools = [
      can('game:resources') ? button('resources', t('people.resources'), { id: site.id, value: kind, about }) : '',
      can('game:resources') ? button('units', t('people.units'), { id: site.id, value: kind, about }) : '',
      !own && can('game:resources') ? button('queue-building', t('people.order.add'), { id: site.id, value: kind, about }) : '',
      can('game:resources') ? button('building', t('people.building'), { id: site.id, value: kind, about }) : '',
      !own && !moon && can('user:write') ? button('move', t('people.move'), { id: site.id, about }) : ''
    ].join('');
    return tools ? `<div class="button-row">${tools}</div>` : nothing;
  }

  const PLANET_TYPES = ['rocky','lava','sulfur','clouded','desert','carbon','temperate','eyeball','city','ocean','ice','exotic','ice-giant','gas-giant'];
  const planetLabel = type => texts[`people.world.${type}`] || pretty(type);
  function planetMetadata(site) {
    return { name: site.name, diameter: site.diameter, fieldsBase: site.fields_base,
      temperatureMin: site.temperature_min, temperature: site.temperature, planetType: site.planet_type };
  }

  function editPlanet(row, site) {
    if (!site || !row.planets.includes(site) || !can('game:resources') || (row.id === ownId && !mayGrantSelf(row))) return null;
    const expected = planetMetadata(site);
    const numberField = (name, label, min, max) => ({ name, label, required:true, type:'number', value:String(expected[name]),
      attributes: `min="${min}" max="${max}" step="1"` });
    const read = values => ({ name: values.name.value.trim(), diameter: Number(values.diameter.value),
      fieldsBase: Number(values.fieldsBase.value), temperatureMin: Number(values.temperatureMin.value),
      temperature: Number(values.temperature.value), planetType: values.planetType.value });
    const fields = [
      { name: 'name', label:t('people.editor.name'), value:expected.name, required:true, attributes:'maxlength="32"' },
      { name: 'planetType', label:t('people.editor.type'), value:expected.planetType, required:true,
        options: [['', t('people.editor.choose')], ...PLANET_TYPES.map(type => [type, planetLabel(type)])] },
      numberField('diameter', t('people.editor.diameter'), 1000, 200000),
      numberField('fieldsBase', t('people.editor.fields'), 1, 1000),
      numberField('temperatureMin', t('people.editor.min'), -273, 500),
      numberField('temperature', t('people.editor.max'), -273, 500)
    ];
    return change(`/api/admin/planets/${site.id}/edit`, {
      title:t('people.editor.properties'), confirm:t('people.editor.save'), fields, shardId:row.shardId,
      target:`${player(row.id, row.username)} &middot; ${siteName(site)}`,
      effect(form) {
        const values = read(form.elements);
        const label = (name, value) => name === 'planetType' && value ? planetLabel(value) : value;
        const changes = fields.filter(f => values[f.name] !== expected[f.name]).map(({ name, label: title }) =>
          `${title} · ${label(name, expected[name])} → ${label(name, values[name])}`);
        return [t('people.editor.effect'), ...changes].join(' · ');
      },
      wire(form) {
        const controls = form.elements;
        const validate = () => {
          const values = read(controls);
          controls.name.setCustomValidity(values.name ? '' : t('people.editor.name'));
          controls.temperature.setCustomValidity(values.temperatureMin > values.temperature ? t('people.editor.range') : '');
          $('button[type="submit"]', form).disabled = !fields.some(({name}) => values[name] !== expected[name]);
        };
        form.addEventListener('input', validate);
        form.addEventListener('change', validate);
        validate();
      },
      body: ({ values }) => ({ userId: row.id, expected, metadata: read(values) })
    });
  }

  function planetDetail(row, site) {
    const moons = row.moons.filter(moon => moon.planet_id === site.id);
    const orders = (row.orders || []).filter(order => order.moonId ? moons.some(moon => moon.id === order.moonId) : order.planetId === site.id);
    const metadata = planetMetadata(site);
    const action = can('game:resources') ? button('planet-metadata', t('people.editor.properties'), { id:site.id, about:site.name, tone:'primary' }) : '';
    const display = value => value == null ? nothing : escapeHtml(formatNumber(value));
    const details = facts([
      [t('people.editor.type'), metadata.planetType ? escapeHtml(planetLabel(metadata.planetType)) : nothing],
      [t('people.editor.diameter'), display(metadata.diameter)], [t('people.editor.fields'), display(metadata.fieldsBase)],
      [t('people.editor.min'), display(metadata.temperatureMin)], [t('people.editor.max'), display(metadata.temperature)]
    ]);
    const local = { ...row, planets:[site], moons, orders };
    return `<section class="planet-editor" aria-labelledby="planet-editor-title">
      <div class="planet-editor-heading"><h3 id="planet-editor-title" tabindex="-1">${icon('planet')} ${siteName(site)}</h3>
        ${button('planet-list',t('people.editor.back'),{id:site.id})}</div>
      ${details}
      <div class="button-row">${action}</div>
      ${colonyTable(local, false, true)}
      ${orders.length ? playerOrders(local, false) : ''}
    </section>`;
  }

  function colonyTable(row, own, detail = false) {
    const { planets, moons } = row;
    // Keep each moon under its parent. A partial response still shows unpaired moons.
    const rows = [];
    const remaining = new Set(moons);
    for (const planet of planets) {
      rows.push({ site: planet, moon: false, planet });
      for (const site of remaining) {
        if (site.planet_id !== planet.id) continue;
        rows.push({ site, moon: true, planet });
        remaining.delete(site);
      }
    }
    for (const site of remaining) rows.push({ site, moon: true });
    const columns = [
      { label: t('people.colonies.site'), html: ({ site, moon, planet }) => {
        const type = moon ? 'people.moon' : 'people.planet';
        return `<span class="colony-name${moon ? ' is-moon' : ''}">${icon(moon ? 'moons' : 'planet')} ${written(site.name || t(type))}</span>
          <span class="row-note">${say(type)} #${escapeHtml(String(site.id))}</span>${planet ? `<span class="colony-place">${place(planet)}</span>` : ''}
          ${!detail && !own && !moon && (can('game:resources') || can('user:write')) ? button('planet-detail', t('people.editor.edit'), { id:site.id, about:site.name }) : ''}`;
      } },
      { label: t('people.resources'), html: ({ site }) => `<ul class="colony-stock">${[...RESOURCES, ...(site.energy != null ? ['energy'] : [])].map(key =>
        `<li class="resource-${key}">${icon(key)}<span class="sr-only">${say('shell.resource.' + key)}</span>${escapeHtml(formatNumber(Math.floor(numeric(site[key]))))}</li>`
      ).join('')}</ul>` },
      { label: t('people.colonies.inventory'), html: ({ site }) => [
        ['people.buildings', BUILDINGS], ['people.ships', SHIPS], ['people.defences', DEFENCES]
      ].map(([label, keys]) => `<details><summary>${say(label)}</summary>${amounts(site, keys)}</details>`).join('') }
    ];
    if ((!own || mayGrantSelf(row)) && (can('game:resources') || (!own && can('user:write')))) {
      columns.push({ label: t('name.actions'), html: item => colonyActions(item, own) });
    }
    const table = dataTable({ caption: t('people.colonies'), rows, columns, empty: t('people.colonies.none') });
    return `<div class="colonies">${table}</div>`;
  }

  function banHistory(ban) {
    const who = ban.rule ? say('people.by_rule', { rule: pretty(ban.rule), version: String(ban.ruleVersion ?? '') }) : staff(ban.by);
    const ended = ban.endedAtUnix
      ? `${say('people.ban.ended')} ${time(ban.endedAtUnix)}${ban.liftedBy ? ` ${say('people.by')} ${staff(ban.liftedBy)}` : ''}${ban.liftReason ? quote(ban.liftReason) : ''}` : '';
    const review = ban.reviewAskedAtUnix ? `<p class="field-hint">${say('safety.review_asked')} ${time(ban.reviewAskedAtUnix)}</p>` : '';
    return `${quote(ban.reason)}<p class="field-hint">${time(ban.startedAtUnix)} &middot; ${say('people.by')} ${who} &middot; ${ban.endsAtUnix ? `${say('people.until')} ${time(ban.endsAtUnix)}` : say('people.lasts.for_good')}${ban.caseId ? ` &middot; ${pageLink(`/reports?case=${Number(ban.caseId)}`, say('people.case', { id: String(ban.caseId) }))}` : ''}</p>${review}${ended ? `<div class="field-hint">${ended}</div>` : ''}${ban.evidence ? `<details><summary>${say('people.evidence')}</summary>${details(ban.evidence)}</details>` : ''}`;
  }

  function historyOf(row) {
    const list = (title, items, draw) => `<section><h3>${say(title)}</h3>${items.length ? `<ul class="entries">${items.map((item) => `<li>${draw(item)}</li>`).join('')}</ul>` : `<p class="muted">${say('people.history.none')}</p>`}</section>`;
    return [
      list('people.history.bans', row.bans, banHistory),
      list('people.history.warnings', row.warningList, (item) => `${quote(item.reason)}<p class="field-hint">${time(item.atUnix)} &middot; ${say('people.by')} ${staff(item.by)}</p>`),
      list('people.history.mutes', row.mutes, (item) => `${quote(item.reason)}<p class="field-hint">${item.channelId ? say('people.mute.channel', { id: String(item.channelId) }) : say('people.mute.everywhere')} &middot; ${say('people.by')} ${staff(item.by)} &middot; ${item.endsAtUnix ? `${say('people.until')} ${time(item.endsAtUnix)}` : say('people.lasts.for_good')}</p>${row.id !== ownId && can('user:mute') ? button('unmute', t('people.unmute'), { id: item.channelId ?? '', about: item.channelId ? '' : t('people.mute.everywhere') }) : ''}`),
      list('people.history.cases', row.cases, (item) => `${can('reports:read') ? pageLink(`${item.subjectKind === 'anticheat' ? '/anticheat' : '/reports'}${search({ case: Number(item.caseId), shard: pageShard() })}`, say('people.case', { id: String(item.caseId) })) : say('people.case', { id: String(item.caseId) })} ${escapeHtml(named('safety.kind', item.subjectKind))} ${statusChip(item.decision ? named('safety.decision', item.decision) : named('safety.status', item.status), item.status === 'open' ? 'warn' : '')} <span class="field-hint">${time(item.openedAtUnix)}</span>`)
    ].join('');
  }

  function playerActions(row) {
    const own = row.id === ownId;
    if (own && !mayGrantSelf(row)) return '';
    const group = (title, items) => {
      const actions = items.filter(Boolean).join('');
      return actions ? `<div><h3>${escapeHtml(title)}</h3><div class="button-row">${actions}</div></div>` : '';
    };
    const groups = [
      own ? '' : group(t('people.controls.access'), [
        row.canViewGame && button('view', t('people.view')),
        row.canVerifyEmail && row.personal?.email && button('verify-email', t('people.verify_email'), { tone: 'danger' })
      ]),
      own ? '' : group(t('people.controls.moderation'), [
        can('user:warn') && button('warn', t('people.warn')),
        can('user:mute') && button('mute', t('people.mute')),
        can('user:ban') && (row.banned ? button('unban', t('people.unban')) : button('ban', t('people.ban'), { tone: 'danger' }))
      ]),
      group(t('people.controls.payments'), [
        can('payments:refund') && button('dark-matter', t('people.dark_matter')),
        can('payments:refund') && button('gift', t('people.gift')),
        mayGiveShopItem() && button('shop-grant', t('people.shop.title'))
      ])
    ].join('');
    return groups ? section(t('people.controls.title'), `<div class="player-actions">${groups}</div>`) : '';
  }

  function playerChecks(row) {
    const v = row.personal?.verification;
    if (!v || row.personal.isBot) return '';
    const check = (title, active, date, isFactor = false, extra = '') => {
      const label = isFactor ? t(active ? 'people.controls.active' : 'people.controls.inactive')
        : t(active ? 'people.controls.verified' : 'people.verify_email.pending');
      const when = date ? extra + time(date) : say('people.controls.unknown');
      return `<div><dt>${escapeHtml(title)}</dt><dd>${statusChip(label, active ? 'good' : '')}${active ? `<small>${when}</small>` : ''}</dd></div>`;
    };
    return section(t('people.controls.checks'), `<dl class="player-checks">${[
      check(t('people.email'), row.personal.emailVerified, v.emailAtUnix),
      check(t('people.controls.phone'), v.phoneVerified, v.phoneAtUnix),
      check(t('people.controls.totp'), Boolean(v.authenticatorAtUnix), v.authenticatorAtUnix, true),
      check(t('people.controls.keys') + ' · ' + formatNumber(v.passkeys), v.passkeys > 0, v.lastPasskeyAtUnix, true, say('people.controls.latest') + ' · ')
    ].join('')}</dl>`);
  }

  function rankingAction(row) {
    if (row.canManageLeaderboard !== true || typeof row.leaderboardHidden !== 'boolean'
        || !can('universe:manage') || (String(row.id) === String(ownId) && !mayGrantSelf(row))) return null;
    return row.leaderboardHidden
      ? { hidden: false, label: t('people.ranking.show'), effect: t('people.ranking.show_effect'), done: t('people.ranking.restored') }
      : { hidden: true, label: t('people.ranking.hide'), effect: t('people.ranking.hide_effect'), done: t('people.ranking.removed') };
  }

  function rankingControl(row) {
    const action = rankingAction(row);
    if (!action) return '';
    return `<div class="player-ranking">${button('leaderboard', action.label)}
      <p class="field-hint">${escapeHtml(action.effect)}</p></div>`;
  }

  async function changeRanking(row, after) {
    const action = rankingAction(row);
    if (!action) return;
    return after(await change(`/api/admin/users/${row.id}/leaderboard`, {
      title: action.label, confirm: action.label, effect: action.effect, tone: 'danger',
      target: `${player(row.id, row.username, row.shardId)} · ${say('people.universe')} #${escapeHtml(row.universeId)}`,
      shardId: row.shardId, body: () => ({ hidden: action.hidden })
    }), action.done);
  }

  function passwordOptions(row) {
    const personal = row.personal;
    if (row.canManagePassword !== true || String(row.id) === String(ownId) ||
        !personal?.email || !personal.emailVerified || personal.isBot) return [];
    return [
      { mode: 'send', label: t('people.recovery.send'), effect: t('people.recovery.send_effect'), done: t('people.recovery.sent') },
      personal.passwordChangeRequired
        ? { mode: 'clear', label: t('people.recovery.clear'), effect: t('people.recovery.clear_effect'), done: t('people.recovery.cleared') }
        : { mode: 'require', label: t('people.recovery.require'), effect: t('people.recovery.require_effect'), done: t('people.recovery.required') }
    ];
  }

  function passwordRecovery(row) {
    const options = passwordOptions(row);
    if (!options.length) return '';
    return `<section class="stacked-form"><h3>${say('people.recovery.title')}</h3>
      ${row.personal.passwordChangeRequired ? `<p class="callout warn">${say('people.recovery.required')}</p>` : ''}
      <p class="field-hint">${say('people.recovery.hint')}</p>
      <div class="button-row">${options.map(({ mode, label }) => button('password-recovery', label, {
        value: mode, tone: mode === 'send' ? 'secondary' : 'danger'
      })).join('')}</div></section>`;
  }

  async function recoverPassword(row, mode, after) {
    const action = passwordOptions(row).find(option => option.mode === mode);
    if (!action) return;
    const expectedEmail = row.personal.email;
    return after(await change(`/api/admin/users/${row.id}/password-recovery`, {
      title: action.label, confirm: action.label, effect: action.effect, tone: 'danger',
      target: `${player(row.id, row.username)} · <bdi>${escapeHtml(expectedEmail)}</bdi>`,
      body: () => ({ expectedEmail, mode })
    }), action.done);
  }

  function personalOf(row) {
    if (!row.personal) return `<p>${say('people.personal.hidden')}</p>`;
    const { email, lastLoginAtUnix, sessions } = row.personal;
    return `<p class="field-hint">${say('people.personal.recorded')}</p>${facts([[t('people.email'), `<span dir="ltr">${escapeHtml(email)}</span> · ${say(row.personal.emailVerified ? 'people.verify_email.done' : 'people.verify_email.pending')}`], [t('people.last_login'), time(lastLoginAtUnix)]])}${passwordRecovery(row)}${dataTable({
      caption: t('people.sessions'),
      rows: sessions,
      empty: t('people.sessions.none'),
      columns: [
        { label: t('people.device'), html: (item) => item.device ? written(item.device) : say('people.device.unknown') },
        { label: t('people.started'), html: (item) => time(item.startedAtUnix) },
        { label: t('people.used'), html: (item) => time(item.lastUsedAtUnix) },
        { label: t('people.state'), html: (item) => statusChip(t(item.open ? 'people.session.open' : 'people.session.over'), item.open ? 'good' : '') }
      ]
    })}`;
  }

  const ledgerOf = (row) => dataTable({
    caption: t('people.ledger'),
    rows: row.darkMatterLedger,
    empty: t('people.ledger.none'),
    columns: [
      { label: t('people.when'), html: (item) => time(item.atUnix) },
      { label: t('people.amount'), value: (item) => signed(item.amount), number: true },
      { label: t('people.balance'), value: (item) => formatNumber(item.balanceAfter), number: true },
      { label: t('people.kind'), value: (item) => pretty(item.kind) },
      { label: t('people.reason'), html: (item) => item.reason ? written(item.reason) : nothing },
      { label: t('people.by_whom'), html: (item) => staff(item.by) }
    ]
  });

  /** Starts a look at the game and hands over the link, which works once. */
  openPlayerView = viewGame;
  async function viewGame({ id, username: name, universeId, shardId = pageShard() }) {
    const view = await change(`/api/admin/users/${id}/view`, {
      title: t('people.view'), target: player(id, name, shardId), shardId, effect: t('people.view.effect'), confirm: t('people.view.start'), tone: ''
    });
    if (!view) return;
    countAgain();
    const site = meta('game-url');
    const dialog = document.createElement('dialog');
    dialog.setAttribute('aria-labelledby', 'view-title');
    dialog.innerHTML = `<h2 id="view-title">${say('people.view.ready')}</h2><p>${player(id, name, shardId)}</p><p>${say(site ? 'people.view.link' : 'people.view.no_site')}</p>
      <div class="dialog-actions"><button type="button" class="secondary" data-end>${say('people.view.end')}</button>${site ? `<a class="button" target="_blank" rel="noopener noreferrer" data-open href="${escapeHtml(`${site}/staff-view#${new URLSearchParams({ code: view.code, universe: String(universeId) })}`)}">${say('people.view.open')}</a>` : ''}</div>`;
    document.body.append(dialog);
    $('[data-open]', dialog)?.addEventListener('click', () => window.setTimeout(() => dialog.close(), 0));
    $('[data-end]', dialog).addEventListener('click', async (event) => withButtonLock(event.currentTarget, async () => { if (await endView(view.viewId, shardId)) dialog.close(); }));
    dialog.addEventListener('close', () => { dialog.remove(); showRunningView(); }, { once: true });
    openDialog(dialog);
  }

  async function endView(viewId, shardId) {
    const ended = await captureApi(`/api/admin/views/${Number(viewId)}/end`, { method: 'POST', headers: shardOf({ shardId }), body: jsonBody({ commandId: crypto.randomUUID() }) });
    countAgain();
    if (ended.ok || ended.code === 'view_over') {
      done(t('people.view.ended'));
      return true;
    }
    notify({ tone: 'danger', text: ended.error });
    return false;
  }

  /** The look that this person has open, wherever it was started. */
  async function showRunningView() {
    const slot = $('[data-running-view]');
    if (!slot) return;
    const { view } = await whatWaits();
    slot.hidden = !view;
    slot.innerHTML = view ? `<p><strong>${say('people.view.running')} ${player(view.playerId, view.playerName)}</strong> <span>${say('people.until')} ${time(view.endsAtUnix)}</span></p>${button('end-view', t('people.view.end'), { id: view.viewId })}` : '';
    if (view) wireActions(slot, { 'end-view': async (pressed) => { if (await endView(pressed.dataset.id)) await showRunningView(); } });
  }

  function playerActionHandlers(row, actions) {
    if (row.id !== ownId) return actions;
    const allowed = ['refresh-presence'];
    if (mayGrantSelf(row)) {
      if (can('game:resources')) allowed.push('resources', 'units', 'building', 'research', 'queue-building', 'cancel-building');
      if (can('user:write')) allowed.push('move');
      if (can('fleet:manage')) allowed.push('recall');
      if (rankingAction(row)) allowed.push('leaderboard');
      if (can('payments:refund')) allowed.push('dark-matter', 'gift');
      if (mayGiveShopItem()) allowed.push('shop-grant');
    }
    if (mayGrantSelf(row) && (can('game:resources') || can('user:write'))) {
      allowed.push('planet-detail', 'planet-list');
      if (can('game:resources')) allowed.push('planet-metadata');
    }
    return Object.fromEntries(allowed.filter(name => actions[name]).map(name => [name, actions[name]]));
  }

  // The same limits, review steps and audit reason apply to both directions.
  function playerValue(row, operation, options) {
    const path = `/api/admin/users/${row.id}/${operation}`;
    if (row.id === ownId && (!mayGrantSelf(row) ||
        !can(operation === 'dark-matter' ? 'payments:refund' : 'game:resources'))) return null;
    return change(path, options);
  }

  function changeResources(row, site, kind) {
    return playerValue(row, 'resources', {
      title: t('people.resources.title'),
      target: `${player(row.id, row.username)} &middot; ${siteName(site, kind === 'moon')}`,
      fields: RESOURCES.map((name) => ({ name, label: RESOURCE_LABELS[name](), type: 'number', value: '0', hint: t('people.resources.has', { amount: formatNumber(Math.floor(numeric(site[name]))) }), attributes: 'step="1"', required: true })),
      effect: t('people.resources.effect'),
      confirm: t('people.resources.confirm'),
      body: ({ values }) => ({ [`${kind}Id`]: site.id, ...Object.fromEntries(RESOURCES.map((name) => [name, Number(values[name].value)])) })
    }, site);
  }

  function changeUnits(row, site, kind) {
    const offered = [...SHIPS, ...DEFENCES].filter((key) => key in site && !(kind === 'moon' && ['solar_satellite', 'excavator'].includes(key)));
    return playerValue(row, 'units', {
      title: t('people.units.title'),
      target: `${player(row.id, row.username)} &middot; ${siteName(site, kind === 'moon')}`,
      fields: [
        { name: 'unit', label: t('people.units.kind'), required: true, options: [['', t('people.units.choose')], ...offered.map((key) => [key, `${pretty(key)} (${formatNumber(site[key])})`])] },
        { name: 'count', label: t('people.units.count'), type: 'number', required: true, attributes: 'step="1"', hint: t('people.change.hint') }
      ],
      effect: t('people.resources.effect'),
      confirm: t('people.units.confirm'),
      body: ({ values }) => ({ [`${kind}Id`]: site.id, units: { [values.unit.value]: Number(values.count.value) } })
    });
  }

  function changeResearch(row) {
    return playerValue(row, 'research', {
      title: t('people.research.change'),
      target: player(row.id, row.username),
      fields: [
        { name: 'technology', label: t('people.research'), required: true, options: [['', t('people.research.choose')], ...row.researchOptions.map(key => [key, `${pretty(key)} (${numeric(row.research?.[key])})`])] },
        { name: 'level', label: t('people.building.level'), type: 'number', required: true, attributes: 'min="0" max="100" step="1"' }
      ],
      effect: t('people.research.effect'),
      confirm: t('people.building.confirm'),
      body: ({ values }) => ({ technology: values.technology.value, expectedLevel: numeric(row.research?.[values.technology.value]), level: Number(values.level.value) })
    });
  }

  function changeBuilding(row, site, kind) {
    const offered = BUILDINGS.filter((key) => key in site);
    return playerValue(row, 'buildings', {
      title: t('people.building.title'),
      target: `${player(row.id, row.username)} &middot; ${siteName(site, kind === 'moon')}`,
      fields: [
        { name: 'building', label: t('people.building'), required: true, options: [['', t('people.building.choose')], ...offered.map((key) => [key, `${pretty(key)} (${numeric(site[key])})`])] },
        { name: 'level', label: t('people.building.level'), type: 'number', required: true, attributes: 'min="0" max="100" step="1"' }
      ],
      effect: t('people.building.effect'),
      confirm: t('people.building.confirm'),
      body: ({ values }) => ({ [`${kind}Id`]: site.id, building: values.building.value, level: Number(values.level.value) })
    }, site);
  }

  function movePlanet(row, site) {
    return change(`/api/admin/planets/${site.id}/move`, {
      title: t('people.move.title'),
      target: `${player(row.id, row.username)} &middot; ${siteName(site)}`,
      fields: ['galaxy', 'system', 'position'].map((name) => ({ name, label: t(`people.move.${name}`), type: 'number', value: String(site[name]), required: true, attributes: 'min="1" step="1"' })),
      effect: (form) => t('people.move.effect', { from: place(site), to: place({ galaxy: form.elements.galaxy.value, system: form.elements.system.value, position: form.elements.position.value }) }),
      confirm: t('people.move'),
      body: ({ values }) => ({ galaxy: Number(values.galaxy.value), system: Number(values.system.value), position: Number(values.position.value) })
    });
  }

  /** A sanction may name the case it follows from, which then can be decided. */
  const caseField = (row, chosen) => {
    const open = (row.cases || []).filter((item) => item.status === 'open');
    if (!open.length) return [];
    return [{ name: 'case', label: t('people.for_case'), value: chosen || '', options: [['', t('people.for_case.none')], ...open.map((item) => [item.caseId, `${t('people.case', { id: String(item.caseId) })}, ${named('safety.kind', item.subjectKind)}`])] }];
  };
  const caseOf = ({ values }) => values.case?.value ? { caseId: Number(values.case.value) } : {};

  function banPlayer(row, caseId) {
    const span = lasting(BAN_CHOICES);
    return change(`/api/admin/users/${row.id}/block`, {
      shardId: row.shardId, title: t('people.ban.title'),
      target: player(row.id, row.username, row.shardId),
      fields: [...span.fields, ...caseField(row, caseId)],
      wire: span.wire,
      effect: (form) => span.text(form, { open: 'people.ban.effect', until: 'people.ban.until', good: 'people.ban.good' }),
      reasonHint: t('people.reason.player_reads'),
      confirm: t('people.ban.confirm'),
      body: (sent) => ({ endsAtUnix: span.take(sent.form), ...caseOf(sent) })
    });
  }

  const warnPlayer = (row, caseId) => change(`/api/admin/users/${row.id}/warn`, {
    shardId: row.shardId, title: t('people.warn.title'), target: player(row.id, row.username, row.shardId), fields: caseField(row, caseId), effect: t('people.warn.effect'),
    reasonHint: t('people.reason.player_reads'), confirm: t('people.warn'), body: caseOf
  });

  function mutePlayer(row, channelId = null) {
    const span = lasting(MUTE_CHOICES);
    return change(`/api/admin/users/${row.id}/mute`, {
      shardId: row.shardId, title: t('people.mute.title'),
      target: `${player(row.id, row.username, row.shardId)}${channelId ? ` &middot; ${say('people.mute.channel', { id: String(channelId) })}` : ` &middot; ${say('people.mute.everywhere')}`}`,
      fields: span.fields,
      wire: span.wire,
      effect: (form) => span.text(form, { open: 'people.mute.effect', until: 'people.mute.until', good: 'people.mute.good' }),
      reasonHint: t('people.reason.player_reads'),
      confirm: t('people.mute'),
      body: (sent) => ({ endsAtUnix: span.take(sent.form), ...(channelId ? { channelId } : {}) })
    });
  }

  const recallFleet = (fleetId, about) => change(`/api/admin/fleets/${Number(fleetId)}/recall`, {
    title: t('people.recall.title', { id: String(fleetId) }), target: about, effect: t('people.recall.effect'), confirm: t('people.recall')
  });

  async function showPlayer(root, id) {
    let tab = 'colonies', selectedPlanet;
    async function load() {
      loading(root, t('people.loading'));
      let row;
      try { [row] = await Promise.all([rowApi(`/api/admin/users/${id}`), knowMyself()]); }
      catch (error) { return failure(root, error, load); }
      const own = row.id === ownId;
      const readOnly = own && !mayGrantSelf(row);
      const tools = playerActions(row);
      const awards = [
        row.banned && statusChip(t('people.banned'), 'danger'),
        row.onVacation && statusChip(t('people.vacation')),
        inactivityChip(row),
        row.roles.length && statusChip(row.roles.map(pretty).join(', '), 'good'),
        ...(row.badges || []).map(badge => badgeToken(badgePicture(badge), badge.name, badge.description))
      ].filter(Boolean).join('');
      const levels = Object.entries(row.research || {}).filter(([, level]) => numeric(level) > 0);
      root.innerHTML = `${back('/players', t('people.back'))}
        <section class="panel player-head"><h2>${written(row.username)}</h2>
          ${playerPresence(row, true)}
          ${awards ? `<div class="profile-awards">${awards}</div>` : ''}
          ${own ? `<p class="callout warn">${say(mayGrantSelf(row) ? 'people.own.grants' : 'people.own')}${rankingAction(row) ? ' ' + say('people.ranking.self') : ''}</p>` : ''}
          ${facts([[t('people.leaderboard'), playerRanking(row)], [t('people.universe'), escapeHtml(String(row.universeId))], [t('people.alliance'), row.allianceTag ? written(row.allianceTag) : nothing], [t('people.score'), escapeHtml(formatNumber(row.totalScore))], [t('people.dark_matter'), icon('darkMatter') + ' ' + escapeHtml(formatNumber(row.darkMatter))], [t('people.in_flight'), escapeHtml(formatNumber(row.fleetsInFlight))], [t('people.registered'), time(row.registeredAtUnix)]])}
          ${rankingControl(row)}
        </section>
        ${row.isBot && !own && can('bot:manage') ? '<div data-player-bot></div>' : ''}
        ${tools}${playerChecks(row)}
        <section class="panel">${tabbed(t('people.parts'), [
          ['colonies', t('people.colonies'), '<div data-colony-view></div>'],
          ['work', t('people.work'), `${dataTable({
            caption: t('people.fleets'), rows: row.fleets, empty: t('people.fleets.none'), columns: [
              { label: t('people.fleet'), value: (item) => `${pretty(item.missionType)} ${item.fleetId}` },
              { label: t('people.state'), html: (item) => `${escapeHtml(pretty(item.status))}${numeric(item.failedAttempts) ? ` ${statusChip(t('people.failed_tries', { count: item.failedAttempts }), 'danger')}` : ''}` },
              { label: t('people.due'), html: (item) => time(item.dueAtUnix) },
              { label: t('people.cargo'), html: (item) => costList(item.cargo) },
              { label: t('people.action'), html: (item) => !readOnly && can('fleet:manage') && ['outbound', 'holding'].includes(item.status) ? button('recall', t('people.recall'), { id: item.fleetId, about: String(item.fleetId) }) : nothing }
            ]
          })}${playerOrders(row, readOnly)}`],
          ['research', t('people.research'), ((!own || mayGrantSelf(row)) && can('game:resources') && row.researchOptions?.length ? button('research', t('people.research.change')) : '') + (levels.length ? `<ul class="amounts wide-amounts">${levels.map(([key, level]) => `<li><span>${escapeHtml(pretty(key))}</span> <strong>${escapeHtml(formatNumber(level))}</strong></li>`).join('')}</ul>` : emptyState(t('people.research.none')))],
          ['history', t('people.history'), `<div class="history">${historyOf(row)}</div>`],
          ['personal', t('people.personal'), personalOf(row)],
          row.darkMatterLedger && ['ledger', t('people.ledger'), ledgerOf(row)],
          can('security:manage') && ['tokens', t('watch.tokens.title'), '<div data-tokens></div>']
        ], tab)}</section>`;
      wireTabs($('[role="tablist"]', root), (chosen) => { tab = chosen.dataset.tab; });
      function showColonies(target, focus) {
        const host = $('[data-colony-view]', root);
        const chosen = !readOnly && (can('game:resources') || can('user:write')) && row.planets.find(item => item.id === target);
        selectedPlanet = chosen?.id;
        host.innerHTML = chosen ? planetDetail(row, chosen) : colonyTable(row, readOnly);
        if (focus) {
          const destination = chosen ? $('#planet-editor-title', host) : $(`[data-act="planet-detail"][data-id="${focus}"]`, host);
          destination?.focus();
        }
      }
      showColonies(selectedPlanet, selectedPlanet && tab === 'colonies' ? selectedPlanet : null);
      const site = (pressed) => (pressed.dataset.value === 'moon' ? row.moons : row.planets).find((item) => String(item.id) === pressed.dataset.id);
      const after = async (changed, text) => {
        if (!changed) return;
        if (changed.waiting === true) notify({ tone: 'warn', text: t('shell.grant_waiting') });
        else done(text);
        await load();
      };
      wireActions(root, playerActionHandlers(row, {
        'refresh-presence': async pressed => {
          const updated = await rowApi(`/api/admin/users/${id}`);
          if (!pressed.isConnected) return;
          const line = pressed.closest('.button-row');
          line.outerHTML = playerPresence(updated, true);
          $('[data-act="refresh-presence"]', root)?.focus({ preventScroll: true });
        },
        research: async () => after(await changeResearch(row), t('people.research.done')),
        view: () => viewGame(row),
        leaderboard: () => changeRanking(row, after),
        'password-recovery': pressed => recoverPassword(row, pressed.dataset.value, after),
        'verify-email': async () => after(await change(`/api/admin/users/${row.id}/verify-email`, {
          title: t('people.verify_email'),
          target: `${player(row.id, row.username)} · <bdi>${escapeHtml(row.personal.email)}</bdi>`,
          effect: t('people.verify_email.effect'),
          confirm: t('people.verify_email'),
          body: () => ({ expectedEmail: row.personal.email })
        }), t('people.verify_email.done')),
        warn: async () => after(await warnPlayer(row), t('people.warn.done')),
        mute: async () => after(await mutePlayer(row), t('people.mute.done')),
        unmute: async (pressed) => after(await change(`/api/admin/users/${row.id}/unmute`, { title: t('people.unmute.title'), target: player(row.id, row.username), confirm: t('people.unmute'), tone: '', body: () => pressed.dataset.id ? { channelId: Number(pressed.dataset.id) } : {} }), t('people.unmute.done')),
        ban: async () => after(await banPlayer(row), t('people.ban.done')),
        unban: async () => after(await change(`/api/admin/users/${row.id}/unblock`, { title: t('people.unban.title'), target: player(row.id, row.username), effect: t('people.unban.effect'), confirm: t('people.unban'), tone: '' }), t('people.unban.done')),
        'dark-matter': async () => after(await playerValue(row, 'dark-matter', {
          title: t('people.dark_matter.title'), target: player(row.id, row.username), effect: t('people.dark_matter.effect', { amount: formatNumber(row.darkMatter) }), confirm: t('people.dark_matter.confirm'),
          fields: [{ name: 'amount', label: t('people.amount'), type: 'number', required: true, hint: t('people.change.hint'), attributes: 'step="1"' }],
          body: ({ values }) => ({ amount: Number(values.amount.value) })
        }), t('people.changed')),
        gift: async () => after(await giveSomething(row), t('people.gift.done')),
        'shop-grant': async () => {
          const request = await giveShopItem(row);
          if (!request) return;
          if (request.waiting) notify({ tone: 'warn', text: t('people.shop.waiting') });
          else done(t('people.gift.done'));
          await load();
        },
        'planet-detail': pressed => showColonies(Number(pressed.dataset.id), true),
        'planet-list': () => showColonies(null, selectedPlanet),
        'planet-metadata': async pressed => after(await editPlanet(row, site(pressed)), t('people.editor.done')),
        resources: async (pressed) => after(await changeResources(row, site(pressed), pressed.dataset.value), t('people.changed')),
        units: async (pressed) => after(await changeUnits(row, site(pressed), pressed.dataset.value), t('people.changed')),
        'queue-building': async (pressed) => after(await queueBuilding(row, site(pressed), pressed.dataset.value), t('people.changed')),
        'cancel-building': async (pressed) => after(await cancelBuilding(row, row.orders.find((item) => item.kind === 'building' && String(item.orderId) === pressed.dataset.id)), t('people.changed')),
        building: async (pressed) => after(await changeBuilding(row, site(pressed), pressed.dataset.value), t('people.changed')),
        move: async (pressed) => after(await movePlanet(row, row.planets.find((item) => String(item.id) === pressed.dataset.id)), t('people.move.done')),
        recall: async (pressed) => after(await recallFleet(pressed.dataset.id, player(row.id, row.username)), t('people.recall.done'))
      }));
      finish(root);
      const botTools = $('[data-player-bot]', root);
      if (botTools) await showPlayerBot(botTools, { ...row, shardId: row.shardId ?? pageShard() }, load);
      showTokens($('[data-tokens]', root), row);
      showRunningView().catch((error) => notify({ tone: 'danger', text: error.message }));
    }
    await load();
  }

