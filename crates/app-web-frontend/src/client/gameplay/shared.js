  const SHIP_CATALOG = [
    ['smallCargo', 'Small Cargo'], ['largeCargo', 'Large Cargo'],
    ['lightFighter', 'Light Fighter'], ['heavyFighter', 'Heavy Fighter'],
    ['cruiser', 'Cruiser'], ['battleship', 'Battleship'],
    ['battlecruiser', 'Battlecruiser'], ['bomber', 'Bomber'],
    ['destroyer', 'Destroyer'], ['deathstar', 'Deathstar'],
    ['recycler', 'Recycler'], ['espionageProbe', 'Espionage Probe'],
    ['solarSatellite', 'Solar Satellite'], ['colonyShip', 'Colony Ship']
  ].map(([shipType, name]) => ({ shipType, name }));

  function clearLiveTimers(root) {
    if (root._queueTimer) window.clearInterval(root._queueTimer);
    if (root._resourceTimer) window.clearInterval(root._resourceTimer);
    root._queueTimer = null;
    root._resourceTimer = null;
  }

  function wireCountdowns(root) {
    if (root._queueTimer) window.clearInterval(root._queueTimer);
    const tick = () => {
      $$('[data-countdown]', root).forEach((node) => {
        const remaining = Math.max(0, numeric(node.dataset.remaining));
        node.textContent = remaining > 0 ? formatDuration(remaining) : 'Due for processing';
        node.dataset.remaining = String(Math.max(0, remaining - 1));
      });
    };
    tick();
    root._queueTimer = window.setInterval(() => {
      if (!root.isConnected) return window.clearInterval(root._queueTimer);
      tick();
    }, 1000);
  }

  function costMarkup(cost, secondsKey = 'timeSeconds') {
    return `<dl class="mini-cost economy-cost">
      <div><dt>Metal</dt><dd>${formatNumber(cost.metal ?? cost.totalMetal)}</dd></div>
      <div><dt>Crystal</dt><dd>${formatNumber(cost.crystal ?? cost.totalCrystal)}</dd></div>
      <div><dt>Deuterium</dt><dd>${formatNumber(cost.deuterium ?? cost.totalDeuterium)}</dd></div>
      <div><dt>Energy</dt><dd>${formatNumber(cost.energyRequired)}</dd></div>
      <div><dt>Duration</dt><dd>${formatDuration(cost[secondsKey])}</dd></div>
    </dl>`;
  }

  function planetPicker(planets, selectedId, id, label = 'Active colony') {
    return `<label for="${escapeHtml(id)}">${escapeHtml(label)}<select id="${escapeHtml(id)}" name="planetId">${planets.map((planet) => `<option value="${escapeHtml(planet.id)}" ${String(planet.id) === String(selectedId) ? 'selected' : ''}>${escapeHtml(planet.name)} [${formatNumber(planet.galaxy)}:${formatNumber(planet.system)}:${formatNumber(planet.position)}]</option>`).join('')}</select></label>`;
  }

  function resourceTelemetry(planet, projection) {
    const stocks = [
      ['Metal', planet.metal, projection.storageCap?.metal, projection.productionPerHour?.metal],
      ['Crystal', planet.crystal, projection.storageCap?.crystal, projection.productionPerHour?.crystal],
      ['Deuterium', planet.deuterium, projection.storageCap?.deuterium, projection.productionPerHour?.deuterium]
    ];
    return `<section class="resource-telemetry" aria-label="Live resources for ${escapeHtml(planet.name)}">
      <div class="resource-stock-grid">${stocks.map(([label, stock, cap, rate]) => {
        const safeCap = Math.max(1, numeric(cap));
        const percent = Math.min(100, Math.max(0, numeric(stock) / safeCap * 100));
        return `<article class="resource-stock"><span>${escapeHtml(label)}</span><strong>${formatNumber(stock)} <small>/ ${formatNumber(cap)}</small></strong><progress max="100" value="${percent}" aria-label="${escapeHtml(label)} storage ${Math.round(percent)} percent full"></progress><small class="${numeric(rate) < 0 ? 'negative' : 'positive'}">${signed(rate)} per hour</small></article>`;
      }).join('')}</div>
      <dl class="resource-breakdown">
        <div><dt>Deuterium gross</dt><dd>${signed(projection.productionBreakdown?.deuteriumGrossPerHour)} / h</dd></div>
        <div><dt>Fusion fuel burn</dt><dd class="negative">${signed(-Math.abs(numeric(projection.productionBreakdown?.fusionFuelPerHour)))} / h</dd></div>
        <div><dt>Energy supply</dt><dd>${formatNumber(projection.energy?.supply)}</dd></div>
        <div><dt>Energy demand</dt><dd>${formatNumber(projection.energy?.demand)}</dd></div>
        <div><dt>Energy net</dt><dd class="${numeric(projection.energy?.net) < 0 ? 'negative' : 'positive'}">${signed(projection.energy?.net)}</dd></div>
        <div><dt>Production factor</dt><dd>${formatNumber(numeric(projection.productionFactor) * 100)}%</dd></div>
        <div><dt>Fusion reactor</dt><dd>${projection.fusionOnline ? 'Online' : 'Offline'}</dd></div>
      </dl>
    </section>`;
  }

  function installResourcePolling(root, planetId, targetSelector) {
    if (root._resourceTimer) window.clearInterval(root._resourceTimer);
    root._resourceTimer = window.setInterval(async () => {
      if (!root.isConnected) return window.clearInterval(root._resourceTimer);
      try {
        const [planets, projection] = await Promise.all([
          api('/api/planets'),
          api(`/api/planets/${encodeURIComponent(planetId)}/resources`)
        ]);
        const planet = planets.find((item) => String(item.id) === String(planetId));
        const target = $(targetSelector, root);
        if (planet && target) target.innerHTML = resourceTelemetry(planet, projection);
      } catch (_) {
        // Keep the last confirmed snapshot; the next interval retries without
        // replacing useful telemetry with an invented state.
      }
    }, 30000);
  }

  function queueCountdown(seconds) {
    return `<time data-countdown data-remaining="${Math.max(0, numeric(seconds))}">${formatDuration(seconds)}</time>`;
  }

