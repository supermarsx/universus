  // --- The catalogue of achievements ---------------------------------------------

  const BOOST_EFFECTS = ['metal', 'crystal', 'deuterium', 'energy', 'building_time', 'research_time', 'unit_time'];

  registerView('achievements', (root) => {
    const read = async () => (await staffApi('/api/admin/achievements')).achievements;
    const flat = ({ active, points, reward }) => ({
      active, points, kind: reward?.type ?? 'none',
      amount: reward?.amount ?? null, effect: reward?.effect ?? null, percent: reward?.percent ?? null, hours: reward?.hours ?? null
    });
    const rewardOf = ({ kind, amount, effect, percent, hours }) => kind === 'darkMatter' ? { type: kind, amount }
      : kind === 'booster' ? { type: kind, effect, percent, hours } : null;
    const about = ({ code, description }) => texts[`name.achievement.${code}.description`] ? t(`name.achievement.${code}.description`) : description;

    return loadPanel(root, read, (achievements, seen, reload) => {
      root.innerHTML = section(t('configuration.achievements.title'), dataTable({ caption: t('configuration.achievements.caption'), rows: achievements, empty: t('configuration.achievements.empty'), columns: [
        { label: t('configuration.given.achievement'), html: (entry) => `${escapeHtml(entryName('achievement', entry))}<span class="row-note">${escapeHtml(about(entry))}</span>` },
        { label: t('configuration.achievements.points'), number: true, value: (entry) => formatNumber(entry.points) },
        { label: t('configuration.achievements.badge'), value: (entry) => entry.badge ? entryName('badge', { code: entry.badge }) : '–' },
        { label: t('configuration.achievements.reward'), value: (entry) => entry.reward ? rewardText(entry.reward) : '–' },
        { label: t('configuration.payments.state'), html: (entry) => `${statusChip(t(entry.active ? 'configuration.achievements.active' : 'configuration.achievements.inactive'), entry.active ? 'good' : '')}${entry.secret ? ` ${statusChip(t('configuration.achievements.secret'))}` : ''}` },
        { label: t('configuration.actions'), html: (entry) => actButton('change', entry.id, t('configuration.change'), entryName('achievement', entry)) }
      ] }), { text: t('configuration.achievements.text') });

      wireActions(root, {
        change: (id) => {
          let entry = achievements.find((one) => String(one.id) === id);
          return changeSomething({
            title: entryName('achievement', entry), text: about(entry), seen, command: true, reload,
            fields: [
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
            wire: (dialog) => $('#edit-kind', dialog).dispatchEvent(new Event('change', { bubbles: true })),
            wrong: ({ code }) => code === 'reward' ? 'kind' : code,
            // Only what changes: whoever sends a reward is known as the one who set it.
            request: (values) => {
              const reward = rewardOf(values);
              return {
                path: `/api/admin/achievements/${entry.id}`, method: 'PATCH',
                body: {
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

