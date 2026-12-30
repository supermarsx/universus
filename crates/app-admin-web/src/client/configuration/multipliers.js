  // Use the ordinary configuration table and review flow. The API stores JSON
  // as a string, so only parse it at the field boundary.
  const multiplierLabel = key => t('configuration.schedule.' + key);
  const multiplierAxes = ['days', 'economy', 'military', 'research', 'total'];
  const multiplierKeys = {
    'resources.production_multiplier': 'production',
    'resources.metal_multiplier': 'metal',
    'resources.crystal_multiplier': 'crystal',
    'resources.deuterium_multiplier': 'deuterium',
    'buildings.time_multiplier': 'build_time',
    'buildings.cost_multiplier': 'build_cost',
    'research.time_multiplier': 'research_time',
    'research.cost_multiplier': 'research_cost'
  };
  const maxMultiplierRows = 64;
  function multiplierRows(value) {
    try {
      const rows = JSON.parse(value);
      return Array.isArray(rows) && rows.every(row => row && typeof row === 'object') ? rows : null;
    } catch { return null; }
  }

  function multiplierProblem(rows, catalog = []) {
    if (!rows) return t('configuration.field.refused');
    if (rows.length > maxMultiplierRows) return t('configuration.schedule.limit', { count: maxMultiplierRows });
    const axes = new Map(), steps = new Set();
    for (const { key, by, at, value } of rows) {
      if (!Object.hasOwn(multiplierKeys, key) || !multiplierAxes.includes(by)) return t('configuration.choose');
      if (!Number.isSafeInteger(at) || at < 0 || !Number.isFinite(value) || value <= 0) return multiplierLabel('invalid');
      if (by === 'days' && at > 365000) return multiplierLabel(by) + ' · ' + t('configuration.field.at_most', { max: 365000 });
      const parameter = catalog.find(item => item.key === key);
      const min = Math.max(0.1, parameter?.minValue ?? 0);
      const max = Math.min(key.startsWith('resources.') ? 100 : 10, parameter?.maxValue ?? Infinity);
      if (value < min || value > max) return multiplierLabel(multiplierKeys[key]) + ' · ' + t('configuration.settings.range', { min, max });
      if (Number(value.toFixed(3)) !== value) return t('configuration.field.decimal', { count: 3 });
      if (axes.has(key) && axes.get(key) !== by) return multiplierLabel('mixed');
      axes.set(key, by);
      if (steps.has(key + ':' + at)) return multiplierLabel('duplicate');
      steps.add(key + ':' + at);
    }
    return '';
  }

  function multiplierSort(rows) {
    return [...rows].sort((a, b) => String(a.key).localeCompare(String(b.key), 'en') || a.at - b.at);
  }

  function multiplierSummary(value, catalog) {
    const rows = multiplierRows(value);
    const error = multiplierProblem(rows, catalog);
    if (error) return error;
    const number = new Intl.NumberFormat(language, { maximumFractionDigits: 12 });
    return multiplierSort(rows).map(({ key, by, at, value }) =>
      `${multiplierLabel(multiplierKeys[key])} · ${multiplierLabel(by)} ≥ ${formatNumber(at)} → ${number.format(value)}×`
    ).join('\n') || t('configuration.none');
  }

  function multiplierField(base, setting, hint) {
    return { ...base, type: 'multiplierSchedule', original: setting.value, hint, catalog: setting.catalog,
      blank: { by: 'days' },
      columns: [
        { name: 'key', label: t('configuration.settings.setting'), type: 'choice',
          options: Object.entries(multiplierKeys).map(([key, label]) => [key, multiplierLabel(label)]) },
        { name: 'by', label: multiplierLabel('by'), type: 'choice', options: multiplierAxes.map(axis => [axis, multiplierLabel(axis)]) },
        { name: 'at', label: multiplierLabel('at'), type: 'whole', min: 0 },
        { name: 'value', label: multiplierLabel('value'), type: 'multiplierValue' }
      ] };
  }

  FIELD_TYPES.multiplierValue = {
    input: (field, value, attributes) => `<input ${attributes} type="number" step="0.001" min="0.1" max="100" value="${escapeHtml(value ?? '')}">`,
    read: FIELD_TYPES.whole.read
  };

  FIELD_TYPES.multiplierSchedule = {
    group: true,
    input: (field, value, attributes, id) => FIELD_TYPES.table.input(field, multiplierRows(value), attributes, id)
      + `<p class="row-title">${escapeHtml(multiplierLabel('preview'))}</p><p class="long-text" role="status" data-schedule-preview></p>`,
    read: (field, node) => {
      const rows = FIELD_TYPES.table.read(field, node);
      const encoded = list => JSON.stringify(multiplierSort(list).map(({ key, by, at, value }) => ({ key, by, at, value })));
      const original = multiplierRows(field.original);
      const result = encoded(rows);
      return original && result === encoded(original) ? field.original : result;
    },
    problem: (field, node, value) => FIELD_TYPES.table.problem(field, node) || multiplierProblem(multiplierRows(value), field.catalog),
    show: (field, value) => multiplierSummary(value)
  };

  function wireMultiplierSchedule(dialog, field) {
    const node = $('#edit-value', dialog);
    const preview = $('[data-schedule-preview]', node);
    function refresh() {
      const value = FIELD_TYPES.multiplierSchedule.read(field, node);
      preview.textContent = multiplierSummary(value, field.catalog);
      $('[data-add-row]', node).disabled = $$('[data-row]', node).length >= maxMultiplierRows;
    }
    node.addEventListener('input', refresh);
    node.addEventListener('change', refresh);
    // The shared dialog listener adds or removes rows after the button click.
    dialog.addEventListener('click', event => {
      if (event.target.closest('[data-add-row], [data-remove-row]')) refresh();
    });
    refresh();
  }
