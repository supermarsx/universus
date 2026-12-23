  // --- Names of achievements, badges and rewards -------------------------------
  // Players read the same ones; `locale.rs` takes them from their texts.

  /** `kind`: `achievement` or `badge`. Without a translation it is the name of the catalogue. */
  const entryName = (kind, { code, name }) => texts[`name.${kind}.${code}.name`] ? t(`name.${kind}.${code}.name`) : name || pretty(code);
  const boostName = (effect) => texts[`name.effect.${effect}`] ? t(`name.effect.${effect}`) : pretty(effect);
  const rewardText = (reward) => reward.type === 'darkMatter'
    ? t('name.reward.dark_matter', { amount: formatNumber(reward.amount) })
    : t('name.reward.booster', { effect: boostName(reward.effect), percent: reward.percent, hours: reward.hours });

