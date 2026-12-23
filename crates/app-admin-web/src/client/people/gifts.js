  // --- An achievement, badge or reward for one player -----------------------------

  const GIFT_NAMES = {
    achievements: (item) => entryName('achievement', item),
    badges: (item) => entryName('badge', item),
    rewards: (item) => `${rewardText(item.reward)} (${entryName('achievement', item)})`
  };

  /** What the player gets, with what comes along. */
  function giftWorth(kind, item) {
    if (kind !== 'achievements') return GIFT_NAMES[kind](item);
    return [
      GIFT_NAMES[kind](item),
      t('people.gift.points', { count: item.points }),
      item.badge && t('people.gift.badge', { name: entryName('badge', { code: item.badge }) }),
      item.reward && rewardText(item.reward)
    ].filter(Boolean).join(', ');
  }

  async function giveSomething(row) {
    // The shard of the player, as the address of the page names it.
    const headers = shardOf({ shardId: query().get('shard') });
    const gifts = await staffApi(`/api/admin/users/${row.id}/gifts`, { headers });
    const nobody = `<option value="">${say('people.gift.choose')}</option>`;
    const chosen = ({ elements }) => gifts[elements.kind.value]?.find((item) => String(item.id) === elements.entry.value);
    return act({
      title: t('people.gift.title'),
      target: player(row.id, row.username),
      fields: [
        { name: 'kind', label: t('people.gift.kind'), required: true, options: [['', t('people.gift.choose')], ['achievements', t('people.gift.achievement')], ['badges', t('people.gift.badge_kind')], ['rewards', t('people.gift.reward')]] },
        { name: 'entry', label: t('people.gift.entry'), required: true, options: [['', t('people.gift.choose')]], attributes: 'disabled' }
      ],
      wire(form) {
        const { kind, entry } = form.elements;
        kind.addEventListener('change', () => {
          const name = GIFT_NAMES[kind.value];
          entry.disabled = !name;
          entry.innerHTML = nobody + (gifts[kind.value] || []).map((item) => `<option value="${Number(item.id)}"${item.given ? ' disabled' : ''}>${item.given ? say('people.gift.has', { name: name(item) }) : escapeHtml(name(item))}</option>`).join('');
        });
      },
      effect: (form) => {
        const item = chosen(form);
        return item ? t('people.gift.effect', { what: giftWorth(form.elements.kind.value, item) }) : '';
      },
      confirm: t('people.gift.confirm'),
      tone: '',
      send: ({ values, commandId, reason }) => staffApi(`/api/admin/users/${row.id}/${values.kind.value}/${Number(values.entry.value)}`, { method: 'POST', headers, body: jsonBody({ commandId, reason }) })
    });
  }

