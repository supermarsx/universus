  // --- Players: search and actions on several ----------------------------------

  const BAN_CHOICES = [DAY, 3 * DAY, 7 * DAY, 30 * DAY];

  const inactivityOptions = () => ['warning', 'inactive', 'long'].map(value => [value, t(`people.inactivity.${value}`)]);
  const inactivityChip = row => row.inactivity ? statusChip(t(`people.inactivity.${row.inactivity}`), row.inactivity === 'warning' ? 'warn' : '') : '';

  // A checkpoint is the last consumed account per shard, never the prefetched
  // tail. This lets us revisit an evicted batch without retaining player data.
  const PLAYER_BATCH = 50;
  function playerBatches(filter, read) {
    const checkpoints = [null];
    let missing = [];
    let total;
    const direction = filter.direction === 'desc' ? -1 : 1;
    const value = row => ['username', 'alliance'].includes(filter.sort) ? row.sortKey : BigInt(row.sortKey ?? row.id);
    function earlier(a, b) {
      const x = value(a), y = value(b);
      if (x !== y) return (x < y ? -1 : 1) * direction < 0;
      if (a.id !== b.id) return (a.id - b.id) * direction < 0;
      return (a.shardId || '') < (b.shardId || '');
    }
    return async number => {
      const cursors = checkpoints[number];
      const groups = new Map();
      if (!number) {
        const first = await read();
        missing = first.missing || [];
        total = !missing.length && Number.isSafeInteger(first.total) ? first.total : undefined;
        for (const row of first.rows) {
          if (!groups.has(row.shardId)) groups.set(row.shardId, []);
          groups.get(row.shardId).push(row);
        }
      } else {
        await Promise.all([...cursors].map(async ([name, from]) => {
          const result = await read(name, from);
          groups.set(name, result.rows.map(row => ({ ...row, shardId: name })));
        }));
      }
      const next = new Map(cursors);
      const rows = [];
      while (rows.length < PLAYER_BATCH) {
        let best;
        for (const group of groups.values()) {
          if (group.length && (!best || earlier(group[0], best[0]))) best = group;
        }
        if (!best) break;
        const row = best.shift();
        rows.push(row);
        next.set(row.shardId, row.id);
      }
      for (const [name, group] of groups) {
        if (!group.length) next.delete(name);
        else if (!next.has(name)) next.set(name, undefined);
      }
      if (!checkpoints[number + 1]) checkpoints[number + 1] = next;
      return { rows, more: next.size > 0, missing, total };
    };
  }

  // Target the selected universe's shard, and keep that shard on every row
  // for links and bulk actions. The query also narrows access within the shard.
  function playerSearch(filter, worlds) {
    const world = worlds.find(item => String(item.id) === filter.universeId);
    return playerBatches(filter, async (shardId, afterId) => {
      const first = shardId == null && afterId == null;
      const path = '/api/admin/users' + search({ ...filter, afterId, count: first || undefined, limit: PLAYER_BATCH + 1 });
      const target = shardId ?? world?.shardId;
      const answer = await staffApi(path, { headers: shardOf({ shardId: target }) });
      const { rows, missing } = listed(answer, 'players');
      return { rows: target ? rows.map(row => ({ ...row, shardId: target })) : rows, missing, total: answer.total };
    });
  }

  function playerPresence(row, detail = false) {
    if (row.isBot || typeof row.online !== 'boolean') return '';
    const when = row.lastSeenAtUnix == null ? say('people.unseen') : time(row.lastSeenAtUnix);
    const label = t(row.online ? 'people.online' : 'people.offline');
    const hint = t('people.last_seen') + ' · ' + (row.lastSeenAtUnix == null ? t('people.unseen') : formatDateTime(row.lastSeenAtUnix * 1000));
    const status = tipWord(statusChip(label, row.online ? 'good' : ''), tipCard({ title: label, text: hint, note: t('people.online_hint') }));
    if (!detail) return ' ' + status;
    return `<div class="button-row">${status}<span class="field-hint">${say('people.last_seen')} · ${when}</span>
      <button type="button" class="secondary compact-button" data-act="refresh-presence" aria-label="${say('overview.refresh')}"${tipText(t('overview.refresh'))}>${icon('refresh')}</button></div>`;
  }

  function playerRanking(row) {
    if (row.leaderboardHidden === true) return statusChip(t('people.ranking.hidden'), 'warn');
    if (row.leaderboardRank) return '#' + escapeHtml(formatNumber(row.leaderboardRank));
    return row.leaderboardHidden === false ? say('people.ranking.unranked') : nothing;
  }

  function playerColumns(several, names = new Map()) {
    return [
      ['username', t('people.name'), row => `<div class="player-identity">${several ? `<input type="checkbox" class="pick" data-pick="${Number(row.id)}" data-player-key="${escapeHtml(playerKey(row))}" aria-label="${escapeHtml(t('people.several.pick', { name: row.username }))}">` : ''}<div>${player(row.id, row.username, row.shardId)}${row.isBot ? ' ' + statusChip(t('people.bot')) : ''}${playerPresence(row)}<small class="row-note">#${Number(row.id)}</small></div></div>`],
      ['leaderboard', t('people.leaderboard'), playerRanking],
      ['universe', t('people.universe'), row => escapeHtml(names.get(String(row.universeId)) || '#' + Number(row.universeId))],
      ['score', t('people.score'), row => formatNumber(row.totalScore)],
      ['alliance', t('people.alliance'), row => row.allianceTag ? written(row.allianceTag) : nothing],
      ['registered', t('people.registered'), row => time(row.registeredAtUnix)],
      ['state', t('people.state'), row => row.banned ? statusChip(t('people.banned'), 'danger') : nothing],
      ['vacation', t('people.vacation'), row => row.onVacation ? statusChip(t('people.yes')) : nothing],
      ...(can('user:personal') ? [['inactivity', t('people.inactivity'), row => inactivityChip(row) || nothing]] : []),
      ['warnings', t('people.history.warnings'), row => numeric(row.warnings) ? statusChip(t('people.warnings', { count: numeric(row.warnings) }), 'warn') : formatNumber(0)]
    ];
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
    let places;
    try { places = await staffApi('/api/admin/places'); }
    catch (error) { return failure(root, error, () => showPlayers(root)); }
    if (!root.isConnected) return;
    const worlds = places.universes || [];
    const choices = worlds.map(world => [String(world.id), `${world.name} (#${world.id})`]);
    // Never broaden a saved filter when the directory is temporarily incomplete.
    if (before.universeId && !choices.some(([id]) => id === before.universeId)) {
      choices.push([before.universeId, '#' + before.universeId]);
    }
    const several = can('user:ban') || can('user:warn');
    root.innerHTML = `${missingShards(places.unavailableShards || [])}<form class="panel player-filters search" role="search" aria-label="${say('people.list')}" method="post" novalidate>
        ${control({ name: 'search', type: 'search', label: t('people.search.name'), value: before.search || '', attributes: `placeholder="${say('people.search.example')}" maxlength="60" autocomplete="off" enterkeyhint="search" spellcheck="false" autocapitalize="none"` })}
        ${control({ name: 'universeId', label: t('people.universe'), value: before.universeId || '', options: [['', t('people.search.all')], ...choices] })}
        <div class="player-filter-actions"><button type="submit">${say('people.search')}</button>
          <button type="button" class="secondary" data-clear-search>${say('people.search.clear')}</button></div>
        <div class="player-quick" role="group" aria-label="${say('people.search.quick')}">
          ${[['human', 'people.human'], ['bot', 'people.bot'], ['banned', 'people.search.banned'],
            ['registered', 'people.search.newest'], ['warnings', 'people.search.warnings']].map(([key, label]) =>
            `<button type="button" class="secondary compact-button" data-quick="${key}" aria-pressed="false">${say(label)}</button>`).join('')}
          <button type="button" class="secondary compact-button" data-clear-scope>${say('people.search.scoped_reset')}</button>
        </div>
        <details class="player-more"${before.email || before.bot || before.banned || before.inactivity ? ' open' : ''}>
          <summary>${say('people.search.filters')}<span data-filter-count></span></summary>
          <div class="player-options">
        ${can('user:personal') ? control({ name: 'email', label: t('people.search.email'), type: 'text', value: before.email || '', attributes: 'maxlength="254" inputmode="email" autocomplete="off" spellcheck="false" autocapitalize="none"' }) : ''}
        ${control({ name: 'bot', label: t('people.account_kind'), value: before.bot || '', options: [['', t('people.search.all')], ['false', t('people.human')], ['true', t('people.bot')]] })}
        ${control({ name: 'banned', label: t('people.search.state'), value: before.banned || '', options: [['', t('people.search.all')], ['true', t('people.search.banned')], ['false', t('people.search.not_banned')]] })}
        ${can('user:personal') ? control({ name: 'inactivity', label: t('people.inactivity'), value: before.inactivity || '', options: [['', t('people.search.all')], ...inactivityOptions()] }) : ''}
          </div>
        </details>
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
        pageBox.checked = boxes.length > 0 && picked === boxes.length;
        pageBox.indeterminate = picked > 0 && !pageBox.checked;
      }
      bar.hidden = !chosen.size;
      bar.innerHTML = chosen.size ? `<strong role="status">${say('people.several.chosen', { count: chosen.size })}</strong>${button('none', t('people.several.none'))}<div class="row-actions">${can('user:warn') ? button('warn', t('people.warn')) : ''}${can('user:ban') ? button('block', t('people.ban'), { tone: 'danger' }) : ''}</div>` : '';
    };
    const columns = playerColumns(several, new Map(choices));
    let sort = columns.some(([key]) => key === before.sort) ? before.sort : 'leaderboard';
    let direction = before.direction === 'desc' ? 'desc' : 'asc';
    let revision = 0;
    let applied;
    wireActions(list, { view: pressed => {
      const row = visible.find(item => item.id === Number(pressed.dataset.id) && (item.shardId || undefined) === pressed.dataset.value);
      if (row?.canViewGame) return viewGame(row);
    } });
    async function show(keep = false, preserve = false) {
      const fields = form.elements;
      const pressed = { human: fields.bot.value === 'false', bot: fields.bot.value === 'true',
        banned: fields.banned.value === 'true', registered: sort === 'registered' && direction === 'desc',
        warnings: sort === 'warnings' && direction === 'desc' };
      for (const button of $$('[data-quick]', form)) button.setAttribute('aria-pressed', String(pressed[button.dataset.quick]));
      $('[data-clear-scope]', form).hidden = !fields.universeId.value;
      const turn = ++revision;
      const active = () => turn === revision && list.isConnected;
      if (!keep) applied = { universeId: form.elements.universeId.value, search: form.elements.search.value.trim(), email: form.elements.email?.value.trim() || '', bot: form.elements.bot.value, banned: form.elements.banned.value, inactivity: form.elements.inactivity?.value || '' };
      const filter = { ...applied, sort, direction };
      window.history.replaceState({ ...window.history.state, players: filter }, '');
      const read = playerSearch(filter, worlds);
      // Keep the old table in place while a new query is in flight. Its
      // accounts must not be selectable under the new filter.
      let firstPage;
      if (preserve) {
        try {
          firstPage = await read(0);
        } catch (error) {
          if (!active()) return;
          list.inert = false;
          list.removeAttribute('aria-busy');
          return failure(list, error, apply);
        }
        if (!active()) return;
      }
      list.inert = false;
      list.removeAttribute('aria-busy');
      visible = [];
      const heading = columns.map(([key, label]) => {
        const order = sort !== key ? 'none' : direction === 'asc' ? 'ascending' : 'descending';
        return `<th scope="col" aria-sort="${order}"><button type="button" class="link-button" data-sort="${key}">${escapeHtml(label)} <span aria-hidden="true">${order === 'none' ? '↕' : direction === 'asc' ? '↑' : '↓'}</span></button></th>`;
      }).join('');
      list.innerHTML = `<div data-missing></div>
        <div class="player-page">
          ${several ? `<label><input type="checkbox" class="pick" data-select-page disabled> ${say('people.several.page')}</label>` : ''}
          <div class="player-sort">
            <label>${say('people.sort')} <select data-column>${columns.map(([key, text]) => `<option value="${key}"${sort === key ? ' selected' : ''}>${escapeHtml(text)}</option>`).join('')}</select></label>
            <button type="button" class="secondary compact-button" data-direction>${direction === 'asc' ? '↑ ' + say('people.ascending') : '↓ ' + say('people.descending')}</button>
          </div>
          <span role="status" data-range></span>
        </div>
        <div class="player-window table-scroll" tabindex="0" role="region" aria-label="${say('people.list')}">
          <table><thead><tr>${heading}<th scope="col" data-action-heading hidden>${say('people.action')}</th></tr></thead></table>
        </div>
        <div data-load role="status"></div>
        <div class="player-page"><button class="secondary compact-button" type="button" data-prev hidden>${say('people.page.back')}</button>
          <button class="secondary compact-button" type="button" data-next hidden>${say('people.page.next')}</button></div>`;
      const pane = $('.player-window', list);
      const table = $('table', pane);
      const status = $('[data-load]', list);
      const prev = $('[data-prev]', list), next = $('[data-next]', list);
      const batches = [];
      let pending = false;
      let paused = false;
      visible = [];
      drawBar();
      $('[data-column]', list).addEventListener('change', event => {
        sort = event.target.value;
        direction = 'asc';
        show(true);
        $('[data-column]', list).focus({ preventScroll: true });
      });
      $('[data-direction]', list).addEventListener('click', () => {
        direction = direction === 'asc' ? 'desc' : 'asc';
        show(true);
        $('[data-direction]', list).focus({ preventScroll: true });
      });
      for (const button of $$('[data-sort]', list)) button.addEventListener('click', () => {
        direction = button.dataset.sort === sort && direction === 'asc' ? 'desc' : 'asc';
        sort = button.dataset.sort;
        const left = pane.scrollLeft;
        show(true);
        $('.player-window', list).scrollLeft = left;
        $(`[data-sort="${sort}"]`, list).focus({ preventScroll: true });
      });
      async function load(back, manual = false) {
        if (pending || !active()) return;
        const number = !batches.length ? 0 : back ? batches[0].number - 1 : batches.at(-1).number + 1;
        if (number < 0 || (!back && batches.length && !batches.at(-1).more)) return;
        pending = true;
        paused = false;
        pane.setAttribute('aria-busy', 'true');
        loading(status, t('people.list'));
        try {
          const { rows, more, missing, total } = firstPage ?? await read(number);
          firstPage = null;
          if (!active()) return;
          status.replaceChildren();
          finish(status);
          $('[data-missing]', list).innerHTML = missingShards(missing);
          if (!rows.length) {
            if (!batches.length) {
              status.textContent = t('people.none') + ' ' + t('people.search.retry');
              if (!missing.length) $('[data-range]', list).textContent = t('people.page.visible', { count: '0' });
            }
            if (!back) next.hidden = true;
            if (batches.length && !back) batches.at(-1).more = false;
            return;
          }
          const body = document.createElement('tbody');
          body.innerHTML = rows.map(row => `<tr>${columns.map(([, , cell]) => `<td>${cell(row)}</td>`).join('')}<td data-view-cell>${row.canViewGame ? button('view', t('people.view'), { id: row.id, value: row.shardId || '', about: row.username }) : nothing}</td></tr>`).join('');
          const anchor = batches[0]?.body;
          const oldTop = anchor?.getBoundingClientRect().top;
          const page = { number, body, rows, more };
          if (back) { anchor.before(body); batches.unshift(page); }
          else { table.append(body); batches.push(page); }
          if (batches.length > 3) {
            const evicted = back ? batches.pop() : batches.shift();
            if (evicted.body.contains(document.activeElement)) pane.focus({ preventScroll: true });
            const height = evicted.body.getBoundingClientRect().height;
            evicted.body.remove();
            if (!back) pane.scrollTop -= height;
          }
          visible = batches.flatMap(batch => batch.rows);
          const actions = visible.some(row => row.canViewGame);
          $('[data-action-heading]', table).hidden = !actions;
          for (const cell of $$('[data-view-cell]', table)) cell.hidden = !actions;
          if (back) pane.scrollTop += anchor.getBoundingClientRect().top - oldTop;
          if (manual) {
            pane.scrollTop = body.getBoundingClientRect().top - table.getBoundingClientRect().top - table.tHead.offsetHeight;
            pane.focus({ preventScroll: true });
          }
          const start = batches[0].number * PLAYER_BATCH;
          const end = start + visible.length;
          const range = formatNumber(start + 1) + '–' + formatNumber(end);
          $('[data-range]', list).textContent = t('people.page.visible', { count: total >= end ? range + ' / ' + formatNumber(total) : range });
          prev.hidden = !start;
          next.hidden = !batches.at(-1).more;
          const all = $('[data-select-page]', list);
          if (all) all.disabled = false;
          drawBar();
        } catch (error) {
          if (!active()) return;
          paused = true;
          failure(status, error, () => load(back, manual));
        } finally {
          pending = false;
          pane.setAttribute('aria-busy', 'false');
          if (active()) finish(list);
        }
      }
      prev.addEventListener('click', () => load(true, true));
      next.addEventListener('click', () => load(false, true));
      pane.addEventListener('scroll', () => {
        if (pending || paused || !batches.length) return;
        const threshold = Math.min(600, pane.clientHeight);
        if (pane.scrollTop < threshold && !prev.hidden) load(true);
        else if (pane.scrollHeight - pane.clientHeight - pane.scrollTop < threshold && !next.hidden) load(false);
      }, { passive: true });
      await load(false);
    }
    let timer;
    function filterCount() {
      const count = $$('input,select', $('.player-more', form)).filter(field => field.value.trim()).length;
      $('[data-filter-count]', form).textContent = count ? ' (' + count + ')' : '';
    }
    function changing() {
      clearTimeout(timer);
      revision++;
      chosen.clear();
      drawBar();
      filterCount();
      list.inert = true;
      list.setAttribute('aria-busy', 'true');
    }
    function apply() {
      if (!form.isConnected) return;
      changing();
      return show(false, true);
    }
    function schedule(event) {
      if (event.isComposing) return;
      changing();
      timer = setTimeout(apply, 300);
    }
    filterCount();
    form.addEventListener('submit', event => { event.preventDefault(); apply(); });
    for (const field of $$('select', form)) field.addEventListener('change', apply);
    form.elements.search.addEventListener('input', schedule);
    form.elements.search.addEventListener('compositionend', schedule);
    // Exact email lookup is explicit so incomplete addresses aren't sent on each keystroke.
    form.elements.email?.addEventListener('change', apply);
    for (const button of $$('[data-quick]', form)) button.addEventListener('click', () => {
      const key = button.dataset.quick;
      const remove = button.getAttribute('aria-pressed') === 'true';
      if (key === 'registered' || key === 'warnings') {
        sort = remove ? 'leaderboard' : key;
        direction = remove ? 'asc' : 'desc';
      } else {
        const field = key === 'banned' ? form.elements.banned : form.elements.bot;
        field.value = remove ? '' : String(key !== 'human');
      }
      apply();
    });
    function clearSearch(keepUniverse) {
      for (const field of $$('input,select', form)) {
        if (!keepUniverse || field.name !== 'universeId') field.value = '';
      }
      sort = 'leaderboard';
      direction = 'asc';
      form.elements.search.focus();
      apply();
    }
    $('[data-clear-scope]', form).addEventListener('click', () => clearSearch(true));
    $('[data-clear-search]', form).addEventListener('click', () => clearSearch(false));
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
      await show(true);
    };
    wireActions(bar, { warn: run('warn'), block: run('block'), none: () => { chosen.clear(); drawBar(); ($('[data-select-page]', list) || form.elements.search).focus(); } });
    root.setAttribute('aria-busy', 'false');
    await show();
  }

  registerView('players', (root) => chosenId() ? showPlayer(root, chosenId()) : showPlayers(root));

