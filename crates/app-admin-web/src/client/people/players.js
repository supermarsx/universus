  // --- Players: search and actions on several ----------------------------------

  const BAN_CHOICES = [DAY, 3 * DAY, 7 * DAY, 30 * DAY];

  const inactivityOptions = () => ['warning', 'inactive', 'long'].map(value => [value, t(`people.inactivity.${value}`)]);
  const inactivityChip = row => row.inactivity ? statusChip(t(`people.inactivity.${row.inactivity}`), row.inactivity === 'warning' ? 'warn' : '') : '';

  function playerChips(row) {
    return [
      row.banned ? statusChip(t('people.banned'), 'danger') : '',
      row.onVacation ? statusChip(t('people.vacation')) : '',
      inactivityChip(row),
      numeric(row.warnings) ? statusChip(t('people.warnings', { count: numeric(row.warnings) }), 'warn') : ''
    ].filter(Boolean).join(' ') || nothing;
  }

  /** Bans or warns up to 200 players, after the server has counted them. */
  async function actOnSeveral(kind, chosen, shardOfPlayer) {
    const ban = kind === 'block';
    const names = [...chosen.values()];
    const listed = names.slice(0, 8).join(', ') + (names.length > 8 ? ` ${t('people.several.more', { count: names.length - 8 })}` : '');
    const span = ban ? lasting(BAN_CHOICES) : null;
    const answer = await act({
      title: t(ban ? 'people.several.ban' : 'people.several.warn', { count: chosen.size }),
      target: written(listed),
      fields: ban ? span.fields : [],
      wire: span?.wire,
      effect: ban ? (form) => span.text(form, { open: 'people.ban.effect', until: 'people.ban.until', good: 'people.ban.good' }) : t('people.warn.effect'),
      confirm: t(ban ? 'people.several.ban_confirm' : 'people.several.warn_confirm', { count: chosen.size }),
      send: async ({ form, commandId, reason }) => {
        const body = { commandId, reason };
        if (ban) body.endsAtUnix = span.take(form);
        // Each shard counts and changes its own players.
        const parts = [...Map.groupBy(chosen.keys(), (id) => shardOfPlayer.get(id))].map(([shardId, userIds]) => ({ userIds, headers: shardOf({ shardId }) }));
        const send = ({ userIds, headers }, more = {}) => staffApi(`/api/admin/bulk/${kind}`, { method: 'POST', headers, body: jsonBody({ ...body, userIds, ...more }) });
        const counts = [];
        for (const part of parts) counts.push((await send(part)).count);
        const counted = { count: counts.reduce((sum, count) => sum + count, 0) };
        const sure = await confirmAction({ title: t(ban ? 'people.several.ban' : 'people.several.warn', { count: counted.count }), text: t('people.several.sure', { count: counted.count }), confirm: t(ban ? 'people.several.ban_confirm' : 'people.several.warn_confirm', { count: counted.count }), danger: true });
        if (!sure) throw new Error(t('people.not_done'));
        const results = [];
        // One after the other: a repeated try skips what is done already.
        for (const [index, part] of parts.entries()) results.push(...(await send(part, { confirmedCount: counts[index] })).results);
        return { results };
      }
    });
    if (!answer) return false;
    const failed = answer.results.filter((result) => !result.done);
    const succeeded = answer.results.length - failed.length;
    if (succeeded) done(t(ban ? 'people.several.banned' : 'people.several.warned', { count: succeeded }));
    failed.forEach((result) => notify({ tone: 'danger', text: `${chosen.get(result.userId) || result.userId}: ${requestError(409, result.error).message}` }));
    return true;
  }

  async function showPlayers(root) {
    // What was searched stays out of addresses, which are kept in logs. The
    // browser keeps it for the way back to this page.
    const before = window.history.state?.players || {};
    const several = can('user:ban') || can('user:warn');
    root.innerHTML = `<form class="toolbar search" role="search" method="post" novalidate>
        ${control({ name: 'search', label: t('people.search.name'), value: before.search || '', attributes: 'maxlength="60" autocomplete="off"' })}
        ${can('user:personal') ? control({ name: 'email', label: t('people.search.email'), type: 'text', value: before.email || '', attributes: 'maxlength="254" autocomplete="off" spellcheck="false" autocapitalize="none"' }) : ''}
        ${control({ name: 'banned', label: t('people.search.state'), value: before.banned || '', options: [['', t('people.search.all')], ['true', t('people.search.banned')], ['false', t('people.search.not_banned')]] })}
        ${can('user:personal') ? control({ name: 'inactivity', label: t('people.inactivity'), value: before.inactivity || '', options: [['', t('people.search.all')], ...inactivityOptions()] }) : ''}
        <button type="submit">${say('people.search')}</button>
      </form><section class="panel"><div data-list></div><div class="several" data-several hidden></div></section>`;
    const form = $('form', root);
    const list = $('[data-list]', root);
    const bar = $('[data-several]', root);
    const chosen = new Map();
    const shardOfPlayer = new Map();
    const drawBar = () => {
      bar.hidden = !chosen.size;
      bar.innerHTML = chosen.size ? `<strong role="status">${say('people.several.chosen', { count: chosen.size })}</strong>${can('user:warn') ? button('warn', t('people.warn')) : ''}${can('user:ban') ? button('block', t('people.ban'), { tone: 'danger' }) : ''}${button('none', t('people.several.none'))}` : '';
    };
    const show = () => {
      const filter = { search: form.elements.search.value.trim(), email: form.elements.email?.value.trim() || '', banned: form.elements.banned.value, inactivity: form.elements.inactivity?.value || '' };
      window.history.replaceState({ players: filter }, '');
      return pagedList(list, {
        label: t('people.list'),
        load: async ({ from, limit, headers }) => listed(await staffApi(`/api/admin/users${search({ ...filter, afterId: from, limit })}`, { headers }), 'players'),
        draw: (rows) => {
          rows.forEach((row) => shardOfPlayer.set(row.id, row.shardId));
          wireActions(list, { view: (pressed) => {
            const row = rows.find((item) => item.id === Number(pressed.dataset.id) && (item.shardId || undefined) === pressed.dataset.value);
            if (row?.canViewGame) return viewGame(row);
          } });
          return dataTable({
            caption: t('people.list'),
            rows,
            empty: t('people.none'),
            columns: [
              { label: t('people.name'), html: (row) => `${several ? `<input type="checkbox" class="pick" data-pick="${Number(row.id)}" aria-label="${escapeHtml(t('people.several.pick', { name: row.username }))}"${chosen.has(row.id) ? ' checked' : ''}> ` : ''}${player(row.id, row.username, row.shardId)}` },
              { label: t('people.id'), value: (row) => String(row.id), number: true },
              { label: t('people.universe'), value: (row) => String(row.universeId), number: true },
              { label: t('people.alliance'), html: (row) => row.allianceTag ? written(row.allianceTag) : nothing },
              { label: t('people.score'), value: (row) => formatNumber(row.totalScore), number: true },
              { label: t('people.registered'), html: (row) => time(row.registeredAtUnix) },
              { label: t('people.state'), html: playerChips },
              ...(rows.some((row) => row.canViewGame) ? [{
                label: t('people.action'),
                html: (row) => row.canViewGame ? button('view', t('people.view'), { id: row.id, value: row.shardId || '', about: row.username }) : nothing
              }] : [])
            ]
          });
        }
      });
    };
    form.addEventListener('submit', (event) => { event.preventDefault(); chosen.clear(); drawBar(); show(); });
    list.addEventListener('change', (event) => {
      const box = event.target.closest('[data-pick]');
      if (!box) return;
      const id = Number(box.dataset.pick);
      if (box.checked) chosen.set(id, $('a', box.parentElement)?.textContent || String(id));
      else chosen.delete(id);
      if (chosen.size > 200) {
        chosen.delete(id);
        box.checked = false;
        notify({ tone: 'warn', text: t('people.several.limit') });
      }
      drawBar();
    });
    const run = (kind) => async () => {
      if (!await actOnSeveral(kind, chosen, shardOfPlayer)) return;
      chosen.clear();
      drawBar();
      await show();
    };
    wireActions(bar, { warn: run('warn'), block: run('block'), none: async () => { chosen.clear(); drawBar(); $$('[data-pick]', list).forEach((box) => { box.checked = false; }); } });
    root.setAttribute('aria-busy', 'false');
    await show();
  }

  registerView('players', (root) => chosenId() ? showPlayer(root, chosenId()) : showPlayers(root));

