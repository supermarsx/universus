  async function loadShipyard(root) {
    const reload = () => loadShipyard(root);
    clearLiveTimers(root);
    loading(root, 'Opening orbital shipyard…');
    try {
      const planets = await api('/api/planets');
      const planet = planets.find((item) => String(item.id) === root.dataset.selectedPlanet) || planets[0];
      if (!planet) {
        root.innerHTML = '<div class="empty-state">A colonized planet is required before opening the shipyard.</div>';
        finish(root);
        return;
      }
      root.dataset.selectedPlanet = String(planet.id);
      const [projection, options, queue] = await Promise.all([
        api(`/api/planets/${encodeURIComponent(planet.id)}/resources`),
        api(`/api/shipyard/${encodeURIComponent(planet.id)}/build-options`),
        api(`/api/shipyard/${encodeURIComponent(planet.id)}/queue`)
      ]);
      const previews = await Promise.all(SHIP_CATALOG.map((ship) => captureApi(
        `/api/shipyard/${encodeURIComponent(planet.id)}/build-preview`, {
          method: 'POST', body: jsonBody({ shipType: ship.shipType, quantity: 1 })
        }
      )));
      const published = new Map(options.map((option) => [String(option.shipType), option]));
      const ships = SHIP_CATALOG.map((ship, index) => {
        const option = published.get(ship.shipType);
        const preview = previews[index];
        const unavailableReason = !preview.ok
          ? preview.error
          : !option
            ? 'The gateway did not publish this hull as buildable for the selected colony.'
            : '';
        return { ...ship, preview, prerequisitesSatisfied: Boolean(option && preview.ok), unavailableReason };
      });
      const available = ships.filter((ship) => ship.prerequisitesSatisfied);
      root.innerHTML = `<div class="progression-toolbar">${planetPicker(planets, planet.id, 'shipyard-planet-select', 'Shipyard colony')}<button type="button" class="secondary" id="shipyard-refresh">Refresh queue and catalogue</button></div><div id="shipyard-resources">${resourceTelemetry(planet, projection)}</div><section class="progression-layout"><article class="panel progression-catalog"><div class="panel-heading"><div><span class="eyebrow">${escapeHtml(planet.name)} orbital yard</span><h2>All ship classes</h2></div><span class="count-badge">${ships.length}</span></div><p class="contract-note">The completeness index supplies labels only. Every cost, duration, availability decision, and lock reason below comes from the gateway.</p><div class="card-grid ship-catalog">${ships.map((ship) => `<article class="tech-card ${ship.prerequisitesSatisfied ? '' : 'is-locked'}"><h3>${escapeHtml(ship.name)}</h3>${ship.preview.ok ? costMarkup(ship.preview.value, 'totalBuildTimeSeconds') : ''}${ship.unavailableReason ? `<p class="unavailable-reason" role="note">${escapeHtml(ship.unavailableReason)}</p>` : ''}<span class="status-chip ${ship.prerequisitesSatisfied ? 'available' : 'locked'}">${ship.prerequisitesSatisfied ? 'Prerequisites satisfied' : 'Unavailable — see reason'}</span></article>`).join('')}</div></article><aside class="progression-sidebar"><section class="panel"><div class="panel-heading"><div><span class="eyebrow">Assembly queue</span><h2>Active orders</h2></div><button type="button" class="secondary compact-button" id="shipyard-queue-refresh">Refresh</button></div>${queue.length ? queue.map((item) => `<div class="queue-item"><strong>${formatNumber(item.count)} × ${escapeHtml(pretty(item.shipType))}</strong><span>${queueCountdown(item.completesInSeconds)}</span></div>`).join('') : '<div class="empty-state compact">No hulls are under construction.</div>'}</section><section class="panel"><span class="eyebrow">Exact quantity quote</span><h2>Schedule production</h2>${available.length ? `<form id="shipyard-form" class="stacked-form"><label for="shipyard-type">Hull<select id="shipyard-type" name="shipType">${available.map((ship) => `<option value="${escapeHtml(ship.shipType)}">${escapeHtml(ship.name)}</option>`).join('')}</select></label><label for="shipyard-quantity">Quantity<input id="shipyard-quantity" type="number" name="quantity" min="1" max="1000000000" value="1" inputmode="numeric" required></label><div id="shipyard-quote" class="quote-preview" aria-live="polite"></div><button type="button" class="secondary" id="preview-build">Refresh exact quote</button><button type="submit" ${queue.length ? 'disabled' : ''}>${queue.length ? 'Shipyard queue occupied' : 'Add to queue'}</button><p class="form-feedback ${queue.length ? 'is-error' : ''}" role="status" aria-live="polite">${queue.length ? 'The durable repository permits one active shipyard order for this colony. Wait for it to complete before enqueueing another.' : ''}</p></form>` : '<div class="empty-state compact">No ship class currently meets its authoritative prerequisites.</div>'}</section></aside></section>`;
      $('#shipyard-planet-select', root)?.addEventListener('change', (event) => {
        root.dataset.selectedPlanet = event.currentTarget.value;
        reload();
      });
      $('#shipyard-refresh', root)?.addEventListener('click', reload);
      $('#shipyard-queue-refresh', root)?.addEventListener('click', reload);
      const form = $('#shipyard-form', root);
      const refreshPreview = async () => {
        if (!form) return null;
        const data = Object.fromEntries(new FormData(form));
        const target = $('#shipyard-quote', form);
        target.textContent = 'Refreshing authoritative quantity quote…';
        try {
          const preview = await api(`/api/shipyard/${encodeURIComponent(planet.id)}/build-preview`, { method: 'POST', body: jsonBody({ shipType: data.shipType, quantity: Number(data.quantity) }) });
          target.classList.remove('is-error');
          target.innerHTML = `<strong>${formatNumber(preview.count)} × ${escapeHtml(pretty(preview.shipType))}</strong>${costMarkup(preview, 'totalBuildTimeSeconds')}`;
          return preview;
        } catch (error) {
          target.textContent = error.message;
          target.classList.add('is-error');
          return null;
        }
      };
      if (form) {
        $('#preview-build', form)?.addEventListener('click', refreshPreview);
        form.elements.shipType.addEventListener('change', refreshPreview);
        form.elements.quantity.addEventListener('change', refreshPreview);
      }
      form?.addEventListener('submit', (event) => {
        event.preventDefault();
        if (queue.length) return feedback(form, 'The shipyard queue is occupied for this colony.', true);
        const submit = $('button[type="submit"]', form);
        withButtonLock(submit, async () => {
          feedback(form, 'Validating current price and prerequisites…');
          const preview = await refreshPreview();
          if (!preview) return feedback(form, 'Production cannot be queued without a current server quote.', true);
          try {
            const result = await api('/api/shipyard/build', { method: 'POST', body: jsonBody({ planetId: planet.id, shipType: preview.shipType, quantity: preview.count }) });
            feedback(form, `${result.quantity} × ${pretty(result.shipType)} queued · ${formatDuration(result.completesInSeconds)}.`);
            await reload();
          } catch (error) { feedback(form, error.message, true); }
        });
      });
      if (form) await refreshPreview();
      wireCountdowns(root);
      installResourcePolling(root, planet.id, '#shipyard-resources');
      finish(root);
    } catch (error) { failure(root, error, reload); }
  }

