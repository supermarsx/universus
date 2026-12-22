  async function loadLeaderboard(root) {
    const table = $('#leaderboard-table', root);
    const loadScope = async (scope) => {
      loading(table, `Loading ${scope} standings…`);
      try { const board = await api(`/api/leaderboard/${scope}`); table.innerHTML = `<table><caption>${escapeHtml(pretty(board.scope))} rankings</caption><thead><tr><th>Rank</th><th>Name</th><th class="number">Points</th></tr></thead><tbody>${board.entries.map((entry) => `<tr><td><span class="rank-badge">#${formatNumber(entry.rank)}</span></td><td><strong>${escapeHtml(entry.name)}</strong></td><td class="number">${formatNumber(entry.points)}</td></tr>`).join('')}</tbody></table>`; finish(table); } catch (error) { failure(table, error, () => loadScope(scope)); }
    };
    $$('.tab', root).forEach((button) => button.addEventListener('click', () => { $$('.tab', root).forEach((item) => { item.classList.toggle('active', item === button); item.setAttribute('aria-selected', item === button ? 'true' : 'false'); }); loadScope(button.dataset.scope); }));
    loadScope('players');
  }

