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

  // Numeric IDs can repeat across shards. Keep targets distinct through
  // pagination, review, confirmation and any per-player error messages.
  const playerKey = ({ shardId, id }) => JSON.stringify([shardId ?? null, id]);

  /** Bans or warns up to 200 players, after the server has counted them. */
  async function actOnSeveral(kind, chosen) {
    const ban = kind === 'block';
    const rows = [...chosen.values()];
    const listed = rows.map(row => `<li>${written(row.username)} <span class="row-note">${say('people.id')} ${Number(row.id)} &middot; ${say('people.universe')} ${Number(row.universeId)}</span></li>`).join('');
    const span = ban ? lasting(BAN_CHOICES) : null;
    const answer = await act({
      title: t(ban ? 'people.several.ban' : 'people.several.warn', { count: chosen.size }),
      target: `<ul class="player-review" tabindex="0" aria-label="${say('people.list')}">${listed}</ul>`,
      fields: ban ? span.fields : [],
      wire: span?.wire,
      effect: ban ? (form) => span.text(form, { open: 'people.ban.effect', until: 'people.ban.until', good: 'people.ban.good' }) : t('people.warn.effect'),
      confirm: t(ban ? 'people.several.ban_confirm' : 'people.several.warn_confirm', { count: chosen.size }),
      send: async ({ form, commandId, reason }) => {
        const body = { commandId, reason };
        if (ban) body.endsAtUnix = span.take(form);
        // Each shard counts and changes its own players.
        const parts = [...Map.groupBy(rows, row => row.shardId)].map(([shardId, members]) => ({
          shardId, userIds: members.map(row => row.id), headers: shardOf({ shardId })
        }));
        const send = ({ userIds, headers }, more = {}) => staffApi(`/api/admin/bulk/${kind}`, { method: 'POST', headers, body: jsonBody({ ...body, userIds, ...more }) });
        const counts = [];
        for (const part of parts) counts.push((await send(part)).count);
        const counted = { count: counts.reduce((sum, count) => sum + count, 0) };
        const sure = await confirmAction({ title: t(ban ? 'people.several.ban' : 'people.several.warn', { count: counted.count }), text: t('people.several.sure', { count: counted.count }), confirm: t(ban ? 'people.several.ban_confirm' : 'people.several.warn_confirm', { count: counted.count }), danger: true });
        if (!sure) throw new Error(t('people.not_done'));
        const results = [];
        // One after the other: a repeated try skips what is done already.
        for (const [index, part] of parts.entries()) {
          const answer = await send(part, { confirmedCount: counts[index] });
          results.push(...answer.results.map(result => ({ ...result, shardId: part.shardId })));
        }
        return { results };
      }
    });
    if (!answer) return false;
    const failed = answer.results.filter((result) => !result.done);
    const succeeded = answer.results.length - failed.length;
    if (succeeded) done(t(ban ? 'people.several.banned' : 'people.several.warned', { count: succeeded }));
    failed.forEach((result) => notify({ tone: 'danger', text: `${chosen.get(playerKey({ id: result.userId, shardId: result.shardId }))?.username || result.userId}: ${requestError(409, result.error).message}` }));
    return true;
  }

  async function showPlayers(root) {
    // What was searched stays out of addresses, which are kept in logs. The
    // browser keeps it for the way back to this page.
    const before = window.history.state?.players || {};
    const several = can('user:ban') || can('user:warn');
    root.innerHTML = `<form class="panel player-filters search" role="search" aria-label="${say('people.list')}" method="post" novalidate>
        ${control({ name: 'search', type: 'search', label: t('people.search.name'), value: before.search || '', attributes: 'maxlength="60" autocomplete="off" enterkeyhint="search" spellcheck="false" autocapitalize="none"' })}
        ${can('user:personal') ? control({ name: 'email', label: t('people.search.email'), type: 'text', value: before.email || '', attributes: 'maxlength="254" inputmode="email" autocomplete="off" spellcheck="false" autocapitalize="none"' }) : ''}
        ${control({ name: 'banned', label: t('people.search.state'), value: before.banned || '', options: [['', t('people.search.all')], ['true', t('people.search.banned')], ['false', t('people.search.not_banned')]] })}
        ${can('user:personal') ? control({ name: 'inactivity', label: t('people.inactivity'), value: before.inactivity || '', options: [['', t('people.search.all')], ...inactivityOptions()] }) : ''}
        <div class="player-filter-actions"><button type="submit">${say('people.search')}</button>
          <button type="button" class="secondary" data-clear-search>${say('people.search.clear')}</button></div>
      </form><section class="panel player-results"><div data-list></div><div class="several" data-several hidden></div></section>`;
    const form = $('form', root);
    const list = $('[data-list]', root);
    const bar = $('[data-several]', root);
    const chosen = new Map();
    let visible = [];
    const keyOf = box => box.dataset.playerKey;
    const drawBar = () => {
      const boxes = $$('[data-pick]', list);
      boxes.forEach(box => { box.checked = chosen.has(keyOf(box)); });
      const pageBox = $('[data-select-page]', list);
      if (pageBox) {
        const picked = boxes.filter(box => box.checked).length;
        pageBox.checked = picked === boxes.length;
        pageBox.indeterminate = picked > 0 && !pageBox.checked;
      }
      bar.hidden = !chosen.size;
      bar.innerHTML = chosen.size ? `<strong role="status">${say('people.several.chosen', { count: chosen.size })}</strong>${button('none', t('people.several.none'))}<div class="row-actions">${can('user:warn') ? button('warn', t('people.warn')) : ''}${can('user:ban') ? button('block', t('people.ban'), { tone: 'danger' }) : ''}</div>` : '';
    };
    const show = () => {
      const filter = { search: form.elements.search.value.trim(), email: form.elements.email?.value.trim() || '', banned: form.elements.banned.value, inactivity: form.elements.inactivity?.value || '' };
      window.history.replaceState({ ...window.history.state, players: filter }, '');
      return pagedList(list, {
        label: t('people.list'),
        load: async ({ from, limit, headers }) => listed(await staffApi(`/api/admin/users${search({ ...filter, afterId: from, limit })}`, { headers }), 'players'),
        draw: (rows) => {
          visible = rows;
          const header = rows.length ? `<div class="player-page">
            ${several ? `<label><input type="checkbox" class="pick" data-select-page> ${say('people.several.page')}</label>` : ''}
            <span role="status">${say('people.page.visible', { count: rows.length })}</span>
          </div>` : '';
          // The shared pager inserts this page synchronously after draw().
          queueMicrotask(drawBar);
          wireActions(list, { view: (pressed) => {
            const row = rows.find((item) => item.id === Number(pressed.dataset.id) && (item.shardId || undefined) === pressed.dataset.value);
            if (row?.canViewGame) return viewGame(row);
          } });
          return header + dataTable({
            caption: t('people.list'),
            rows,
            empty: t('people.none'),
            columns: [
              { label: t('people.name'), html: (row) => `<div class="player-identity">${several ? `<input type="checkbox" class="pick" data-pick="${Number(row.id)}" data-player-key="${escapeHtml(playerKey(row))}" aria-label="${escapeHtml(t('people.several.pick', { name: row.username }))}">` : ''}<div>${player(row.id, row.username, row.shardId)}<span class="row-note">${say('people.id')} ${Number(row.id)}</span></div></div>` },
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
    function apply() {
      chosen.clear();
      drawBar();
      return show();
    }
    form.addEventListener('submit', event => { event.preventDefault(); apply(); });
    $('[data-clear-search]', form).addEventListener('click', () => {
      $$('input,select', form).forEach(field => { field.value = ''; });
      form.elements.search.focus();
      apply();
    });
    list.addEventListener('change', event => {
      const box = event.target.closest('[data-pick],[data-select-page]');
      if (!box || !several) return;
      const targets = box.hasAttribute('data-select-page') ? visible : visible.filter(row => playerKey(row) === keyOf(box));
      if (box.checked && chosen.size + targets.filter(row => !chosen.has(playerKey(row))).length > 200) {
        notify({ tone: 'warn', text: t('people.several.limit') });
      } else {
        for (const { id, username, shardId, universeId } of targets) {
          const key = playerKey({ id, shardId });
          if (box.checked) chosen.set(key, { id, username, shardId, universeId });
          else chosen.delete(key);
        }
      }
      drawBar();
    });
    const run = (kind) => async () => {
      if (!await actOnSeveral(kind, new Map(chosen))) return;
      chosen.clear();
      drawBar();
      await show();
    };
    wireActions(bar, { warn: run('warn'), block: run('block'), none: () => { chosen.clear(); drawBar(); ($('[data-select-page]', list) || form.elements.search).focus(); } });
    root.setAttribute('aria-busy', 'false');
    await show();
  }

  registerView('players', (root) => chosenId() ? showPlayer(root, chosenId()) : showPlayers(root));

