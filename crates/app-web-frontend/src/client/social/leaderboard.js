  // --- Rankings ---------------------------------------------------------------

  const SCORE_KINDS = ['total', 'economy', 'research', 'military'];
  const HONOR_KINDS = ['honor', 'bandit'];
  const scoreName = (kind) => t(`social.score.${kind}`);

  /** Places won or lost since the last daily count. */
  function rankChange(entry) {
    const change = entry.previousRank ? numeric(entry.previousRank) - numeric(entry.rank) : 0;
    const label = !entry.previousRank ? t('social.rank.new') : !change ? t('social.rank.same')
      : t(change > 0 ? 'social.rank.up' : 'social.rank.down', { count: Math.abs(change) });
    const text = !entry.previousRank ? '—' : (change > 0 ? '+' : '') + String(change);
    const tone = !change ? 'idle' : change > 0 ? 'positive' : 'negative';
    return `<span class="${tone}" aria-hidden="true">${text}</span><span class="sr-only">${escapeHtml(label)}</span>`;
  }

  function rankColumns(board) {
    const alliance = board === 'alliances';
    const portrait = (entry, name) => {
      const badge = entry.staffBadge ? chatBadge(entry.staffBadge) : '';
      const identity = badge ? `<span>${name} ${badge}</span>` : name;
      return entry.avatar ? `<span class="rank-player">${shopArt(entry.avatar, 'cosmetic')}${identity}</span>` : identity;
    };
    const ranked = (entry, content) => `<span class="ranked"><span class="rank-badge">${formatNumber(entry.rank)}</span>${content}</span>`;
    const points = { label: t('social.points'), number: true, about: t(alliance ? 'tooltips.alliance_points' : 'tooltips.points'), value: (entry) => formatNumber(entry.points) };
    if (HONOR_KINDS.includes(board)) return [
      { label: t('social.rank.position'), number: true, value: (entry) => formatNumber(entry.rank) },
      { label: t('social.player'), html: (entry) => playerLink(entry.id, entry.name) },
      { label: scoreName('honor'), number: true, value: (entry) => formatNumber(entry.points) }
    ];
    // Keep existing links to the compact positions view working.
    if (board === 'global') return [
      { label: t('social.rank.position'), number: true, value: (entry) => formatNumber(entry.rank) },
      { label: t('social.player'), html: (entry) => portrait(entry, playerName(entry.name)) },
      points
    ];
    const change = { label: t('social.rank.change'), number: true, about: t('tooltips.rank_change'), html: rankChange };
    if (alliance) return [
      { label: t('page.alliance'), html: (entry) => ranked(entry, allianceLink(entry.id, entry.tag, entry.name)) },
      { label: t('social.members'), number: true, value: (entry) => formatNumber(entry.members) },
      points, change
    ];
    return [
      { label: t('social.player'), html: (entry) => ranked(entry, portrait(entry, `<span>${playerLink(entry.id, entry.name)}${entry.onVacation ? ` ${vacationChip(t('social.on_vacation'))}` : ''}</span>`)) },
      { label: t('page.alliance'), html: (entry) => (entry.allianceId ? allianceLink(entry.allianceId, entry.allianceTag) : '<span class="idle">–</span>') },
      points, change
    ];
  }

  // Personal standing includes players omitted from the public board. It
  // never identifies a public row or the page to which "Show my place" jumps.
  function universePosition(name, board) {
    if (name === 'alliances') return '';
    const { rank, total } = board.personalPosition || {};
    if (!Number.isSafeInteger(rank) || !Number.isSafeInteger(total) || rank < 1 || rank > total) return '';
    return t('social.rank.out_of', { rank, total });
  }

  async function loadLeaderboard(root) {
    const wanted = query();
    const boards = [['players', t('social.rank.players')], ['alliances', t('social.rank.alliances')], ['global', t('social.rank.positions')]];
    const state = {
      board: boards.find(([name]) => name === wanted.get('board'))?.[0] || 'players',
      category: (SCORE_KINDS.includes(wanted.get('category'))
        || [null, 'players'].includes(wanted.get('board')) && HONOR_KINDS.includes(wanted.get('category'))) ? wanted.get('category') : 'total',
      page: wanted.get('page') || '1'
    };
    root.innerHTML = `
      <div class="tabs" role="tablist" aria-label="${escapeHtml(t('page.leaderboard'))}">${boards.map(([name, label]) => `<button type="button" class="tab" role="tab" id="tab-${name}" aria-controls="ranking" aria-selected="${name === state.board}" data-board="${name}">${escapeHtml(label)}</button>`).join('')}</div>
      <div id="ranking" role="tabpanel" aria-labelledby="tab-${state.board}">
        <div class="ranking-tools"><fieldset class="segmented"><legend class="sr-only">${escapeHtml(t('social.rank.category'))}</legend>${[...SCORE_KINDS, ...HONOR_KINDS].map((kind) => `<label${HONOR_KINDS.includes(kind) ? ' data-honor hidden' : ''}><input type="radio" name="category" value="${kind}"${kind === state.category ? ' checked' : ''}><span>${escapeHtml(scoreName(kind))}</span></label>`).join('')}</fieldset><button type="button" class="secondary" data-own>${escapeHtml(t('social.rank.own'))}</button></div>
        <section class="panel" id="ranking-table"></section><section class="panel" id="ranking-history"></section>
      </div>`;
    const table = $('#ranking-table', root);
    const history = $('#ranking-history', root);
    const jump = $('[data-own]', root);
    let historySnapshot;
    let historyRequest = 0;
    let tableRequest = 0;

    function choose(changes) {
      Object.assign(state, changes);
      if (state.board !== 'players' && HONOR_KINDS.includes(state.category)) {
        state.category = 'total';
        for (const radio of $$('[name="category"]', root)) radio.checked = radio.value === 'total';
      }
      const address = playerPaths.expand();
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
      const request = ++tableRequest;
      const { board: name, category, page: wantedPage } = state;
      const isCurrent = () => request === tableRequest && table.isConnected;
      try {
        const board = await api(`/api/leaderboard/${name}?category=${category}&page=${id(wantedPage)}`);
        if (!isCurrent()) return;
        const special = HONOR_KINDS.includes(category);
        for (const label of $$('[data-honor]', root)) label.hidden = name !== 'players' || !board.honorEnabled;
        if (special && !board.honorEnabled) {
          for (const radio of $$('[name="category"]', root)) radio.checked = radio.value === 'total';
          return choose({ category: 'total', page: '1' });
        }
        const positions = name === 'global';
        const ownRank = board.ownRank ? formatNumber(board.ownRank) : t('social.rank.none');
        const position = universePosition(name, board);
        jump.hidden = Boolean(position && !board.ownRank);
        if (table.isConnected) pageHead.fill({ facts: position ? [
          ['trophy', t('social.rank.universe'), position],
          ['ranking', t('social.rank.public'), ownRank]
        ] : [
          ['ranking', t(name === 'alliances' ? 'social.rank.alliances' : 'social.rank.players'), formatNumber(board.total)],
          ['trophy', t(positions ? 'social.rank.your_rank' : 'social.rank.rank'), ownRank]
        ] });
        const summary = special ? `<p class="rank-context">${escapeHtml(t('social.rank.honor_rules', {
          ratio: board.honorRatio, threshold: board.banditThreshold, cap: board.honorCap, points: board.honorPoints
        }))}</p>` : positions ? panelHead(t('social.rank.this_universe'), null,
          `<span class="rank-badge" data-global-rank>${escapeHtml(t(position ? 'social.rank.public' : 'social.rank.your_rank'))} ${escapeHtml(ownRank)}</span>`) : '';
        const different = position && (board.personalPosition.rank !== board.ownRank || board.personalPosition.total !== board.total);
        const note = different ? `<p class="rank-context">${escapeHtml(t('social.rank.includes_private'))}</p>` : '';
        const current = numeric(board.page);
        const pages = Math.max(1, numeric(board.pages));
        table.innerHTML = `${summary}${note}${dataTable({
          caption: t('social.rank.caption', { category: scoreName(category), count: Number(board.total) }), rows: board.entries, empty: t('social.rank.empty'),
          isOwn: (entry) => board.ownRank && entry.rank === board.ownRank,
          columns: rankColumns(special ? category : name)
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
      const request = ++historyRequest;
      history.hidden = state.board === 'global' || HONOR_KINDS.includes(state.category);
      if (history.hidden) {
        historySnapshot = null;
        return;
      }
      loading(history, t('gameplay.loading'));
      const { board, category } = state;
      try {
        // Every history row contains all four categories. Share the in-flight
        // read and a short-lived result only within this board and page visit.
        const now = performance.now();
        if (historySnapshot?.board !== board || now >= historySnapshot.until) {
          historySnapshot = { board, until: now + 30_000, result: api(`/api/leaderboard/history?board=${board}`) };
        }
        const { days } = await historySnapshot.result;
        if (request !== historyRequest || !history.isConnected) return;
        rankHistory(history, days, category, board);
        finish(history);
      } catch (error) {
        if (request !== historyRequest || !history.isConnected) return;
        historySnapshot = null;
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
    jump.addEventListener('click', () => choose({ page: 'own' }));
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
    const cross = $('.cross', plot);
    let hovered = -1;
    const show = (index) => {
      if (hovered === index) return;
      hovered = index;
      readout.textContent = text(points[index]);
      cross.setAttribute('d', `M${x(index)} 0V${HEIGHT}M${x(index) - 5} ${y(points[index].score)}H${x(index) + 5}`);
    };
    plot.addEventListener('pointermove', (event) => {
      const box = plot.getBoundingClientRect();
      if (!box.width) return;
      const share = (event.clientX - box.left) / box.width;
      show(Math.max(0, Math.min(points.length - 1, Math.round(share * (points.length - 1)))));
    });
    plot.addEventListener('pointerleave', () => {
      if (hovered < 0) return;
      hovered = -1;
      readout.textContent = text(points.at(-1));
      cross.setAttribute('d', '');
    });
  }

