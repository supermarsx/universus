  async function loadBuildings(root) {
    const reload = () => loadBuildings(root);
    clearLiveTimers(root);
    loading(root, 'Loading colonies and construction controls…');
    try {
      const planets = await api('/api/planets');
      const planet = planets.find((item) => String(item.id) === root.dataset.selectedPlanet) || planets[0];
      if (!planet) {
        root.innerHTML = '<div class="empty-state">A colonized planet is required before construction can begin.</div>';
        finish(root);
        return;
      }
      root.dataset.selectedPlanet = String(planet.id);
      const [projection, catalog, queue] = await Promise.all([
        api(`/api/planets/${encodeURIComponent(planet.id)}/resources`),
        api(`/api/planets/${encodeURIComponent(planet.id)}/buildings`),
        api(`/api/planets/${encodeURIComponent(planet.id)}/build-queue`)
      ]);
      const available = catalog.filter((building) => building.available && building.quote);
      root.innerHTML = `
        <div class="progression-toolbar">
          ${planetPicker(planets, planet.id, 'building-planet-select', 'Construction colony')}
          <button type="button" class="secondary" id="building-refresh">Refresh queue and quotes</button>
        </div>
        <div id="building-resources">${resourceTelemetry(planet, projection)}</div>
        <section class="progression-layout">
          <article class="panel progression-catalog"><div class="panel-heading"><div><span class="eyebrow">Canonical catalogue</span><h2>All structures</h2></div><span class="count-badge">${catalog.length}</span></div>
            <p class="contract-note">Quotes are current previews, not reservations. Affordability and queue availability are revalidated atomically when submitted.</p><div class="card-grid building-catalog">${catalog.map((building) => `<article class="tech-card ${building.available ? '' : 'is-locked'}"><div class="panel-heading"><h3>${escapeHtml(building.name)}</h3><span class="level-chip">Lv ${formatNumber(building.currentLevel)} → ${formatNumber(building.nextLevel)}</span></div>${building.quote ? costMarkup(building.quote) : `<p class="unavailable-reason" role="note">${escapeHtml(building.unavailableReason || 'The server did not publish an upgrade quote.')}</p>`}<span class="status-chip ${building.available ? 'available' : 'locked'}">${building.available ? 'Prerequisites satisfied' : 'Unavailable — see reason'}</span></article>`).join('')}</div>
          </article>
          <aside class="progression-sidebar">
            <section class="panel"><div class="panel-heading"><div><span class="eyebrow">Construction queue</span><h2>${escapeHtml(planet.name)}</h2></div><button type="button" class="secondary compact-button" id="building-queue-refresh">Refresh</button></div>${queue.length ? queue.map((item) => `<div class="queue-item"><strong>${escapeHtml(item.name)} → level ${formatNumber(item.levelTarget)}</strong><span>${escapeHtml(pretty(item.status))} · ${queueCountdown(item.finishesInSeconds)}</span></div>`).join('') : '<div class="empty-state compact">The construction queue is idle.</div>'}</section>
            <section class="panel"><span class="eyebrow">Exact server quote</span><h2>Schedule next level</h2>${available.length ? `<form id="building-upgrade-form" class="stacked-form"><label for="building-type">Structure<select id="building-type" name="buildingType" required>${available.map((building) => `<option value="${escapeHtml(building.buildingType)}">${escapeHtml(building.name)} · level ${formatNumber(building.nextLevel)}</option>`).join('')}</select></label><div id="building-quote" class="quote-preview" aria-live="polite"></div><button type="button" class="secondary" id="building-quote-refresh">Refresh exact quote</button><button type="submit" ${queue.length ? 'disabled' : ''}>${queue.length ? 'Construction queue occupied' : 'Queue next level'}</button><p class="form-feedback ${queue.length ? 'is-error' : ''}" role="status" aria-live="polite">${queue.length ? 'The durable repository permits one active construction order for this colony. Wait for it to complete before enqueueing another.' : ''}</p></form>` : '<div class="empty-state compact">No structure currently meets its authoritative prerequisites.</div>'}</section>
          </aside>
        </section>`;
      $('#building-planet-select', root)?.addEventListener('change', (event) => {
        root.dataset.selectedPlanet = event.currentTarget.value;
        reload();
      });
      $('#building-refresh', root)?.addEventListener('click', reload);
      $('#building-queue-refresh', root)?.addEventListener('click', reload);
      const form = $('#building-upgrade-form', root);
      const refreshQuote = async () => {
        if (!form) return null;
        const target = $('#building-quote', form);
        target.textContent = 'Refreshing authoritative quote…';
        try {
          const quote = await api(`/api/planets/${encodeURIComponent(planet.id)}/build-quote`, {
            method: 'POST', body: jsonBody({ buildingType: form.elements.buildingType.value })
          });
          target.classList.remove('is-error');
          target.innerHTML = `<strong>${escapeHtml(quote.name)} · level ${formatNumber(quote.nextLevel)}</strong>${costMarkup(quote)}`;
          return quote;
        } catch (error) {
          target.textContent = error.message;
          target.classList.add('is-error');
          return null;
        }
      };
      form?.elements.buildingType.addEventListener('change', refreshQuote);
      if (form) $('#building-quote-refresh', form)?.addEventListener('click', refreshQuote);
      form?.addEventListener('submit', (event) => {
        event.preventDefault();
        if (queue.length) return feedback(form, 'The construction queue is occupied for this colony.', true);
        const submit = $('button[type="submit"]', form);
        withButtonLock(submit, async () => {
          feedback(form, 'Validating current price and prerequisites…');
          const quote = await refreshQuote();
          if (!quote) return feedback(form, 'Construction cannot be queued without a current server quote.', true);
          try {
            const result = await api(`/api/planets/${encodeURIComponent(planet.id)}/build`, { method: 'POST', body: jsonBody({ buildingType: quote.buildingType }) });
            feedback(form, `${pretty(result.buildingType)} level ${result.levelTarget} queued · ${formatDuration(result.finishesInSeconds)} remaining.`);
            await reload();
          } catch (error) { feedback(form, error.message, true); }
        });
      });
      if (form) await refreshQuote();
      wireCountdowns(root);
      installResourcePolling(root, planet.id, '#building-resources');
      finish(root);
    } catch (error) { failure(root, error, reload); }
  }

