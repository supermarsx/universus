  // The planet list is the one already read by chosenPlanet. The two other
  // owner-only lists are independent, so a failed read leaves the rest usable.
  // Labels are plain text. Consumers can warn about sources.unavailable.
  async function simulatorOwnSources(planets, levels, selectedPlanetId = colony.current?.id) {
    const sources = new Map();
    const unavailable = [];
    const [moons, fleets] = await Promise.allSettled([api('/api/moons'), api('/api/fleet')]);
    function rows(result, kind) {
      if (result.status === 'fulfilled' && Array.isArray(result.value)) return result.value;
      unavailable.push(kind);
      return [];
    }

    // A moon, its planet and a mission may share a number. Only identical
    // kind/id pairs refer to the same inventory, never equal coordinates.
    const current = planets.find(item => String(item.id) === String(selectedPlanetId)) ?? planets[0];
    function add(kind, key, label, inventory) {
      const id = `${kind}:${key}`;
      if (key == null || sources.has(id)) return;
      const allowed = kind === 'fleet' ? FLYING : unitsFor('defenders', 0);
      const units = Object.fromEntries(presentUnits(inventory).filter(([unit]) => allowed.includes(unit)));
      sources.set(id, { id, kind, label, units, levels: { ...levels }, current: kind === 'planet' && String(key) === String(current?.id) });
    }
    function stationed(kind, site) {
      add(kind, site.id, `${placeKind(kind)} · ${site.name} ${place(site)}`, { ...site.ships, ...site.defences });
    }
    for (const planet of planets) stationed('planet', planet);
    for (const moon of rows(moons, 'moon')) stationed('moon', moon);

    // /api/fleet is scoped to the viewer and contains the currently surviving
    // units. Neither the launch manifest nor the incoming-attack list belongs here.
    for (const fleet of rows(fleets, 'fleet').filter(isFlying)) {
      const path = [fleet.origin, fleet.destination];
      if (fleet.status === 'returning') path.reverse();
      const label = `${missionName(fleet.mission)} #${fleet.fleetId} · ${fleetStatus(fleet.status)} · ${path.join(' → ')}`;
      add('fleet', fleet.fleetId, label, fleet.units);
    }
    return Object.assign([...sources.values()], { unavailable });
  }
