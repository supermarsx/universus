  async function loadOverview(root) {
    const reload = () => loadOverview(root);
    clearLiveTimers(root);
    loading(root, 'Synchronizing command center…');
    try {
      const [planets, profile, resources] = await Promise.all([
        api('/api/planets'), api('/api/account/profile'), api('/api/account/resources')
      ]);
      const active = planets.find((planet) => String(planet.id) === root.dataset.selectedPlanet) || planets[0];
      if (!active) {
        root.innerHTML = '<div class="empty-state">No colonized planets are assigned to this account.</div>';
        finish(root);
        return;
      }
      root.dataset.selectedPlanet = String(active.id);
      const projection = await api(`/api/planets/${encodeURIComponent(active.id)}/resources`);
      const banner = safeAssetPath(active.bannerUrl);
      root.innerHTML = `
        <div class="progression-toolbar">
          ${planetPicker(planets, active.id, 'overview-planet-select')}
          <button type="button" class="secondary" id="overview-refresh">Refresh telemetry</button>
        </div>
        <section class="hero-panel planet-hero">
          ${banner ? `<img class="planet-banner" src="${escapeHtml(banner)}" alt="Rendered orbital view of ${escapeHtml(active.name)}">` : '<div class="planet-banner asset-missing" role="img" aria-label="Planet visual unavailable"></div>'}
          <div class="hero-overlay"><span class="eyebrow">Selected colony · [${formatNumber(active.galaxy)}:${formatNumber(active.system)}:${formatNumber(active.position)}]</span><h2>${escapeHtml(active.name)}</h2><p>Visual seed ${escapeHtml(active.visualSeed)} · ${escapeHtml(active.visualVersion)}</p></div>
        </section>
        <section class="metric-grid" aria-label="Resource reserves">
          ${[['Metal', resources.metal], ['Crystal', resources.crystal], ['Deuterium', resources.deuterium], ['Dark matter', resources.darkMatter]].map(([label, value]) => `<article class="metric-card"><span>${label}</span><strong>${formatNumber(value)}</strong></article>`).join('')}
        </section>
        <div id="overview-resources">${resourceTelemetry(active, projection)}</div>
        <section class="dashboard-grid">
          <article class="panel"><div class="panel-heading"><div><span class="eyebrow">Commander profile</span><h2>${escapeHtml(profile.username)}</h2></div><span class="rank-badge">#${formatNumber(profile.rank)}</span></div><dl class="detail-list"><div><dt>Alliance</dt><dd>${escapeHtml(profile.allianceTag || 'Unaligned')}</dd></div><div><dt>Email</dt><dd>${escapeHtml(profile.email)}</dd></div></dl><form id="rename-planet-form" class="inline-form"><label for="planet-name">Rename selected colony<input id="planet-name" name="name" value="${escapeHtml(active.name)}" maxlength="100" required></label><button type="submit">Rename planet</button><p class="form-feedback" role="status" aria-live="polite"></p></form></article>
          <article class="panel"><div class="panel-heading"><div><span class="eyebrow">Empire</span><h2>Colonies</h2></div><span class="count-badge">${planets.length}</span></div><div class="planet-list">${planets.map((planet) => `<a class="planet-row" href="/galaxy?galaxy=${encodeURIComponent(numeric(planet.galaxy))}&system=${encodeURIComponent(numeric(planet.system))}"><span class="planet-dot" aria-hidden="true"></span><span><strong>${escapeHtml(planet.name)}</strong><small>[${formatNumber(planet.galaxy)}:${formatNumber(planet.system)}:${formatNumber(planet.position)}]</small></span><span>${formatNumber(numeric(planet.metal) + numeric(planet.crystal) + numeric(planet.deuterium))}</span></a>`).join('')}</div></article>
        </section>`;
      $('.planet-banner', root)?.addEventListener('error', (event) => event.currentTarget.classList.add('asset-missing'));
      $('#overview-planet-select', root)?.addEventListener('change', (event) => {
        root.dataset.selectedPlanet = event.currentTarget.value;
        reload();
      });
      $('#overview-refresh', root)?.addEventListener('click', reload);
      const renameForm = $('#rename-planet-form', root);
      renameForm?.addEventListener('submit', (event) => {
        event.preventDefault();
        const submit = $('button[type="submit"]', renameForm);
        withButtonLock(submit, async () => {
          feedback(renameForm, 'Renaming colony…');
          try {
            const result = await api(`/api/planets/${encodeURIComponent(active.id)}/rename`, {
              method: 'POST', body: jsonBody({ name: String(new FormData(renameForm).get('name') || '') })
            });
            feedback(renameForm, `${result.oldName} renamed to ${result.newName}.`);
            await reload();
          } catch (error) { feedback(renameForm, error.message, true); }
        });
      });
      installResourcePolling(root, active.id, '#overview-resources');
      finish(root);
    } catch (error) { failure(root, error, reload); }
  }

