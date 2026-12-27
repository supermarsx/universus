  // --- Shop -----------------------------------------------------------------------------

  const LEDGER_PAGE = 50;

  function purchaseNotice(shop) {
    return shop?.needsTwoFactor
      ? `<p class="panel callout">${escapeHtml(t('refusals.purchase_2fa_required'))} <a href="/account/2fa">${escapeHtml(t('page.account.2fa'))}</a></p>`
      : '';
  }

  async function loadShop(root) {
    const reload = () => loadShop(root);
    const wantedOrder = query().get('order');
    if (wantedOrder) return showOrder(root, wantedOrder);
    loading(root, t('gameplay.loading'));
    try {
      // Never kept, so always a wait: only their own tabs wait for them.
      const payments = Promise.all([captureApi('/api/payments/offer'), captureApi('/api/payments/orders')]);
      const [shop, gifts, ledger, home, me, preferences] = await Promise.all([
        api('/api/shop'), api('/api/shop/gifts'), api('/api/shop/dark-matter'), chosenPlanet(root), api('/api/users/me'), captureApi('/api/themes/current')
      ]);
      const later = (name) => `<div id="${name}" aria-busy="true"><p class="idle">${escapeHtml(t('gameplay.loading'))}</p></div>`;
      const waiting = gifts.filter((gift) => !gift.isOwn && gift.state === 'sent');
      const tabs = [['items', t('commerce.tab.items')], ['buy', t('commerce.tab.buy')], ['gifts', t('commerce.tab.gifts'), waiting.length], ['history', t('commerce.tab.history')]];
      const chosen = wantedTab(root, tabs);
      pageHead.fill({ facts: [['darkMatter', t('commerce.balance'), formatNumber(shop.balance)], ['clock', t('commerce.active'), formatNumber(shop.effects.length)]] });
      const context = { shop, home, me, reload, keys: root._shopKeys ||= orderKeys() };
      root.innerHTML = `${purchaseNotice(shop)}<section class="panel balance-head"><div><p class="field-hint">${escapeHtml(t('commerce.balance'))}</p><p class="big-number">${darkMatter(shop.balance)}</p></div>${shop.effects.length ? `<ul class="effect-list" aria-label="${escapeHtml(t('commerce.active'))}">${shop.effects.map((effect) => `<li>${shopArt(effect.item)}<span><strong>${escapeHtml(premiumName({ code: effect.item }))}</strong> ${unixOf(effect.startsAt) * 1000 > serverNow() ? `<small>${escapeHtml(t('commerce.starts'))} ${escapeHtml(shortOf(effect.startsAt))}</small>` : countdown(unixOf(effect.endsAt))}</span></li>`).join('')}</ul>` : `<p class="idle">${escapeHtml(t('commerce.none_active'))}</p>`}</section>
        ${tabStrip(t('page.shop'), tabs, chosen)}
        ${tabPanel('items', chosen, itemGroups(shop, home.planet, !root.dataset.shopDismissed && preferences.value?.showShopNotice !== false, !meta('staff-view')))}
        ${tabPanel('buy', chosen, later('pack-offer'))}
        ${tabPanel('gifts', chosen, giftCodePanel() + giftList(gifts))}
        ${tabPanel('history', chosen, `<section class="panel">${panelHead(t('commerce.orders'))}${later('order-list')}</section><section class="panel">${panelHead(t('commerce.ledger'))}${ledger.length ? `<ul class="plain-list" id="ledger">${ledger.map(ledgerRow).join('')}</ul>${olderButton(ledger, LEDGER_PAGE)}` : emptyState(t('commerce.ledger_empty'))}</section>`)}`;
      if (shop.needsTwoFactor) {
        $$('[data-item], [data-answer="accept"], [data-redeem-pack]', root).forEach(button => { button.disabled = true; });
      }
      const note = $('[data-shop-policy]', root);
      if (note) wireDismissibleNotice(note, 'showShopNotice', () => {
        root.dataset.shopDismissed = 'yes';
        note.remove();
        return $('[role="tab"][aria-selected="true"]', root);
      });
      keepTab(root);
      $('[data-redeem-pack]', root).addEventListener('click', () => redeemPack(reload));
      $$('[data-item]', root).forEach((button) => button.addEventListener('click', () => openPurchase(shop.items.find((item) => item.code === button.dataset.item), context)));
      wireDeeds(root, '[data-gift]', async ({ dataset }) => {
        const accept = dataset.answer === 'accept';
        await send(`/api/shop/gifts/${id(dataset.gift)}`, { accept });
        shell.refresh();
        return t(accept ? 'commerce.gift.accepted' : 'commerce.gift.declined');
      }, reload);
      wireOlder($('#panel-history', root), '[data-older]', () => $('#ledger', root), (before) => api(`/api/shop/dark-matter?before=${id(before)}`), ledgerRow, LEDGER_PAGE);
      startCountdowns(root, soon(reloadView));
      finish(root);
      const [packs, list] = [$('#pack-offer', root), $('#order-list', root)];
      const [offer, orders] = await payments;
      packs.innerHTML = offer.ok ? packList(offer.value) : `<section class="panel empty-page">${icon('shop')}<h2>${escapeHtml(t('commerce.buy.unavailable'))}</h2><p>${escapeHtml(offer.error)}</p></section>`;
      if (shop.needsTwoFactor) $$('[data-pack]', packs).forEach(button => { button.disabled = true; });
      list.innerHTML = orders.ok ? orderTable(orders.value) : `<p class="plan-hint is-error">${escapeHtml(orders.error)}</p>`;
      [packs, list].forEach((part) => part.setAttribute('aria-busy', 'false'));
      $$('[data-pack]', packs).forEach((button) => button.addEventListener('click', () => openCheckout(offer.value, offer.value.packs.find((pack) => pack.code === button.dataset.pack), button.hasAttribute('data-gift-pack'))));
    } catch (error) { failure(root, error, reload); }
  }

  // --- Things for Dark Matter ---

  const ITEM_SYMBOLS = {
    production: 'b-metal_mine', research: 'research', building: 'buildings', fleet_speed: 't-hyperspace_drive', protection: 'l-shield', ad_free: 'eye-off',
    commander: 'o-commander', admiral: 'o-admiral', engineer: 'o-engineer', geologist: 'o-geologist', technocrat: 'o-technocrat'
  };

  // Match GameplayOrderContext::building_seconds/research_seconds and
  // whole_seconds. A working speed bonus is not a percentage off the clock.
  function premiumExamples(item, planet) {
    const effects = item.effects || {};
    const pack = item.category === 'resource_pack';
    if (pack && !planet) return '';
    const samples = pack ? ['metal','crystal','deuterium'].map(key => [key, numeric(planet[key])])
      : [['building_queue', 3], ['fleet_slots', 5], ['ship_losses', 100], ['energy', 1000], ['defence', 1000]];
    const comparisons = samples.filter(([key]) => numeric(effects[key]) > 0).map(([key, base]) => {
      const amount = numeric(effects[key]);
      const added = pack || ['building_queue','fleet_slots'].includes(key) ? amount : Math.round(base * amount / 100) * (key === 'ship_losses' ? -1 : 1);
      const label = pack ? effectName(key) : t(`commerce.effect_line.${key}`, { amount, count: amount });
      return `<tr><th scope="row">${escapeHtml(label)}</th><td>${formatNumber(base)}</td><td>${formatNumber(base + added)}</td></tr>`;
    });
    if (comparisons.length) return `<table class="premium-examples"><caption>${escapeHtml(pack ? planet.name : t('commerce.examples.officer'))}</caption>
      <thead><tr><th scope="col">${escapeHtml(t('commerce.examples.resource'))}</th><th scope="col">${escapeHtml(t('commerce.examples.base'))}</th><th scope="col">${escapeHtml(t('commerce.examples.boosted'))}</th></tr></thead><tbody>${comparisons.join('')}</tbody></table>`;
    const speed = numeric(effects.building_time || effects.research_time);
    const duration = (seconds) => [[3600, 'shell.unit.hour'], [60, 'shell.unit.minute'], [1, 'shell.unit.second']]
      .map(([unit, key]) => Math.floor(seconds / unit) % 60 ? t(key, { n: Math.floor(seconds / unit) % 60 }) : '')
      .filter(Boolean).join(' ');
    const rows = [];
    if (speed > 0) {
      for (const before of [900, 3600, 28800]) {
        const after = Math.max(1, Math.ceil(before / (1 + speed / 100)));
        rows.push([duration(before), duration(after), duration(before - after) || t('shell.unit.second', { n: 0 })]);
      }
    } else {
      for (const [resource, base] of [['metal', 10000], ['crystal', 5000], ['deuterium', 2000]]) {
        const percent = numeric(effects[resource]);
        if (percent > 0) rows.push([resource, formatNumber(base), formatNumber(base * (1 + percent / 100)), '+' + formatNumber(base * percent / 100)]);
      }
    }
    if (!rows.length) return '';
    const columns = speed ? ['base', 'boosted', 'saved'] : ['resource', 'base', 'boosted', 'gain'];
    const cell = (value, index) => {
      if (index) return `<td>${escapeHtml(value)}</td>`;
      const label = speed ? escapeHtml(value) : `${icon(value)}<span class="sr-only">${escapeHtml(effectName(value))}</span>`;
      return `<th scope="row">${label}</th>`;
    };
    return `<table class="premium-examples"><caption>${escapeHtml(t(speed ? 'commerce.examples.time' : 'commerce.examples.production'))}</caption>
      <thead><tr>${columns.map((key) => `<th scope="col">${key === 'resource' ? `<span class="sr-only">${escapeHtml(t('commerce.examples.resource'))}</span>` : escapeHtml(t(`commerce.examples.${key}`))}</th>`).join('')}</tr></thead>
      <tbody>${rows.map((row) => `<tr>${row.map(cell).join('')}</tr>`).join('')}</tbody></table>`;
  }

  function itemCard(item, shop, planet) {
    const next = shop.resourcePacks.find((pack) => pack.item === item.code)?.availableAt;
    const isWaiting = isMoment(next) && unixOf(next) * 1000 > serverNow();
    const symbol = ITEM_SYMBOLS[item.group] || { booster: 'energy', officer: 'account', resource_pack: 'metal' }[item.category] || 'shop';
    const isPack = item.category === 'resource_pack';
    const duration = item.durationHours ? item.durationHours % 24 ? t('commerce.lasts_hours', { count: numeric(item.durationHours) }) : t('commerce.lasts_days', { count: item.durationHours / 24 }) : t('commerce.once_a_day');
    const about = named(`commerce.product.${isPack ? 'resource_pack' : item.group}`, item.description || '');
    const active = shop.effects?.some((effect) => effect.item === item.code && unixOf(effect.startsAt) * 1000 <= serverNow() && unixOf(effect.endsAt) * 1000 > serverNow());
    const benefits = isPack ? costList(item.effects) + premiumExamples(item, planet) : `<div class="effects premium-benefits">
      <ul>${effectLines(item.effects).map((line) => `<li>${escapeHtml(line)}</li>`).join('')}</ul>
      ${premiumExamples(item)}</div>`;
    return orderCard({
      symbol, portrait: shopArt(item.code, item.category), title: premiumName(item), key: item.code, thing: item.category === 'officer' ? symbol : '',
      about, badge: `<span class="premium-duration">${icon('clock')}${escapeHtml(duration)}</span>${active ? statusChip(t('commerce.active'), 'good') : ''}`,
      body: `${benefits}${saleNote({ regular: item.regularPrice ? darkMatterText(item.regularPrice) : '', endsAt: item.saleEndsAt, stockLeft: item.stockLeft })}<p class="item-price premium-price"><span>${escapeHtml(t('commerce.price'))}</span>${darkMatter(item.price)}</p>${isWaiting ? `<p class="order-reason">${icon('clock')}<span>${escapeHtml(t('commerce.again_in'))} ${countdown(unixOf(next))}</span></p>` : ''}`,
      action: `<button type="button" data-item="${escapeHtml(item.code)}"${isWaiting ? refusal(t('tooltips.shop_wait', { time: shortMoment(unixOf(next)) })) : ''} aria-label="${escapeHtml(t('commerce.get_named', { name: premiumName(item) }))}">${escapeHtml(t('commerce.get'))}</button>`
    });
  }
  function itemGroups(shop, planet, visible = true, writable = true) {
    const policy = `commerce.boosts.${shop.paidBoosts}`;
    const note = visible && texts[policy] ? `<aside class="forecast-notice" data-shop-policy role="note">${icon('info')}<p>${escapeHtml(t(policy))}</p>
      <div><button type="button" class="secondary compact-button" data-dismiss="once">${escapeHtml(t('commerce.once'))}</button>
      ${writable ? `<button type="button" class="link-button" data-dismiss="always">${escapeHtml(t('commerce.always'))}</button>` : ''}</div></aside>` : '';
    if (shop.paidBoosts === 'none') return note + `<p><a class="button secondary" href="/matrix-shop">${escapeHtml(t('page.matrix-shop'))}</a></p>`;
    const groups = [...new Set(shop.items.map((item) => item.category))];
    if (!groups.length) return note + `<section class="panel">${emptyState(t('commerce.no_items'))}</section>`;
    return note + groups.map((group) => `<section class="order-section"><h2>${escapeHtml(named(`commerce.category.${group}`, group))}</h2><ul class="order-grid">${shop.items.filter((item) => item.category === group).map((item) => itemCard(item, shop, planet)).join('')}</ul></section>`).join('');
  }

  /** For whom, at which price, with which code. Nothing is spent before the button. */
  function openPurchase(item, { shop, home, me, reload, keys }) {
    const isPack = item.category === 'resource_pack';
    const name = premiumName(item);
    let price = numeric(item.price);
    formDialog({
      title: t('commerce.purchase.title', { name }), submit: t('commerce.purchase.pay', { price: darkMatterText(price) }),
      fields: `<div class="shop-preview">${shopArt(item.code, item.category)}<div>${isPack ? costList(item.effects) : `<ul class="effects">${effectLines(item.effects).map((line) => `<li>${escapeHtml(line)}</li>`).join('')}</ul>`}</div></div><dl class="plan-facts"><div>${icon('shop')}<dt>${escapeHtml(t('commerce.price'))}</dt><dd data-price>${darkMatter(price)}</dd></div><div>${icon('darkMatter')}<dt>${escapeHtml(t('commerce.balance'))}</dt><dd>${darkMatter(shop.balance)}</dd></div></dl>
        ${isPack ? choiceHtml({ fieldId: 'pack-to', name: 'planet', label: t('commerce.purchase.colony'), value: home.planet.id, options: home.planets.map((planet) => [planet.id, `${planet.name} ${place(planet)}`]) })
          : fieldHtml({ fieldId: 'gift-to', name: 'giftTo', label: t('commerce.gift.to'), required: false, max: 50, hint: t('commerce.gift.hint'), more: 'autocomplete="off" autocapitalize="off" spellcheck="false"' })}
        ${isPack ? `<div data-pack-result>${premiumExamples(item, home.planet)}</div>` : ''}
        <div class="rename-form">${fieldHtml({ fieldId: 'item-code', name: 'code', label: t('commerce.code.label'), required: false, max: 50, more: 'autocomplete="off" autocapitalize="characters" spellcheck="false"' })}<button type="button" class="secondary" data-try>${escapeHtml(t('commerce.code.try'))}</button></div>`,
      opened: (form) => {
        if (isPack) form.elements.planet.addEventListener('change', () => {
          $('[data-pack-result]', form).innerHTML = premiumExamples(item, home.planets.find(p => String(p.id) === form.elements.planet.value));
        });
        $('[data-try]', form).addEventListener('click', (event) => withButtonLock(event.currentTarget, async () => {
          const code = form.elements.code.value.trim();
          feedback(form, '');
          try {
            const found = code ? codePrice(await send('/api/shop-enhanced/promotions/validate', { promoCode: code }), item.code) : numeric(item.price);
            if (found === null) throw new Error(t('commerce.error.code_not_applicable'));
            price = found;
            $('[data-price]', form).innerHTML = `${price < item.price ? `<s>${formatNumber(item.price)}</s> ` : ''}${darkMatter(price)}`;
            $('[type="submit"]', form).textContent = t('commerce.purchase.pay', { price: darkMatterText(price) });
            if (code) feedback(form, t('commerce.code.works'));
          } catch (error) { feedback(form, reasonOf(error), true); }
        }));
        form.elements.code.addEventListener('input', () => {
          price = numeric(item.price);
          $('[data-price]', form).innerHTML = darkMatter(price);
          $('[type="submit"]', form).textContent = t('commerce.purchase.pay', { price: darkMatterText(price) });
        });
      },
      task: async (fields) => {
        const giftTo = fields.giftTo?.value.trim();
        const code = fields.code.value.trim();
        if (giftTo && giftTo === me.username) throw new Error(t('commerce.error.not_as_a_gift'));
        const answer = await send('/api/shop/purchases', keys.sign({
          item: item.code, price, ...(isPack ? { planetId: numeric(fields.planet.value) } : {}), ...(giftTo ? { giftTo } : {}), ...(code ? { promoCode: code } : {})
        }));
        keys.done();
        shell.refresh();
        reload();
        return answer.giftId ? t('commerce.gift.sent', { item: name, name: giftTo }) : t('commerce.purchase.done', { name });
      }
    });
  }

  /** The price of one thing with a code, or null if the code does not count for it. */
  function codePrice(answer, code, currency = null) {
    const found = answer.prices.find((price) => price.code === code && (currency === null || price.currency === currency));
    return found ? numeric(found.price) : null;
  }

  function giftCodePanel() {
    return `<section class="panel"><h2>${escapeHtml(t('commerce.pack_gift.title'))}</h2><p>${escapeHtml(t('commerce.pack_gift.redeem_hint'))}</p><div class="button-row"><button type="button" data-redeem-pack>${escapeHtml(t('commerce.pack_gift.redeem'))}</button><a href="/shop?tab=buy">${escapeHtml(t('commerce.pack_gift.send'))}</a></div></section>`;
  }

  function redeemPack(reload) {
    formDialog({
      opened: (form) => {
        const erase = () => { form.elements.giftToken.value = ''; window.removeEventListener('pagehide', erase); };
        form.closest('dialog').addEventListener('close', erase, { once: true });
        window.addEventListener('pagehide', erase, { once: true });
      },
      title: t('commerce.pack_gift.redeem'), submit: t('commerce.pack_gift.redeem'),
      fields: fieldHtml({
        fieldId: 'redeem-pack', name: 'giftToken', label: t('commerce.pack_gift.code'),
        hint: t('commerce.pack_gift.redeem_hint'), max: 128,
        more: 'autocomplete="off" autocapitalize="off" spellcheck="false" dir="ltr"'
      }),
      task: async ({ giftToken }) => {
        const code = giftToken.value.trim();
        if (!/^[0-9a-f]{48}$/i.test(code)) throw new Error(t('commerce.error.gift_code_invalid'));
        const result = await send('/api/payments/gifts/redeem', { code });
        giftToken.value = '';
        shell.refresh();
        reload();
        return t('commerce.order_about.paid', { amount: darkMatterText(result.darkMatter) });
      }
    });
  }

  function giftList(gifts) {
    const row = (gift) => `<li><span class="shop-line">${shopArt(gift.item.code, gift.item.category || 'gift')}<span><strong>${escapeHtml(premiumName(gift.item))}</strong><small>${escapeHtml(gift.isOwn ? t('commerce.gift.you_to') : t('commerce.gift.from'))} ${playerName(gift.isOwn ? gift.to : gift.from)} · ${momentOf(gift.createdAt)}${gift.state === 'sent' ? ` · ${escapeHtml(t('social.alliance.until'))} ${momentOf(gift.expiresAt)}` : ''}</small></span></span>${!gift.isOwn && gift.state === 'sent' ? `<span class="button-row"><button type="button" class="compact-button" data-gift="${escapeHtml(gift.id)}" data-answer="accept">${escapeHtml(t('social.accept'))}</button><button type="button" class="secondary compact-button" data-gift="${escapeHtml(gift.id)}" data-answer="decline">${escapeHtml(t('social.decline'))}</button></span>` : statusChip(named(`commerce.gift.state_${gift.state}`, gift.state), gift.state === 'accepted' ? 'good' : '')}</li>`;
    return `<section class="panel">${panelHead(t('commerce.tab.gifts'))}<p>${escapeHtml(t('commerce.gift.about'))}</p>${gifts.length ? `<ul class="plain-list">${gifts.map(row).join('')}</ul>` : emptyState(t('commerce.gift.none'))}</section>`;
  }

  const ledgerRow = (entry) => `<li><span><strong>${escapeHtml(named(`commerce.ledger_kind.${entry.kind}`, entry.kind))}</strong><small>${escapeHtml(t(`commerce.origin.${entry.origin}`))} · ${momentOf(entry.createdAt)}</small></span><span class="ledger-amount"><strong class="${entry.amount < 0 ? 'negative' : 'positive'}">${escapeHtml(signed(entry.amount))}</strong><small>${escapeHtml(t('commerce.balance_after', { amount: numeric(entry.balanceAfter) }))}</small></span></li>`;

