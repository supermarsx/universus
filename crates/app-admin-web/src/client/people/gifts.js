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
    if (!can('payments:refund') || (row.id === ownId && !mayGrantSelf(row))) return null;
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


  // A grant requests exactly one active catalogue item at its reviewed price.
  const mayGiveShopItem = () => can('payments:refund') && (can('payments:read') || can('shop:analytics'));
  const shopGiftTitle = item => item.cosmetic ? item.name || pretty(item.code)
    : named('name.item', item.code.replaceAll('-', '_'));
  const shopGiftType = item => item.cosmetic ? named('configuration.shop.kind', item.kind)
    : named('configuration.shop.category', item.category);
  const shopGiftPrice = item => `${formatNumber(item.price)} ${t('shell.resource.dark_matter')}`;
  function shopGiftSummary(item, planet) {
    const effects = item.cosmetic ? [t('people.shop.permanent')] : Object.entries(item.effects || {}).map(([key, value]) => {
      const label = item.category === 'resource_pack' ? named('shell.resource', key) : named('configuration.shop.effect', key);
      return key === 'ad_free' ? label : `${label} ${formatNumber(value)}`;
    });
    return [shopGiftTitle(item), item.code, shopGiftPrice(item),
      item.durationHours && t('configuration.hours', { count: item.durationHours }),
      ...effects, planet && `${planet.name} ${place(planet)}`].filter(Boolean).join(' · ');
  }

  async function giveShopItem(row) {
    if (!mayGiveShopItem() || (row.id === ownId && !mayGrantSelf(row))) return null;
    const shardId = row.shardId ?? pageShard();
    const [shop, matrix] = await Promise.all([
      can('payments:read') ? rowApi('/api/admin/payments/settings', {}, shardId) : { items: [] },
      can('shop:analytics') ? rowApi('/api/admin/promotions', {}, shardId) : { cosmetics: [] }
    ]);
    const planets = row.planets || [];
    const items = [
      ...shop.items.filter(item => ['officer', 'booster'].includes(item.category) || (item.category === 'resource_pack' && planets.length))
        .map(item => ({ ...item, cosmetic: false })),
      ...matrix.cosmetics.filter(item => item.stockRemaining !== 0).map(item => ({ ...item, cosmetic: true }))
    ].filter(item => item.active && Number.isSafeInteger(item.price) && item.price > 0);
    if (!items.length) throw new Error(t('people.shop.empty'));
    const chosen = values => items[values.entry.value];
    const destination = values => chosen(values)?.category === 'resource_pack'
      ? planets.find(site => String(site.id) === values.planet.value) : null;
    const choose = ['', t('people.gift.choose')];
    return change(`/api/admin/users/${row.id}/shop-grant`, {
      shardId,
      title: t('people.shop.title'),
      target: `${player(row.id, row.username, shardId)} #${Number(row.id)} · ${say('people.universe')} #${Number(row.universeId)}`,
      fields: [
        { name: 'entry', label: t('configuration.shop.item'), required: true, hint: t('people.shop.review'),
          options: [choose, ...items.map((item, index) => [String(index), `${shopGiftType(item)} · ${shopGiftTitle(item)} · ${shopGiftPrice(item)}`])] },
        { name: 'planet', label: t('people.planet'), required: true, attributes: 'disabled',
          options: [choose, ...planets.map(site => [site.id, `${site.name} ${place(site)}`])] }
      ],
      wire(form) {
        const { entry, planet } = form.elements;
        const show = () => {
          const pack = chosen(form.elements)?.category === 'resource_pack';
          planet.closest('.field').hidden = !pack;
          planet.disabled = !pack;
          planet.value = '';
        };
        entry.addEventListener('change', show);
        show();
      },
      effect: ({ elements }) => {
        const item = chosen(elements);
        return item ? shopGiftSummary(item, destination(elements)) : '';
      },
      confirm: t('people.shop.request'),
      tone: '',
      body: ({ values }) => {
        const item = chosen(values);
        const site = destination(values);
        if (!item || (item.category === 'resource_pack' && !site)) throw new Error(t('people.gift.choose'));
        return { code: item.code, cosmetic: item.cosmetic, planetId: site?.id ?? null, expectedPrice: item.price };
      }
    });
  }
