  /** Planet and moon of a slot. A slot with debris only has neither. */
  function slotPicture(slot) {
    const planet = pictures.html(slot, 'iconUrl', { alt: `Planet ${slot.planetName}`, width: 128, height: 128, className: 'planet-orbit occupied', lazy: true });
    const moon = slot.moon ? pictures.html(slot.moon, 'iconUrl', { alt: `${slot.moon.name}, moon of ${slot.planetName}`, width: 128, height: 128, className: 'planet-moon', lazy: true }) : '';
    return `<div class="planet-place">${planet || '<div class="planet-orbit vacant"></div>'}${moon}</div>`;
  }

  async function loadGalaxy(root) {
    const controls = $('#galaxy-controls', root);
    const grid = $('#galaxy-slot-thumbnails', root);
    const status = $('#galaxy-status', root);
    const loadSystem = async () => {
      const galaxy = Number(controls.elements.galaxy.value);
      const system = Number(controls.elements.system.value);
      loading(grid, `Scanning [${galaxy}:${system}]…`);
      try {
        const view = await api(`/api/galaxy/${galaxy}/${system}`);
        const byPosition = new Map(view.slots.map((slot) => [slot.position, slot]));
        grid.innerHTML = Array.from({ length: 15 }, (_, index) => {
          const position = index + 1; const slot = byPosition.get(position);
          if (!slot) return `<article class="galaxy-slot empty"><span class="slot-number">${position}</span><div class="planet-orbit vacant"></div><strong>Unoccupied</strong><small>Available colony slot</small></article>`;
          const flags = [slot.isInactive && 'inactive', slot.isVacation && 'vacation', slot.isBanned && 'banned'].filter(Boolean).join(' · ');
          return `<article class="galaxy-slot"><span class="slot-number">${position}</span>${slotPicture(slot)}<strong>${escapeHtml(slot.planetName || slot.occupant || 'Debris field')}</strong><small>${escapeHtml(slot.allianceTag ? `[${slot.allianceTag}] ${slot.occupant}` : slot.occupant)}</small><span class="slot-status">${escapeHtml(flags || slot.status)}</span>${slot.debrisMetal || slot.debrisCrystal ? `<small>Debris ${formatNumber(slot.debrisMetal)} M / ${formatNumber(slot.debrisCrystal)} C</small>` : ''}</article>`;
        }).join('');
        status.textContent = `System [${view.galaxy}:${view.system}] · ${view.slots.filter((slot) => slot.planetName).length} occupied positions`;
        finish(grid);
      } catch (error) { failure(grid, error, loadSystem); }
    };
    const params = new URLSearchParams(window.location.search);
    if (params.has('galaxy')) controls.elements.galaxy.value = params.get('galaxy');
    if (params.has('system')) controls.elements.system.value = params.get('system');
    controls.addEventListener('submit', (event) => { event.preventDefault(); loadSystem(); });
    $('#galaxy-prev', root).addEventListener('click', () => { controls.elements.system.value = Math.max(1, Number(controls.elements.system.value) - 1); loadSystem(); });
    $('#galaxy-next', root).addEventListener('click', () => { controls.elements.system.value = Math.min(499, Number(controls.elements.system.value) + 1); loadSystem(); });
    loadSystem();
  }

