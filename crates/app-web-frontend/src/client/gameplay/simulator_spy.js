  // --- Target snapshots from the player's own probes -------------------------

  function simulatorSpySource(report) {
    // Zero units seen is different from not seeing the fleet. Only list gaps
    // relevant to the simulator, not buildings or unrelated research.
    const missing = [];
    function seen(section, label) {
      if (report[section] != null && !report.unknown?.includes(section)) return report[section];
      missing.push(t(label));
      return null;
    }
    const ships = seen('ships', 'gameplay.fleet.ships_label');
    const defenses = seen('defenses', 'page.defences');
    const research = seen('research', 'page.research');
    const resources = seen('resources', 'gameplay.reports.resources');
    const target = report.target;
    return {
      id: String(report.reportId),
      label: [target.username ?? t('gameplay.reports.unknown_player'), place(target),
        placeKind(target.kind), formatDateTime(numeric(report.createdAt) * 1000)].join(' · '),
      units: Object.fromEntries([...presentUnits(ships), ...presentUnits(defenses)]),
      levels: Object.fromEntries(Object.entries(research || {}).map(([key, value]) => [ruleKey(key), numeric(value)])),
      stock: resources && { metal: numeric(resources.metal), crystal: numeric(resources.crystal), deuterium: numeric(resources.deuterium) },
      missing
    };
  }

  async function simulatorSpySources(wantedId = null) {
    const path = REPORT_TABS.spy.path;
    const reports = await api(`${path}?limit=${REPORT_PAGE}`, { fresh: true });
    const sources = reports.map(simulatorSpySource);
    // Older reports are reached from their own page. Only the ID travels
    // through the URL. The player-scoped endpoint checks ownership again.
    const wanted = String(wantedId ?? '');
    if (/^[1-9]\d{0,9}$/.test(wanted) && Number(wanted) <= 2147483647 && !sources.some(source => source.id === wanted)) {
      try {
        const report = await api(`${path}/${id(wanted)}`, { fresh: true });
        if (String(report.reportId) === wanted) sources.unshift(simulatorSpySource(report));
      } catch (error) {
        if (error.status !== 404) throw error;
      }
    }
    return sources;
  }
