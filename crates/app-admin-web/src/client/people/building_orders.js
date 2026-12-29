  // Staff choose only the next level. The transaction verifies it and
  // calculates price, duration and availability from current game state.
  function orderSite(row, { planetId, moonId }) {
    const planet = row.planets.find((p) => p.id === planetId);
    const moon = moonId && row.moons.find((m) => m.id === moonId);
    const parent = planet ? siteName(planet, false) : nothing;
    return `${icon('planet')} ${parent}${moon ? `<span class="row-note">${icon('moons')} ${siteName(moon, true)}</span>` : ''}`;
  }

  function queueBuilding(row, site, kind) {
    const moon = kind === 'moon';
    const where = moon ? { moonId: site.id, planetId: site.planet_id } : { planetId: site.id };
    const pending = row.orders.filter((item) => item.kind === 'building' && !item.isDemolition &&
      (moon ? item.moonId === site.id : !item.moonId && item.planetId === site.id));
    const level = (key) => 1 + Math.max(numeric(site[key]), ...pending.filter((item) => item.item === key).map((item) => numeric(item.targetLevel)));
    const offered = BUILDINGS.filter((key) => key in site);
    return change(`/api/admin/users/${row.id}/buildings/queue`, {
      title: t('people.order.add'),
      target: `${player(row.id, row.username)} &middot; ${orderSite(row, where)}`,
      fields: [{ name: 'building', label: t('people.building'), required: true,
        options: [['', t('people.building.choose')], ...offered.map((key) => [key, `${pretty(key)} → ${level(key)}`])] }],
      effect: t('people.order.charge'),
      confirm: t('people.order.add'),
      body: ({ values }) => ({ [`${kind}Id`]: site.id, building: values.building.value, level: level(values.building.value) })
    });
  }

  const orderName = (item) => `${pretty(item.item)}${item.targetLevel != null ? ` · ${t('people.building.level')} ${formatNumber(item.targetLevel)}` : ''}`;
  const orderType = (item) => item.isDemolition ? t('configuration.settings.demolition')
    : item.kind === 'building' ? t('people.building') : item.kind === 'research' ? t('people.research') : pretty('shipyard');

  function cancelBuilding(row, item) {
    return change(`/api/admin/users/${row.id}/buildings/cancel`, {
      title: t('people.order.cancel'),
      target: `${player(row.id, row.username)} &middot; ${orderSite(row, item)}<br>${escapeHtml(orderType(item))} &middot; ${escapeHtml(orderName(item))}`,
      effect: t('people.order.refund'),
      confirm: t('people.order.cancel'),
      body: () => ({ orderId: item.orderId, ...(item.moonId ? { moonId: item.moonId } : { planetId: item.planetId }) })
    });
  }

  function playerOrders(row, own) {
    const manage = !own && can('game:resources');
    const add = (site, moon) => button('queue-building', `${t('people.order.add')} · ${site.name} ${moon ? t('people.moon') : place(site)}`, { id: site.id, value: moon ? 'moon' : 'planet' });
    const controls = manage ? `<details><summary>${say('people.order.add')}</summary><div class="button-row">${row.planets.map((site) => add(site, false)).join('')}${row.moons.map((site) => add(site, true)).join('')}</div></details>` : '';
    return controls + dataTable({
      caption: t('people.orders'), rows: row.orders, empty: t('people.orders.none'), columns: [
        { label: t('people.item'), html: (item) => {
          const key = item.item.replace(/^armor_/, 'armour_');
          const known = item.kind === 'building' ? BUILDINGS.includes(key)
            : item.kind === 'research' ? row.researchOptions?.includes(item.item)
            : item.kind === 'shipyard' && (SHIPS.includes(key) || DEFENCES.includes(key));
          const image = known && /^[a-z_]+$/.test(key)
            ? `<img width="44" height="44" alt="" loading="lazy" src="${escapeHtml(apiPrefix)}/assets/${key}-128.webp">` : '';
          return `<span class="order-item">${image}<span><strong>${escapeHtml(orderName(item))}</strong><span class="row-note">${escapeHtml(orderType(item))} #${numeric(item.orderId)}</span></span></span>`;
        } },
        { label: t('people.colonies'), html: (item) => orderSite(row, item) },
        { label: t('people.state'), html: (item) => statusChip(named('people.order', item.status), item.status === 'paused' ? 'warning' : 'info') },
        { label: t('people.ends'), html: (item) => ['waiting', 'paused'].includes(item.status)
          ? escapeHtml(formatDuration(item.durationSeconds))
          : `${time(item.endsAtUnix)}<span class="row-note">${say('people.order.start')} ${time(item.startsAtUnix)}</span>` },
        ...(manage ? [{ label: t('people.action'), html: (item) => item.kind === 'building' && ['queued', 'waiting'].includes(item.status)
          ? button('cancel-building', t('people.order.cancel'), { id: item.orderId, about: orderName(item) }) : nothing }] : [])
      ]
    });
  }
