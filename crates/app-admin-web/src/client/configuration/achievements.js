  // --- The catalogue of achievements ---------------------------------------------

  const BOOST_EFFECTS = ['metal', 'crystal', 'deuterium', 'energy', 'building_time', 'research_time', 'unit_time'];

  const awardLanguages = ['pt-PT', 'es-ES', 'de-DE', 'fr-FR', 'it-IT'];
  const awardLabel = key => t('configuration.achievements.' + key);
  function awardCopy(entry) {
    return entry.translations?.[language] || entry.translations?.['en-US'] || {
      name: entryName('achievement', entry),
      description: texts[`name.achievement.${entry.code}.description`] ? t(`name.achievement.${entry.code}.description`) : entry.description
    };
  }
  function awardFields(entry) {
    const values = { name: entry.name, description: entry.description, art: entry.art || null, secret: entry.secret, threshold: entry.threshold };
    for (const tag of awardLanguages) {
      values['title-' + tag] = entry.translations?.[tag]?.name || null;
      values['about-' + tag] = entry.translations?.[tag]?.description || null;
    }
    return values;
  }
  function awardChanges(entry, values) {
    const old = awardFields(entry);
    const changes = {};
    for (const field of ['name','description','art','secret','threshold']) {
      if (values[field] !== old[field]) changes[field] = values[field] ?? '';
    }
    const translations = {};
    let changed = false;
    for (const tag of awardLanguages) {
      const name = values['title-' + tag], description = values['about-' + tag];
      if (name && description) translations[tag] = { name, description };
      if (name !== old['title-' + tag] || description !== old['about-' + tag]) changed = true;
    }
    if (changed) changes.translations = translations;
    return changes;
  }
  function awardEditor() {
    return [
      { name: 'name', label: t('configuration.name'), max: 128 },
      { name: 'description', label: t('configuration.description'), type: 'area', max: 1000 },
      { name: 'art', type: 'choice', optional: true, label: awardLabel('icon'), none: awardLabel('default'),
        options: goalPictures.map(code => [code, entryName('achievement', {code})]) },
      ...awardLanguages.flatMap(tag => [
        { name: 'title-' + tag, label: t('configuration.name') + ' · ' + tag, optional: true, max: 128 },
        { name: 'about-' + tag, label: t('configuration.description') + ' · ' + tag, type: 'area', optional: true, max: 1000 }
      ]),
      { name: 'secret', label: awardLabel('secret'), type: 'check' },
      { name: 'threshold', label: awardLabel('target'), type: 'whole', min: 1, max: Number.MAX_SAFE_INTEGER }
    ];
  }
  function wireAward(dialog) {
    const pick = $('#edit-art', dialog);
    const gallery = document.createElement('div');
    gallery.className = 'award-gallery';
    gallery.innerHTML = goalPictures.map(code => `<button type="button" class="secondary" data-art-choice="${code}" aria-label="${escapeHtml(entryName('achievement', {code}))}">${goalPicture({code})}</button>`).join('');
    pick.closest('.field').after(gallery);
    const highlight = () => $$('[data-art-choice]', gallery).forEach(button => button.setAttribute('aria-pressed', String(button.dataset.artChoice === pick.value)));
    gallery.addEventListener('click', event => {
      const button = event.target.closest('[data-art-choice]');
      if (!button) return;
      pick.value = button.dataset.artChoice;
      pick.dispatchEvent(new Event('change', { bubbles: true }));
    });
    pick.addEventListener('change', highlight);
    highlight();
    const group = document.createElement('details');
    group.innerHTML = `<summary>${escapeHtml(awardLabel('translations'))}</summary><p class="field-hint">${escapeHtml(awardLabel('pair'))}</p>`;
    gallery.after(group);
    for (const tag of awardLanguages) {
      const name = $('#edit-title-' + tag, dialog), about = $('#edit-about-' + tag, dialog);
      const section = document.createElement('details');
      section.innerHTML = `<summary>${escapeHtml(new Intl.DisplayNames([language], { type: 'language' }).of(tag))} · ${tag}</summary>`;
      section.append(name.closest('.field'), about.closest('.field'));
      group.append(section);
      const pair = () => {
        name.required = Boolean(about.value.trim());
        about.required = Boolean(name.value.trim());
      };
      dialog.addEventListener('submit', () => {
        pair();
        if (!name.validity.valid || !about.validity.valid) group.open = section.open = true;
      }, true);
      section.addEventListener('input', pair);
      pair();
    }
    $('#edit-kind', dialog).dispatchEvent(new Event('change', { bubbles: true }));
  }

  registerView('achievements', (root) => {
    const read = async () => (await staffApi('/api/admin/achievements')).achievements;
    const flat = ({ active, points, reward, ...entry }) => ({
      ...awardFields(entry),
      active, points, kind: reward?.type ?? 'none',
      amount: reward?.amount ?? null, effect: reward?.effect ?? null, percent: reward?.percent ?? null, hours: reward?.hours ?? null
    });
    const rewardOf = ({ kind, amount, effect, percent, hours }) => kind === 'darkMatter' ? { type: kind, amount }
      : kind === 'booster' ? { type: kind, effect, percent, hours } : null;
    const selected = new Set();
    let search = '', state = '';
    return loadPanel(root, read, (achievements, seen, reload) => {
      selected.clear();
      const byId = new Map(achievements.map(entry => [String(entry.id), entry]));
      let shown = [];
      const bulk = active => {
        const entries = achievements.filter(entry => selected.has(entry.id) && entry.active !== active);
        if (!entries.length) return;
        return changeSomething({
          title: awardLabel(active ? 'enable' : 'disable'), seen, command: true, reload, danger: !active,
          rows: entries.map(entry => [awardCopy(entry).name, t(active ? 'configuration.off' : 'configuration.on'), t(active ? 'configuration.on' : 'configuration.off')]),
          request: () => ({ path: '/api/admin/achievements', method: 'PATCH', body: { ids: entries.map(entry => entry.id), active } })
        });
      };
      root.innerHTML = section(awardLabel('title'), `
        <div class="toolbar">
          <label>${escapeHtml(t('configuration.search'))}<input type="search" data-find value="${escapeHtml(search)}"></label>
          <label>${escapeHtml(t('configuration.payments.state'))}<select data-state>
            <option value="">${escapeHtml(t('configuration.all'))}</option>
            ${['active','inactive','secret'].map(key => `<option value="${key}"${state === key ? ' selected' : ''}>${escapeHtml(awardLabel(key))}</option>`).join('')}
          </select></label>
        </div>
        <div class="toolbar award-tools">
          <label><input class="pick" type="checkbox" data-all> ${escapeHtml(t('people.several.page'))}</label>
          <span data-count role="status"></span>
          ${actButton('enable', '', awardLabel('enable'))}${actButton('disable', '', awardLabel('disable'))}
          ${actButton('clear', '', t('people.several.none'))}
        </div>
        <div data-awards></div>`, { text: awardLabel('text') });
      const table = $('[data-awards]', root);
      const all = $('[data-all]', root);
      function refresh() {
        const rows = [...selected].map(key => byId.get(String(key)));
        const count = shown.filter(entry => selected.has(entry.id)).length;
        all.checked = count > 0 && count === shown.length;
        all.indeterminate = count > 0 && !all.checked;
        all.disabled = !shown.length;
        $('[data-count]', root).textContent = t('people.several.chosen', { count: rows.length });
        $('[data-act="disable"]', root).disabled = !rows.some(entry => entry.active);
        $('[data-act="enable"]', root).disabled = !rows.some(entry => !entry.active);
        $('[data-act="clear"]', root).disabled = !rows.length;
      }
      function draw() {
        const needle = search.toLocaleLowerCase(language).trim();
        shown = achievements.filter(entry => {
          if (state === 'secret' ? !entry.secret : state && entry.active !== (state === 'active')) return false;
          const copy = awardCopy(entry);
          return [copy.name, copy.description, entry.code, entry.category, entry.statistic, entry.name].join(' ').toLocaleLowerCase(language).includes(needle);
        });
        table.innerHTML = dataTable({ caption: awardLabel('caption'), rows: shown, empty: awardLabel('empty'), columns: [
          { label: t('configuration.given.achievement'), html: entry => {
            const copy = awardCopy(entry);
            return `<label class="award-row"><input type="checkbox" class="pick" data-award="${Number(entry.id)}"${selected.has(entry.id) ? ' checked' : ''}>
              ${goalPicture(entry)}<span>${escapeHtml(copy.name)}<span class="row-note">${escapeHtml(copy.description)}</span>
              <span class="row-note">${escapeHtml(pretty(entry.statistic))} · ${formatNumber(entry.threshold)}</span></span></label>`;
          } },
          { label: awardLabel('points'), number: true, value: entry => formatNumber(entry.points) },
          { label: awardLabel('badge'), value: entry => entry.badge ? entryName('badge', { code: entry.badge }) : '–' },
          { label: awardLabel('reward'), value: entry => entry.reward ? rewardText(entry.reward) : '–' },
          { label: t('configuration.payments.state'), html: entry => statusChip(awardLabel(entry.active ? 'active' : 'inactive'), entry.active ? 'good' : '') + (entry.secret ? ' ' + statusChip(awardLabel('secret')) : '') },
          { label: t('configuration.actions'), html: entry => actButton('change', entry.id, t('configuration.change'), awardCopy(entry).name) }
        ] });
        refresh();
      }
      $('[data-find]', root).addEventListener('input', event => { search = event.target.value; draw(); });
      $('[data-state]', root).addEventListener('change', event => { state = event.target.value; draw(); });
      table.addEventListener('change', event => {
        const box = event.target.closest('[data-award]');
        if (!box) return;
        selected[box.checked ? 'add' : 'delete'](Number(box.dataset.award));
        refresh();
      });
      all.addEventListener('change', () => {
        for (const entry of shown) selected[all.checked ? 'add' : 'delete'](entry.id);
        draw();
      });
      draw();
      wireActions(root, {
        enable: () => bulk(true), disable: () => bulk(false), clear: () => { selected.clear(); draw(); },
        change: (id) => {
          let entry = achievements.find((one) => String(one.id) === id);
          return changeSomething({
            title: awardCopy(entry).name, text: awardCopy(entry).description, seen, command: true, reload,
            fields: [
              ...awardEditor(),
              { name: 'active', label: t('configuration.achievements.can_be_earned'), type: 'check' },
              { name: 'points', label: t('configuration.achievements.points'), type: 'whole', min: 0, max: 1000 },
              { name: 'kind', label: t('configuration.achievements.reward'), type: 'choice', options: [['none', t('configuration.achievements.no_reward')], ['darkMatter', t('people.dark_matter')], ['booster', t('configuration.shop.category.booster')]] },
              { name: 'amount', label: t('people.amount'), type: 'whole', min: 1, max: 10000, onlyIf: ['kind', 'darkMatter'] },
              { name: 'effect', label: t('configuration.achievements.effect'), type: 'choice', options: BOOST_EFFECTS.map((key) => [key, boostName(key)]), onlyIf: ['kind', 'booster'] },
              { name: 'percent', label: t('configuration.achievements.percent'), type: 'whole', min: 1, max: 100, onlyIf: ['kind', 'booster'] },
              { name: 'hours', label: t('configuration.shop.duration_hours'), type: 'whole', min: 1, max: 720, onlyIf: ['kind', 'booster'] }
            ],
            values: flat(entry),
            // Shows what belongs to the reward that the entry has now.
            wire: wireAward,
            preview: values => goalPicture({ code: entry.code, art: values.art }),
            wrong: ({ code }) => code === 'reward' ? 'kind' : code,
            // Only what changes: whoever sends a reward is known as the one who set it.
            request: (values) => {
              const reward = rewardOf(values);
              return {
                path: `/api/admin/achievements/${entry.id}`, method: 'PATCH',
                body: {
                  ...awardChanges(entry, values),
                  ...(values.active === entry.active ? {} : { active: values.active }),
                  ...(values.points === entry.points ? {} : { points: values.points }),
                  ...(same(reward, rewardOf(flat(entry))) ? {} : { reward })
                }
              };
            },
            current: async () => {
              entry = (await read()).find((one) => one.id === entry.id);
              return flat(entry);
            }
          });
        }
      });
    });
  });

