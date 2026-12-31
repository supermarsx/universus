  // --- Seasons and score checks, one universe at a time ----------------------------

  /**
   * Asks which universe, then `load(panel, universe, on)`. `on` are the headers
   * of its server, if there are several. The address keeps the choice.
   */
  function perUniverse(root, load) {
    return loadPanel(root, () => staffApi('/api/admin/places'), ({ shards, universes }) => {
      const open = universes.filter(({ mergedInto }) => !mergedInto);
      if (!open.length) { root.innerHTML = section(t('configuration.bots.universe'), `<p>${escapeHtml(t('configuration.bots.no_universe'))}</p>`); return; }
      const wanted = staffAddress().searchParams.get('universe');
      const chosen = open.find(({ id }) => String(id) === wanted);
      if (wanted && !chosen && staffAddress().searchParams.get('tab') === 'events') {
        root.innerHTML = section(t('configuration.timed.title'), `<p role="alert">${escapeHtml(t('configuration.settings.unavailable'))}</p>`);
        return;
      }
      const first = chosen || open[0];
      root.innerHTML = `<div class="toolbar"><label for="one-universe">${escapeHtml(t('configuration.bots.universe'))}<select id="one-universe">${open.map(({ id, name }) => `<option value="${escapeHtml(id)}"${id === first.id ? ' selected' : ''}>${escapeHtml(name)}</option>`).join('')}</select></label></div><div data-panel></div>`;
      const show = (universe) => load($('[data-panel]', root), universe, shards.length > 1 ? shardOf(universe) : {});
      $('#one-universe', root).addEventListener('change', (event) => {
        const universe = open.find(({ id }) => String(id) === event.target.value);
        const address = staffAddress();
        address.searchParams.set('universe', universe.id);
        replaceStaffAddress(address);
        show(universe);
      });
      show(first);
    });
  }

  const SCORES = ['total', 'economy', 'research', 'military'];
  const scoreName = (key) => texts[`name.score.${key}`] ? t(`name.score.${key}`) : pretty(key);
  const SEASON_TONES = { scheduled: 'info', running: 'good', closed: '', cancelled: 'warn' };

  registerView('seasons', (root) => {
    const params = staffAddress().searchParams;
    if (params.get('tab') === 'new-event') return showNewPlayerEvent(root, params.get('universe'));
    return perUniverse(root, (target, universe, on) => {
      if (!canManagePlayerEvents()) return showCompetitionSeasons(target, universe, on);
      return tabbedView(target, universe.name, [
        { name: 'seasons', title: t('configuration.seasons.title'), load: panel => showCompetitionSeasons(panel, universe, on) },
        { name: 'events', title: t('configuration.timed.title'), load: panel => showPlayerEvents(panel, universe) }
      ], { universe: universe.id });
    });
  });

  function showCompetitionSeasons(target, universe, on) {
    const route = `/api/admin/seasons/${universe.id}`;
    let cosmetics = [];
    const read = async () => {
      const data = await staffApi(route, { headers: on });
      cosmetics = data.cosmetics || [];
      return data.seasons;
    };
    const steps = (rewards) => rewards.map(({ toRank, darkMatter: amount, cosmetic }) => [
      t('configuration.seasons.step', { rank: formatNumber(toRank), amount: formatNumber(amount) }),
      cosmetic && (cosmetics.find((item) => item.code === cosmetic)?.name || cosmetic)
    ].filter(Boolean).join(' + '));
    // Each step counts for the places after the one before it.
    const together = (rewards) => rewards.reduce(([sum, before], { toRank, darkMatter: amount }) => [sum + (toRank - before) * amount, toRank], [0, 0])[0];
    const total = (rewards) => t('configuration.seasons.together', { amount: formatNumber(together(rewards)) });
    const state = (season) => t(`configuration.seasons.state.${season.state === 'closed' && !season.final ? 'counting' : season.state}`);

    return loadPanel(target, read, (seasons, seen, reload) => {
      target.innerHTML = section(t('configuration.seasons.title'), dataTable({ caption: t('configuration.seasons.caption', { universe: universe.name }), rows: seasons, empty: t('configuration.seasons.empty'), columns: [
        { label: t('configuration.name'), html: (season) => `${escapeHtml(season.name)}${season.description ? `<span class="row-note">${escapeHtml(season.description)}</span>` : ''}` },
        { label: t('configuration.seasons.score'), html: (season) => `${escapeHtml(scoreName(season.category))}<span class="row-note">${escapeHtml(t(`configuration.seasons.basis.${season.basis}`))}</span>` },
        { label: t('configuration.shop.period'), value: (season) => `${when(season.startsAtUnix)} – ${when(season.endsAtUnix)}` },
        { label: t('configuration.seasons.rewards'), html: (season) => season.rewards.length ? `${steps(season.rewards).map(escapeHtml).join('<br>')}<span class="row-note">${escapeHtml(total(season.rewards))}</span>` : escapeHtml(t('configuration.none')) },
        { label: t('configuration.payments.state'), html: (season) => statusChip(state(season), SEASON_TONES[season.state]) },
        { label: t('configuration.actions'), html: (season) => season.final || season.state === 'cancelled' ? '–' : actButton('cancel', season.id, t('configuration.seasons.cancel'), season.name, 'danger') }
      ] }), { text: t('configuration.seasons.text'), action: `<button type="button" class="secondary compact-button" data-act="create">${icon('plus')}${escapeHtml(t('configuration.seasons.create'))}</button>` });

      wireActions(target, {
        create: () => {
          const now = Math.floor(Date.now() / 60000) * 60;
          return changeSomething({
            title: `${t('configuration.seasons.create')}: ${universe.name}`, text: t('configuration.seasons.create_text'), seen, shard: on, command: true, reload, isNew: true, confirm: t('configuration.seasons.create'),
            fields: [
              { name: 'name', label: t('configuration.name'), max: 100, hint: t('configuration.seasons.name_hint') },
              { name: 'description', label: t('configuration.seasons.description'), type: 'area', max: 1000, optional: true },
              { name: 'category', label: t('configuration.seasons.score'), type: 'choice', options: SCORES.map((key) => [key, scoreName(key)]) },
              { name: 'basis', label: t('configuration.seasons.basis'), type: 'choice', options: ['gain', 'score'].map((key) => [key, t(`configuration.seasons.basis.${key}`)]) },
              { name: 'startsAtUnix', label: t('configuration.starts'), type: 'time' },
              { name: 'endsAtUnix', label: t('configuration.ends'), type: 'time', hint: t('configuration.seasons.ends_hint') },
              {
                name: 'rewards', label: t('configuration.seasons.rewards'), type: 'table', add: t('configuration.seasons.add_step'), hint: t('configuration.seasons.rewards_hint'),
                columns: [
                  { name: 'toRank', label: t('configuration.seasons.to_rank'), type: 'whole', min: 1, max: 1000 },
                  { name: 'darkMatter', label: t('people.dark_matter'), type: 'whole', min: 0, max: 50000 },
                  { name: 'cosmetic', label: t('configuration.shop.category.cosmetic'), type: 'choice', optional: true,
                    options: cosmetics.map(({ code, name, price }) => [code, name + ' · ' + formatNumber(price) + ' ' + t('people.dark_matter')]) }
                ],
                showRow: (step) => steps([step])[0], summary: (rewards) => rewards.length ? total(rewards) : '',
                check: (rewards) => rewards.length > 10 || rewards.some((step, at) => (!step.darkMatter && !step.cosmetic) || (at && (step.toRank <= rewards[at - 1].toRank || step.darkMatter > rewards[at - 1].darkMatter))) ? t('configuration.seasons.rewards_wrong') : ''
              }
            ],
            values: { name: '', description: null, category: 'total', basis: 'gain', startsAtUnix: now + 3600, endsAtUnix: now + 3600 + 28 * 86400, rewards: [{ toRank: 1, darkMatter: 1000 }] },
            wrong: ({ code }) => code === 'dates' ? 'endsAtUnix' : code,
            request: ({ description, ...values }) => ({ path: `/api/admin/seasons/${universe.id}`, body: { ...values, description: description || '' } })
          });
        },
        cancel: (id) => {
          const season = seasons.find((one) => String(one.id) === id);
          return changeSomething({
            title: `${t('configuration.seasons.cancel')}: ${season.name}`, text: t('configuration.seasons.cancel_text'), seen, shard: on, command: true, reload, danger: true, confirm: t('configuration.seasons.cancel'),
            rows: [[t('configuration.payments.state'), state(season), t('configuration.seasons.state.cancelled')]],
            request: () => ({ path: `/api/admin/seasons/${universe.id}/${season.id}/cancel` }),
            current: async () => ({ [t('configuration.payments.state')]: state((await read()).find((one) => one.id === season.id)) })
          });
        }
      });
    });
  }

  // Nothing is changed here: the check only reports (RNK-010).
  registerView('score-checks', (root) => perUniverse(root, (target, universe, on) => {
    const player = (id) => can('user:read')
      ? `<a href="${escapeHtml(`${apiPrefix}/players?${new URLSearchParams({ id, ...(on['X-Universus-Shard'] ? { shard: on['X-Universus-Shard'] } : {}) })}`)}">#${escapeHtml(id)}</a>`
      : `#${escapeHtml(id)}`;
    return loadPanel(target, () => staffApi(`/api/admin/score-checks/${universe.id}`, { headers: on }), ({ checks, differences }) => {
      target.innerHTML = `${section(t('configuration.checks.differences'), `${checks.length ? '' : `<p class="callout">${escapeHtml(t('configuration.checks.never'))}</p>`}${dataTable({ caption: t('configuration.checks.differences_caption', { universe: universe.name }), rows: differences, empty: t(checks.length ? 'configuration.checks.no_differences' : 'configuration.checks.nothing_checked'), columns: [
        { label: t('configuration.checks.player'), html: (found) => player(found.userId) },
        { label: t('configuration.seasons.score'), value: (found) => scoreName(found.category) },
        { label: t('configuration.checks.stored'), number: true, value: (found) => formatNumber(found.storedResources) },
        { label: t('configuration.checks.recounted'), number: true, value: (found) => formatNumber(found.recountedResources) },
        { label: t('configuration.checks.difference'), number: true, value: (found) => new Intl.NumberFormat(language, { signDisplay: 'exceptZero' }).format(found.storedResources - found.recountedResources) }
      ] })}`, { text: t('configuration.checks.text') })}
      ${section(t('configuration.checks.latest'), dataTable({ caption: t('configuration.checks.latest_caption'), rows: checks, empty: t('configuration.checks.never'), columns: [
        { label: t('configuration.checks.day'), value: (one) => showDay(one.day) },
        { label: t('configuration.checks.finished'), value: (one) => when(one.finishedAtUnix) },
        { label: t('configuration.shards.players'), number: true, value: (one) => formatNumber(one.players) },
        { label: t('configuration.checks.differences'), number: true, html: (one) => one.differences ? statusChip(formatNumber(one.differences), 'warn') : escapeHtml(formatNumber(0)) }
      ] }), { text: t('configuration.checks.latest_text') })}`;
    });
  }));

