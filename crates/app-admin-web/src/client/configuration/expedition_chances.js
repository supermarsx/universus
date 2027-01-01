  const outcomeKeys = ['nothing', 'metal', 'crystal', 'deuterium', 'darkMatter', 'shipLoss', 'pirates', 'aliens', 'ships', 'blackHole'];
  const outcomeLabel = key => t('configuration.outcomes.' + key);

  // The original four- and eight-outcome tables keep later outcomes disabled.
  function expeditionChances(value) {
    let source;
    try { source = JSON.parse(value); } catch { return null; }
    if (!source || typeof source !== 'object' || Array.isArray(source)) return null;
    return Object.fromEntries(outcomeKeys.map(key => [key, Object.hasOwn(source, key) ? source[key] : 0]));
  }

  function outcomeTotal(chances) {
    if (!chances || !outcomeKeys.every(key => Number.isInteger(chances[key]) && chances[key] >= 0 && chances[key] <= 100)) return null;
    return outcomeKeys.reduce((total, key) => total + chances[key], 0);
  }

  function outcomeSummary(value) {
    const chances = expeditionChances(value);
    if (outcomeTotal(chances) !== 100) return t('configuration.settings.unavailable');
    return outcomeKeys.map(key => outcomeLabel(key) + ' ' + chances[key] + '%').join(' · ');
  }

  FIELD_TYPES.expeditionChances = {
    group: true,
    input: (field, value, attributes, id) => {
      const chances = expeditionChances(value);
      return `<div class="field-grid">${outcomeKeys.map(key => {
        const name = id + '-' + key;
        return `<div class="field"><label for="${name}">${escapeHtml(outcomeLabel(key))} (%)</label>
          <input type="number" inputmode="numeric" min="0" max="100" step="1" required id="${name}" name="${key}" value="${escapeHtml(chances?.[key] ?? '')}"></div>`;
      }).join('')}</div><p class="row-title" role="status" data-outcome-total></p>`;
    },
    read: (field, node) => {
      const chances = Object.fromEntries(outcomeKeys.map(key =>
        [key, FIELD_TYPES.whole.read({}, $(`[name="${key}"]`, node))]));
      const original = expeditionChances(field.original);
      return original && outcomeKeys.every(key => original[key] === chances[key]) ? field.original : JSON.stringify(chances);
    },
    problem: (field, node, value) => {
      const total = outcomeTotal(expeditionChances(value));
      if (total === null) return t('configuration.settings.expedition_outcomes_hint');
      return total === 100 ? '' : t('configuration.outcomes.total', { count: total });
    },
    show: (field, value) => outcomeSummary(value)
  };

  function wireExpeditionChances(dialog, field) {
    const node = $('#edit-value', dialog);
    const status = $('[data-outcome-total]', node);
    function refresh() {
      const total = outcomeTotal(expeditionChances(FIELD_TYPES.expeditionChances.read(field, node)));
      status.classList.toggle('is-bad', total !== 100);
      status.textContent = total === null ? t('configuration.settings.expedition_outcomes_hint') : t('configuration.outcomes.total', { count: total });
    }
    node.addEventListener('input', refresh);
    refresh();
  }
