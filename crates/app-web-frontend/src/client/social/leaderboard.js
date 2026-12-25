  // --- Rankings ---------------------------------------------------------------

  const SCORE_KINDS = ['total', 'economy', 'research', 'military'];
  const scoreName = (kind) => t(`social.score.${kind}`);

  /** Places won or lost since the last daily count. */
  function rankChange(entry) {
    const change = entry.previousRank ? numeric(entry.previousRank) - numeric(entry.rank) : 0;
    if (!entry.previousRank) return `<span class="idle">${escapeHtml(t('social.rank.new'))}</span>`;
    if (!change) return `<span class="idle">${escapeHtml(t('social.rank.same'))}</span>`;
    return `<span class="${change > 0 ? 'positive' : 'negative'}">${escapeHtml(t(change > 0 ? 'social.rank.up' : 'social.rank.down', { count: Math.abs(change) }))}</span>`;
  }

  function rankColumns(board) {
    const alliance = board === 'alliances';
    const ranked = (entry, content) => `<span class="ranked"><span class="rank-badge">${formatNumber(entry.rank)}</span>${content}</span>`;
    const points = { label: t('social.points'), number: true, about: t(alliance ? 'tooltips.alliance_points' : 'tooltips.points'), value: (entry) => formatNumber(entry.points) };
    // A name on another universe is not a local player or alliance identifier.
    if (board === 'global') return [
      { label: t('social.player'), html: (entry) => ranked(entry, playerName(entry.name)) },
      { label: t('social.rank.universe'), value: (entry) => entry.universeName },
      points
    ];
    const change = { label: t('social.rank.change'), number: true, about: t('tooltips.rank_change'), html: rankChange };
    if (alliance) return [
      { label: t('page.alliance'), html: (entry) => ranked(entry, allianceLink(entry.id, entry.tag, entry.name)) },
      { label: t('social.members'), number: true, value: (entry) => formatNumber(entry.members) },
      points, change
    ];
    return [
      { label: t('social.player'), html: (entry) => ranked(entry, `<span>${playerLink(entry.id, entry.name)}${entry.onVacation ? ` ${vacationChip(t('social.on_vacation'))}` : ''}</span>`) },
      { label: t('page.alliance'), html: (entry) => (entry.allianceId ? allianceLink(entry.allianceId, entry.allianceTag) : '<span class="idle">–</span>') },
      points, change
    ];
  }

  async function loadLeaderboard(root) {
    const wanted = query();
    const boards = [['players', t('social.rank.players')], ['alliances', t('social.rank.alliances')], ['global', t('social.rank.global')]];
    const state = {
      board: boards.find(([name]) => name === wanted.get('board'))?.[0] || 'players',
      category: SCORE_KINDS.includes(wanted.get('category')) ? wanted.get('category') : 'total',
      page: wanted.get('page') || '1'
    };
    root.innerHTML = `
      <div class="tabs" role="tablist" aria-label="${escapeHtml(t('page.leaderboard'))}">${boards.map(([name, label]) => `<button type="button" class="tab" role="tab" id="tab-${name}" aria-controls="ranking" aria-selected="${name === state.board}" data-board="${name}">${escapeHtml(label)}</button>`).join('')}</div>
      <div id="ranking" role="tabpanel" aria-labelledby="tab-${state.board}">
        <div class="ranking-tools"><fieldset class="segmented"><legend class="sr-only">${escapeHtml(t('social.rank.category'))}</legend>${SCORE_KINDS.map((kind) => `<label><input type="radio" name="category" value="${kind}"${kind === state.category ? ' checked' : ''}><span>${escapeHtml(scoreName(kind))}</span></label>`).join('')}</fieldset><button type="button" class="secondary" data-own>${escapeHtml(t('social.rank.own'))}</button></div>
        <section class="panel" id="ranking-table"></section><section class="panel" id="ranking-history"></section>
      </div>`;
    const table = $('#ranking-table', root);
    const history = $('#ranking-history', root);

    function choose(changes) {
      Object.assign(state, changes);
      const address = new URL(window.location.href);
      for (const [key, fallback] of [['board', 'players'], ['category', 'total'], ['page', '1']]) {
        if (state[key] === fallback) address.searchParams.delete(key);
        else address.searchParams.set(key, state[key]);
      }
      window.history.replaceState(window.history.state, '', address);
      if (changes.board || changes.category) {
        delete table.dataset.loaded;
        delete history.dataset.loaded;
        pageHead.fill({ facts: [] });
        drawHistory();
      }
      return draw();
    }

    async function draw() {
      loading(table, t('gameplay.loading'));
      const { board: name, category, page: wantedPage } = state;
      const isCurrent = () => name === state.board && category === state.category && wantedPage === state.page;
      try {
        const board = await api(`/api/leaderboard/${name}?category=${category}&page=${id(wantedPage)}`);
        if (!isCurrent()) return;
        const global = name === 'global';
        const ownRank = board.ownRank ? formatNumber(board.ownRank) : t('social.rank.none');
        if (table.isConnected) pageHead.fill({ facts: [
          ['ranking', t(name === 'alliances' ? 'social.rank.alliances' : 'social.rank.players'), formatNumber(board.total)],
          ['trophy', t(global ? 'social.rank.global_rank' : 'social.rank.rank'), ownRank]
        ] });
        const summary = global ? panelHead(t('social.rank.all_universes'), null,
          `<span class="rank-badge" data-global-rank>${escapeHtml(t('social.rank.global_rank'))} ${escapeHtml(ownRank)}</span>`) : '';
        const current = numeric(board.page);
        const pages = Math.max(1, numeric(board.pages));
        table.innerHTML = `${summary}${dataTable({
          caption: t('social.rank.caption', { category: scoreName(category), count: Number(board.total) }), rows: board.entries, empty: t('social.rank.empty'),
          isOwn: (entry) => board.ownRank && entry.rank === board.ownRank,
          columns: rankColumns(name)
        })}${pager(current, pages)}`;
        $$('[data-page]', table).forEach((button) => button.addEventListener('click', () => choose({ page: button.dataset.page })));
        finish(table);
        const own = $('.is-own', table);
        if (wantedPage === 'own') own?.scrollIntoView({ block: 'center' });
      } catch (error) {
        if (!isCurrent()) return;
        // No own place: not ranked, or without an alliance.
        if (wantedPage === 'own' && error.status === 404) {
          notify({ id: 'ranking', text: t(name === 'alliances' ? 'social.rank.no_alliance' : 'social.rank.not_ranked') });
          return choose({ page: '1' });
        }
        failure(table, error, draw);
      }
    }

    async function drawHistory() {
      history.hidden = state.board === 'global';
      if (history.hidden) return;
      loading(history, t('gameplay.loading'));
      const { board, category } = state;
      try {
        const { days } = await api(`/api/leaderboard/history?board=${board}`);
        if (board !== state.board || category !== state.category) return;
        rankHistory(history, days, category, board);
        finish(history);
      } catch (error) {
        if (board !== state.board || category !== state.category) return;
        if (error.status !== 404) return failure(history, error, drawHistory);
        rankHistory(history, [], category, board);
        finish(history);
      }
    }

    wireTabs($('.tabs', root), (tab) => {
      if (state.board === tab.dataset.board) return;
      $('#ranking', root).setAttribute('aria-labelledby', tab.id);
      return choose({ board: tab.dataset.board, page: '1' });
    });
    $$('[name="category"]', root).forEach((input) => input.addEventListener('change', () => choose({ category: input.value, page: '1' })));
    $('[data-own]', root).addEventListener('click', () => choose({ page: 'own' }));
    await Promise.all([draw(), drawHistory()]);
    root.setAttribute('aria-busy', 'false');
  }

  const dayFormat = new Intl.DateTimeFormat(language, { dateStyle: 'medium', timeZone: 'UTC' });
  const dayName = (day) => dayFormat.format(new Date(`${day}T00:00:00Z`));

  /** Points of the past days as one line, with a readout under the pointer and the numbers as a table. */
  function rankHistory(target, days, category, board) {
    const points = days.map((day) => ({ day: day.day, score: numeric(day.scores?.[category]), rank: day.ranks?.[category] ?? null }));
    const title = board === 'players' ? t('social.history.own') : t('social.history.alliance');
    if (points.length < 2) {
      target.innerHTML = `${panelHead(title)}${emptyState(t('social.history.empty'))}`;
      return;
    }
    const WIDTH = 720; const HEIGHT = 180; const EDGE = 8;
    const scores = points.map((point) => point.score);
    const low = Math.min(...scores); const high = Math.max(...scores);
    const x = (index) => EDGE + index * (WIDTH - 2 * EDGE) / (points.length - 1);
    const y = (score) => (high === low ? HEIGHT / 2 : HEIGHT - EDGE - (score - low) * (HEIGHT - 2 * EDGE) / (high - low));
    const line = points.map((point, index) => `${index ? 'L' : 'M'}${x(index).toFixed(1)} ${y(point.score).toFixed(1)}`).join('');
    const text = (point) => t('social.history.point', { day: dayName(point.day), points: point.score, rank: point.rank ? formatNumber(point.rank) : '–' });
    target.innerHTML = `${panelHead(title)}
      <div class="score-chart"><div class="score-scale" aria-hidden="true"><span>${formatCompact(high)}</span><span>${high === low ? '' : formatCompact(low)}</span></div>
      <div class="score-plot"><svg viewBox="0 0 ${WIDTH} ${HEIGHT}" preserveAspectRatio="none" role="img" aria-label="${escapeHtml(t('social.history.about', { category: scoreName(category), from: dayName(points[0].day), to: dayName(points.at(-1).day) }))}"><path class="grid" d="M0 ${EDGE}H${WIDTH}M0 ${HEIGHT - EDGE}H${WIDTH}"/><path class="line" d="${line}"/><path class="cross" d=""/></svg></div></div>
      <div class="score-days" aria-hidden="true"><span>${escapeHtml(dayName(points[0].day))}</span><span>${escapeHtml(dayName(points.at(-1).day))}</span></div>
      <p class="score-readout" data-readout>${escapeHtml(text(points.at(-1)))}</p>
      <details class="more-numbers"><summary>${escapeHtml(t('social.history.table'))}</summary>${dataTable({
        caption: t('social.history.caption', { category: scoreName(category) }), rows: [...points].reverse(), empty: '', scroll: true, columns: [
          { label: t('social.history.day'), value: (point) => dayName(point.day) },
          { label: t('social.points'), number: true, value: (point) => formatNumber(point.score) },
          { label: t('social.rank.rank'), number: true, value: (point) => (point.rank ? formatNumber(point.rank) : '–') }
        ]
      })}</details>`;
    const plot = $('.score-plot', target);
    const readout = $('[data-readout]', target);
    const show = (index) => {
      readout.textContent = text(points[index]);
      $('.cross', plot).setAttribute('d', `M${x(index)} 0V${HEIGHT}M${x(index) - 5} ${y(points[index].score)}H${x(index) + 5}`);
    };
    plot.addEventListener('pointermove', (event) => {
      const box = plot.getBoundingClientRect();
      const share = (event.clientX - box.left) / box.width;
      show(Math.max(0, Math.min(points.length - 1, Math.round(share * (points.length - 1)))));
    });
    plot.addEventListener('pointerleave', () => {
      readout.textContent = text(points.at(-1));
      $('.cross', plot).setAttribute('d', '');
    });
  }

