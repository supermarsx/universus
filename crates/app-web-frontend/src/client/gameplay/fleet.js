  async function loadFleet(root) {
    const reload = () => loadFleet(root);
    loading(root, 'Tracking fleet telemetry…');
    try {
      const [fleets, planets] = await Promise.all([api('/api/fleet'), api('/api/planets')]);
      root.innerHTML = `<section class="dashboard-grid wide-first"><article class="panel"><div class="panel-heading"><div><span class="eyebrow">Live command telemetry</span><h2>Fleet movements</h2></div><span class="count-badge">${fleets.length}</span></div><div class="movement-list">${fleets.length ? fleets.map((fleet) => `<button type="button" class="movement-row" data-fleet="${escapeHtml(fleet.fleetId)}"><span class="mission-icon">${escapeHtml(String(fleet.mission).slice(0, 1).toUpperCase())}</span><span><strong>${escapeHtml(pretty(fleet.mission))}</strong><small>${escapeHtml(fleet.origin)} → ${escapeHtml(fleet.destination)}</small></span><span><strong>${formatNumber(fleet.totalShips)} ships</strong><small>${formatDuration(fleet.etaSeconds)}</small></span></button>`).join('') : '<div class="empty-state">No fleets are currently in transit.</div>'}</div><div id="fleet-detail" class="inline-result" aria-live="polite">Select a movement for its ship manifest.</div></article><aside class="panel"><span class="eyebrow">Command uplink</span><h2>Dispatch fleet</h2>${planets.length ? `<form id="fleet-form" class="stacked-form"><label>Origin colony<select name="originPlanetId">${planets.map((planet) => `<option value="${escapeHtml(planet.id)}">${escapeHtml(planet.name)} · [${planet.galaxy}:${planet.system}:${planet.position}]</option>`).join('')}</select></label><label>Mission<select name="mission"><option value="transport">Transport</option><option value="attack">Attack</option><option value="deploy">Deploy</option><option value="espionage">Espionage</option><option value="colonize">Colonize</option><option value="harvest">Harvest</option><option value="expedition">Expedition</option><option value="destroy">Moon destruction</option></select></label><label>Target type<select name="targetKind"><option value="planet">Planet</option><option value="moon">Moon</option><option value="debris">Debris field</option><option value="empty_coordinate">Empty coordinate</option><option value="expedition_slot">Expedition slot</option></select></label><label>Target coordinates<input name="target" value="[1:121:4]" pattern="\[[0-9]+:[0-9]+:[0-9]+\]" required></label><label>Ship class<select name="shipType"><option value="smallCargo">Small Cargo</option><option value="largeCargo">Large Cargo</option><option value="lightFighter">Light Fighter</option><option value="cruiser">Cruiser</option><option value="colonyShip">Colony Ship</option><option value="recycler">Recycler</option><option value="espionageProbe">Espionage Probe</option><option value="deathstar">Deathstar</option></select></label><label>Count<input type="number" name="count" min="1" value="1" required></label><label>Speed<input type="range" name="speedPercent" min="10" max="100" step="10" value="100"></label><label>Metal cargo<input type="number" name="cargoMetal" min="0" value="0"></label><label>Crystal cargo<input type="number" name="cargoCrystal" min="0" value="0"></label><label>Deuterium cargo<input type="number" name="cargoDeuterium" min="0" value="0"></label><button type="submit">Transmit orders</button><p class="form-feedback" role="status" aria-live="polite"></p></form>` : '<div class="empty-state compact">A colony is required before a fleet can launch.</div>'}</aside></section>`;
      const renderFleetDetail = async (fleetId) => {
        const detail = $('#fleet-detail', root);
        if (!detail) return;
        detail.textContent = 'Decrypting manifest and event timeline…';
        try {
          const [fleet, events] = await Promise.all([
            api(`/api/fleet/${encodeURIComponent(fleetId)}`),
            api(`/api/fleet/${encodeURIComponent(fleetId)}/events`)
          ]);
          const canRecall = fleet.status === 'outbound';
          detail.innerHTML = `<div class="panel-heading"><div><strong>${escapeHtml(fleet.fleetId)} · ${escapeHtml(pretty(fleet.status))}</strong><span>${fleet.ships.map((ship) => `${formatNumber(ship.count)} × ${escapeHtml(pretty(ship.shipType))}`).join(' · ')}</span></div>${canRecall ? '<button type="button" class="secondary fleet-recall">Recall fleet</button>' : '<button type="button" class="secondary" disabled aria-disabled="true">Recall unavailable</button>'}</div><dl class="detail-list"><div><dt>Mission</dt><dd>${escapeHtml(pretty(fleet.mission))}</dd></div><div><dt>Route</dt><dd>${escapeHtml(fleet.origin)} → ${escapeHtml(fleet.destination)}</dd></div><div><dt>Fuel consumed</dt><dd>${formatNumber(fleet.fuelConsumed)}</dd></div><div><dt>Phase ETA</dt><dd>${formatDuration(fleet.etaSeconds)}</dd></div></dl><h3>Mission timeline</h3><ol class="timeline-list">${events.length ? events.map((entry) => `<li><strong>${escapeHtml(pretty(entry.eventType))}</strong><time datetime="${new Date(Number(entry.occurredAt) * 1000).toISOString()}">${escapeHtml(new Date(Number(entry.occurredAt) * 1000).toLocaleString())}</time><small>${escapeHtml(JSON.stringify(entry.payload || {}))}</small></li>`).join('') : '<li>No durable mission events have been recorded.</li>'}</ol><p class="form-feedback" role="status" aria-live="polite"></p>`;
          const recall = $('.fleet-recall', detail);
          recall?.addEventListener('click', () => withButtonLock(recall, async () => {
            feedback(detail, 'Submitting recall against the current authoritative fleet phase…');
            try {
              const recalled = await api(`/api/fleet/${encodeURIComponent(fleetId)}/recall`, { method: 'POST' });
              feedback(detail, `Recall accepted. Fleet is now ${pretty(recalled.status)}.`);
              root._selectedFleetId = fleetId;
              await reload();
            } catch (error) { feedback(detail, error.message, true); }
          }));
        } catch (error) { detail.textContent = error.message; }
      };
      $$('.movement-row', root).forEach((button) => button.addEventListener('click', () => {
        root._selectedFleetId = button.dataset.fleet;
        renderFleetDetail(button.dataset.fleet);
      }));
      const form = $('#fleet-form', root);
      let pendingFleetLaunch = null;
      form?.addEventListener('submit', async (event) => {
        event.preventDefault(); const data = Object.fromEntries(new FormData(form));
        const coordinates = String(data.target).match(/^\[(\d+):(\d+):(\d+)\]$/);
        if (!coordinates) return feedback(form, 'Target coordinates must use [galaxy:system:position].', true);
        const launchFacts = { mission: data.mission, sourceKind: 'planet', originPlanetId: data.originPlanetId, targetKind: data.targetKind, targetGalaxy: Number(coordinates[1]), targetSystem: Number(coordinates[2]), targetPosition: Number(coordinates[3]), ships: [{ shipType: data.shipType, count: Number(data.count) }], cargo: { metal: Number(data.cargoMetal), crystal: Number(data.cargoCrystal), deuterium: Number(data.cargoDeuterium) }, speedPercent: Number(data.speedPercent), holdSeconds: 0 };
        const launchFingerprint = JSON.stringify(launchFacts);
        if (!pendingFleetLaunch || pendingFleetLaunch.fingerprint !== launchFingerprint) {
          pendingFleetLaunch = { fingerprint: launchFingerprint, commandId: globalThis.crypto?.randomUUID?.() || `fleet-${Date.now()}-${Math.random().toString(16).slice(2)}` };
        }
        const submit = $('button[type="submit"]', form);
        withButtonLock(submit, async () => {
          feedback(form, `Transmitting command ${pendingFleetLaunch.commandId}…`);
          try {
            const result = await api('/api/fleet/send', { method: 'POST', body: jsonBody({ commandId: pendingFleetLaunch.commandId, ...launchFacts }) });
            feedback(form, `${result.fleet.totalShips} ships accepted under command ${result.fleet.commandId}.`);
            pendingFleetLaunch = null;
            root._selectedFleetId = result.fleet.fleetId;
            await reload();
          } catch (error) { feedback(form, `${error.message} Retrying unchanged orders will reuse the same command.`, true); }
        });
      });
      if (root._selectedFleetId && fleets.some((fleet) => String(fleet.fleetId) === String(root._selectedFleetId))) renderFleetDetail(root._selectedFleetId);
      finish(root);
    } catch (error) { failure(root, error, reload); }
  }

