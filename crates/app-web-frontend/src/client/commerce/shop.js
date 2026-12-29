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
      const packOffer = captureApi('/api/payments/offer');
      const payments = Promise.all([packOffer, captureApi('/api/payments/orders')]);
      const [shop, gifts, ledger, home, me, preferences] = await Promise.all([
        api('/api/shop'), api('/api/shop/gifts'), api('/api/shop/dark-matter'), chosenPlanet(root), api('/api/users/me'), captureApi('/api/themes/current')
      ]);
      const later = (name) => `<div id="${name}" aria-busy="true"><p class="idle">${escapeHtml(t('gameplay.loading'))}</p></div>`;
      const waiting = gifts.filter((gift) => !gift.isOwn && gift.state === 'sent');
      const tabs = [['items', t('commerce.tab.items')], ['buy', t('commerce.tab.buy')], ['gifts', t('commerce.tab.gifts'), waiting.length], ['history', t('commerce.tab.history')]];
      const chosen = wantedTab(root, tabs);
      pageHead.fill({ facts: [['darkMatter', t('commerce.balance'), formatNumber(shop.balance)], ['clock', t('commerce.active'), formatNumber(shop.effects.length)]] });
      const context = { shop, home, me, reload, packOffer, keys: root._shopKeys ||= orderKeys() };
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
      $('[data-redeem-pack]', root).addEventListener('click', () => redeemPack(reload, shop.codePolicy));
      $$('[data-item]', root).forEach((button) => button.addEventListener('click', () => openPurchase(shop.items.find((item) => item.code === button.dataset.item), context)));
      $$('[data-custom-item]', root).forEach(button => button.addEventListener('click', () =>
        openCustomPurchase(shop.items.find(item => item.code === button.dataset.customItem), context)));
      resumeShopItem(root, 'data-item');
      wireDeeds(root, '[data-gift]', async ({ dataset }) => {
        const accept = dataset.answer === 'accept';
        await send(`/api/shop/gifts/${id(dataset.gift)}`, { accept });
        shell.refresh();
        return t(accept ? 'commerce.gift.accepted' : 'commerce.gift.declined');
      }, reload);
      wireOlder($('#panel-history', root), '[data-older]', () => $('#ledger', root), (before) => api(`/api/shop/dark-matter?before=${id(before)}`), ledgerRow, LEDGER_PAGE);
      startCountdowns(root, soon(reloadView));
      finish(root);
      void loadShopExamples(root, shop, home);
      const [packs, list] = [$('#pack-offer', root), $('#order-list', root)];
      const [offer, orders] = await payments;
      packs.innerHTML = offer.ok ? packList(offer.value) : `<section class="panel empty-page">${icon('shop')}<h2>${escapeHtml(t('commerce.buy.unavailable'))}</h2><p>${escapeHtml(offer.error)}</p></section>`;
      if (offer.ok && offer.value.providers.length && offer.value.currencyInherited != null) {
        const codes = [...new Set(offer.value.packs.flatMap(pack => pack.prices.map(price => price.currency)))];
        if (codes.length > 1) {
          const selected = offer.value.currencyInherited ? '' : offer.value.preferredCurrency;
          packs.insertAdjacentHTML('afterbegin', choiceHtml({ fieldId: 'pack-currency', name: 'preference',
            label: t('commerce.fund.currency'), value: selected, required: false, empty: t('commerce.fund.auto'),
            options: codes.map(code => [code, code]) }));
          const picker = $('#pack-currency', packs);
          const initial = offer.value.currencyInherited ? offer.value.preferredCurrency : null;
          let last = picker.value;
          picker.addEventListener('change', async () => {
            picker.disabled = true;
            try {
              await api('/api/funding/currency', { method: 'PUT', body: jsonBody({ currency: picker.value || null }) });
              last = picker.value;
              offer.value.preferredCurrency = last || initial;
              offer.value.currencyInherited = !last;
              notify({ id: 'currency', tone: 'good', text: t('account.saved') });
            } catch (error) {
              picker.value = last;
              tellRefusal(error, 'currency');
            } finally { picker.disabled = false; }
          });
        }
      }
      if (shop.needsTwoFactor) $$('[data-pack]', packs).forEach(button => { button.disabled = true; });
      list.innerHTML = orders.ok ? orderTable(orders.value) : `<p class="plan-hint is-error">${escapeHtml(orders.error)}</p>`;
      [packs, list].forEach((part) => part.setAttribute('aria-busy', 'false'));
      $$('[data-pack]', packs).forEach((button) => button.addEventListener('click', () => openCheckout(offer.value, offer.value.packs.find((pack) => pack.code === button.dataset.pack), button.hasAttribute('data-gift-pack'))));
    } catch (error) {
      // Order receipts stay accessible when the gameplay catalogue is locked.
      if (error.code !== 'subscription_required') return failure(root, error, reload);
      const orders = await captureApi('/api/payments/orders', { fresh: true });
      if (!root.isConnected) return;
      root.innerHTML = `<section class="panel"><p>${escapeHtml(t('commerce.fund.required'))} <a href="/funding">${escapeHtml(t('page.funding'))}</a></p>
        ${panelHead(t('commerce.orders'))}${orders.ok ? orderTable(orders.value) : `<p>${escapeHtml(orders.error)}</p>`}
        <a href="/support">${escapeHtml(t('page.support'))}</a></section>`;
      finish(root);
    }
  }

  // --- Things for Dark Matter ---

  const ITEM_SYMBOLS = {
    production: 'b-metal_mine', research: 'research', building: 'buildings', fleet_speed: 't-hyperspace_drive', protection: 'l-shield', ad_free: 'eye-off',
    commander: 'o-commander', admiral: 'o-admiral', engineer: 'o-engineer', geologist: 'o-geologist', technocrat: 'o-technocrat'
  };

  // One shared set of read-only quotes per shop view. The catalog and checkout
  // remain usable while the extra quotes load or if an endpoint is unavailable.
  async function loadShopExamples(root, shop, home) {
    const { planet, planets } = home;
    const hosts = $$('[data-shop-example]', root);
    if (!hosts.length) return;
    const has = key => shop.items.some(item => item.effects?.[key] > 0);
    const read = async (needed, path) => {
      if (!needed) return [];
      const result = await captureApi(path);
      return result.ok && Array.isArray(result.value) ? result.value : [];
    };
    const pid = id(planet.id);
    const [units, levels, buildings, research] = await Promise.all([
      read(has('defence') || has('fleet_speed'), `/api/shipyard/${pid}/build-options?locked=true`),
      read(has('fleet_slots'), '/api/research'),
      read(has('building_queue') || has('building_time'), `/api/planets/${pid}/buildings`),
      read(has('research_time'), '/api/research/costs')
    ]);
    if (!hosts[0].isConnected) return;
    shop.preview = { units, levels, buildings, research, planets };
    for (const host of hosts) {
      const item = shop.items.find(item => item.code === host.dataset.shopExample);
      if (!item) continue;
      host.innerHTML = premiumExamples(item, planet, shop);
      for (const copy of $$('dialog.shop-details [data-shop-example]')) {
        if (copy.dataset.shopExample === item.code) copy.innerHTML = host.innerHTML;
      }
    }
  }

  // Premium effects use the strongest value per group. Renewals extend time.
  function shopBonus(item, effects, key) {
    const groups = new Map();
    for (const active of effects) {
      const group = active.group || active.item;
      groups.set(group, Math.max(groups.get(group) || 0, numeric(active.effects?.[key])));
    }
    const before = [...groups.values()].reduce((sum, n) => sum + n, 0);
    const extra = Math.max(0, numeric(item.effects[key]) - (groups.get(item.group || item.code) || 0));
    return { before, after: before + extra, extra, ratio: 1 + extra / (100 + before) };
  }

  function colonyExamples(item, planet, shop) {
    const { units, levels, buildings, research, planets } = shop.preview;
    const e = item.effects;
    const active = (shop.effects || []).filter(effect => unixOf(effect.startsAt) * 1000 <= serverNow() && unixOf(effect.endsAt) * 1000 > serverNow());
    const bonus = key => shopBonus(item, active, key);
    const text = key => t(`commerce.preview.${key}`);
    const rows = [];
    const amounts = (label, before, after, sample = false) => rows.push([label, formatNumber(before), formatNumber(after), sample]);
    const resources = planet.resources || {};
    const materials = ['metal', 'crystal', 'deuterium'];
    let title = planet.name;
    let note = '';
    if (e.energy || e.defence) {
      const supply = numeric(resources.energy?.supply);
      if (e.energy) {
        const base = resources.energy?.supply == null ? 1000 : supply;
        const after = Math.floor(base * bonus('energy').ratio + 1e-8);
        amounts(t('gameplay.levels.energySupply'), base, after, resources.energy?.supply == null);
        if (resources.energy?.net != null) {
          const net = numeric(resources.energy.net);
          amounts(text('balance'), net, net + after - base);
        }
      }
      if (e.defence) {
        const stats = new Map(units.map(unit => [ruleKey(unit.shipType), unit.stats]));
        const owned = presentUnits(planet.defences).filter(([key]) => stats.has(key));
        const team = owned.length ? owned : [['rocket_launcher', 1]];
        const count = team.reduce((sum, [, n]) => sum + n, 0);
        const ratio = bonus('defence').ratio;
        for (const [field, key] of [['attack','attack'], ['shield','shield'], ['hull','hp']]) {
          const base = team.reduce((sum, [type, n]) => sum + n * numeric(stats.get(type)?.[field]), 0);
          if (base > 0) amounts(t('gameplay.spec.' + key), base, Math.floor(base * ratio + 1e-8), !owned.length);
        }
        note = owned.length ? t('commerce.preview.defences', { count: formatNumber(count) })
          : stats.has('rocket_launcher') ? text('launcher') : '';
      }
    } else if (e.fleet_slots || e.ship_losses) {
      if (e.fleet_slots) {
        const tech = levels.find(row => ruleKey(row.techId) === 'computer_technology');
        const slots = bonus('fleet_slots');
        const base = tech ? 1 + numeric(tech.level) : 5;
        amounts(text('slots'), base + slots.before, base + slots.after, !tech);
      }
      if (e.ship_losses) {
        const ships = presentUnits(planet.ships).filter(([key]) => FLYING.includes(key));
        const count = ships.reduce((total, [, n]) => total + n, 0);
        // Illustrate a severe battle while ensuring one mobile survivor.
        const losses = count > 1 ? ships.map(([, n], i) => n - (i === 0 ? 1 : 0)) : [100];
        const lost = percent => losses.reduce((sum, n) => sum + n - Math.floor(n * Math.min(10000, Math.round(percent * 100)) / 10000), 0);
        const rate = bonus('ship_losses');
        amounts(text('losses'), lost(rate.before), lost(rate.after), count <= 1);
        note = count > 1 ? t('commerce.preview.survivor', { count: formatNumber(count) }) : text('sampleLoss');
      }
    } else if (e.protection) {
      const rate = bonus('protection');
      const known = Number.isFinite(resources.raidPercent);
      const share = Math.round((known ? resources.raidPercent : 50) * 100);
      const safe = (amount, pct) => amount - Math.floor(amount * Math.floor(share / (1 + pct / 100)) / 10000);
      const stocked = materials.some(key => numeric(planet[key]) > 0);
      for (const key of materials) {
        const amount = stocked ? Math.max(0, Math.floor(numeric(planet[key]))) : 10000;
        amounts(effectName(key), safe(amount, rate.before), safe(amount, rate.after), !known || !stocked);
      }
      note = text('safe');
    } else if (e.fleet_speed) {
      const held = new Map(presentUnits(planet.ships));
      const mobile = units.filter(unit => unit.stats?.speed > 0 && held.has(ruleKey(unit.shipType)))
        .sort((a,b) => a.stats.speed - b.stats.speed);
      const slowest = mobile[0] || units.find(unit => ruleKey(unit.shipType) === 'light_fighter');
      const speed = slowest?.stats?.speed || 12500;
      const travel = shop.travel;
      const rate = bonus('fleet_speed');
      // game-fleet movement: adjacent system, full throttle, no hold.
      const duration = percent => {
        const milli = Math.floor((travel?.fleetSpeedMilli || 1000) * (1 + percent / 100));
        return formatDuration(Math.max(1, Math.round((10 + 3500 * Math.sqrt(27950 / speed)) * 1000 / ((travel?.universeSpeed || 1) * milli))));
      };
      rows.push([unitName(slowest?.shipType || 'light_fighter'), duration(rate.before), duration(rate.after), !mobile.length || !travel]);
      note = text('flight');
    } else if (e.building_queue) {
      const current = buildings.find(b => b.queueLimit > 0)?.queueLimit;
      const base = current || 3 + bonus('building_queue').before;
      amounts(text('queue'), base, base + bonus('building_queue').extra, !current);
    } else if (e.building_time || e.research_time) {
      const build = !!e.building_time;
      const rate = bonus(build ? 'building_time' : 'research_time');
      const options = (build ? buildings : research).map(row => ({
        row, seconds: numeric(build ? row.quote?.timeSeconds : row.timeSeconds)
      })).filter(job => job.seconds > 0).sort((a,b) => b.seconds - a.seconds).slice(0, 3);
      if (!build && options.length) title = planets.find(p => String(p.id) === String(options[0].row.planetId))?.name || t('page.research');
      for (const {row, seconds} of options) {
        const name = build ? buildingName(row.buildingType) : techName(row.techId);
        rows.push([name + ' · ' + formatNumber(row.nextLevel), formatDuration(seconds), formatDuration(Math.ceil(seconds / rate.ratio))]);
      }
      if (!options.length) {
        for (const seconds of [900, 3600, 28800]) {
          rows.push([t('gameplay.duration'), formatDuration(seconds), formatDuration(Math.ceil(seconds / rate.ratio)), true]);
        }
      }
      note = text('next');
    } else if (materials.some(key => e[key] > 0)) {
      const parts = resources.productionBreakdown || {};
      for (const key of materials.filter(key => e[key] > 0)) {
        const current = resources.forecast?.perHour?.[key] ?? resources.productionPerHour?.[key];
        if (!Number.isFinite(current)) continue;
        const fixed = key === 'deuterium' ? -numeric(parts.fusionFuelPerHour) : numeric(parts[key === 'metal' ? 'baseMetalPerHour' : 'baseCrystalPerHour']);
        const output = Math.max(0, current - fixed);
        amounts(effectName(key), Math.floor(current), Math.floor(current + output * (bonus(key).ratio - 1) + 1e-8));
      }
      note = text('hour');
    }
    if (!rows.length) return '';
    const examples = rows.filter(row => row[3]).length;
    const mixed = examples > 0 && examples < rows.length;
    const caption = examples === rows.length ? text('sample') : text('estimate');
    const context = [mixed && `* ${text('sample')}`, note, Object.keys(e).every(key => !bonus(key).extra) && text('renew')].filter(Boolean).join(' ');
    const head = ['metric', 'now', 'after'].map(key => `<th scope="col">${escapeHtml(text(key))}</th>`).join('');
    return `<table class="premium-examples premium-comparison"><caption>${escapeHtml(title)} · ${escapeHtml(caption)}</caption>
      <thead><tr>${head}</tr></thead><tbody>${rows.map(([name, before, after, sample]) =>
        `<tr><th scope="row">${escapeHtml(name)}${mixed && sample ? ' *' : ''}</th><td>${escapeHtml(before)}</td><td>${escapeHtml(after)}</td></tr>`).join('')}</tbody></table>
      ${context ? `<small class="premium-context">${escapeHtml(context)}</small>` : ''}`;
  }

  // Match GameplayOrderContext::building_seconds/research_seconds and
  // whole_seconds. A working speed bonus is not a percentage off the clock.
  function premiumExamples(item, planet, shop) {
    if (shop?.preview && item.effects && item.category !== 'resource_pack') {
      const actual = colonyExamples(item, planet, shop);
      if (actual) return actual;
    }
    const effects = item.effects || {};
    const pack = item.category === 'resource_pack';
    if (pack && !planet) return '';
    const samples = pack ? ['metal','crystal','deuterium'].map(key => [key, numeric(planet[key])])
      : [['building_queue', 3], ['fleet_slots', 5], ['ship_losses', 100], ['energy', 1000], ['defence', 1000], ['fleet_speed', 10000]];
    const comparisons = samples.filter(([key]) => numeric(effects[key]) > 0).map(([key, base]) => {
      const amount = numeric(effects[key]);
      const added = pack || ['building_queue','fleet_slots'].includes(key) ? amount : Math.round(base * amount / 100) * (key === 'ship_losses' ? -1 : 1);
      const label = pack || key === 'fleet_speed' ? effectName(key) : t(`commerce.effect_line.${key}`, { amount, count: amount });
      return `<tr><th scope="row">${pack ? icon(key) : ''}${escapeHtml(label)}</th><td>${formatNumber(base)}</td><td>${formatNumber(base + added)}</td></tr>`;
    });
    if (comparisons.length) return `<table class="premium-examples premium-comparison"><caption>${escapeHtml(pack ? planet.name : t('commerce.examples.officer'))}</caption>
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
    return `<table class="premium-examples${speed ? '' : ' premium-production'}"><caption>${escapeHtml(t(speed ? 'commerce.examples.time' : 'commerce.examples.production'))}</caption>
      <thead><tr>${columns.map((key) => `<th scope="col">${key === 'resource' ? `<span class="sr-only">${escapeHtml(t('commerce.examples.resource'))}</span>` : escapeHtml(t(`commerce.examples.${key}`))}</th>`).join('')}</tr></thead>
      <tbody>${rows.map((row) => `<tr>${row.map(cell).join('')}</tr>`).join('')}</tbody></table>`;
  }

  function flexShopButton(item, shop, waiting) {
    const rules = shop.flexShop;
    if (!rules || waiting || shop.needsTwoFactor || item.stockLeft === 0) return '';
    const pack = item.category === 'resource_pack';
    if (!(pack ? rules.packs && item.code === 'pack-starter' :
      item.category === 'officer' ? rules.officers : item.category === 'booster' && rules.boosters)) return '';
    const outside = pack && (shop.balance < rules.packMin || shop.balance > rules.packMax);
    const label = t(pack ? 'commerce.flex.pack' : 'commerce.flex.term');
    return `<button type="button" class="secondary" data-custom-item="${escapeHtml(item.code)}" aria-label="${escapeHtml(label + ' · ' + premiumName(item))}"${outside ? ' disabled' : ''}>${escapeHtml(label)}</button>${outside ? `<small>${escapeHtml(flexPackRange(rules))}</small>` : ''}`;
  }

  const flexPackRange = rules => t('commerce.flex.range', {
    min: darkMatterText(rules.packMin), max: darkMatterText(rules.packMax)
  });

  // Keep the reviewed server quote only while its destination or duration is unchanged.
  function openCustomPurchase(item, {shop, home, reload, keys}) {
    const pack = item.category === 'resource_pack';
    const rules = shop.flexShop;
    const name = pack ? t('commerce.flex.pack') : premiumName(item);
    const review = t('commerce.flex.review');
    const days = [rules.minDays, 7, 14, 30, rules.maxDays].filter((n,i,a) => n >= rules.minDays && n <= rules.maxDays && a.indexOf(n) === i);
    const picker = pack ? choiceHtml({fieldId:'custom-planet', name:'planet', label:t('commerce.purchase.colony'), value:home.planet.id,
      options: home.planets.map(planet=>[planet.id, planet.name + ' ' + place(planet)])})
      : fieldHtml({fieldId:'custom-days', name:'days', kind:'number', label:t('commerce.flex.days'), value:rules.minDays,
        more:`min="${rules.minDays}" max="${rules.maxDays}" step="1" inputmode="numeric"`}) +
        `<div class="button-row">${days.map(n=>`<button type="button" class="secondary compact-button" data-days="${n}" aria-label="${escapeHtml(t('commerce.lasts_days',{count:n}))}">${formatNumber(n)}</button>`).join('')}</div>`;
    const terms = pack ? flexPackRange(rules) + ' ' + t('commerce.flex.pack_rate',{min:rules.packPremium,max:2*rules.packPremium})
      : t('commerce.flex.term_rate',{min:rules.minDays,max:rules.maxDays,rate:rules.shortPremium});
    let reviewed = null;
    const invalidate = form => {
      reviewed = null;
      $('[data-flex-quote]',form).replaceChildren();
      $('[type="submit"]',form).textContent = review;
      feedback(form,'');
    };
    formDialog({
      title:name, submit:review,
      fields:`<div class="shop-preview">${shopArt(item.code,item.category)}<div>${escapeHtml(t('commerce.balance'))} ${darkMatterNamed(shop.balance)}<p class="field-hint">${escapeHtml(terms)}</p></div></div>
        <div class="flex-shop">${picker}<small>${escapeHtml(t('commerce.flex.conditions'))}</small>
        <div data-flex-quote role="status"></div></div>`,
      opened(form) {
        const input = form.elements[pack ? 'planet' : 'days'];
        input.addEventListener(pack ? 'change' : 'input',()=>invalidate(form));
        $$('[data-days]',form).forEach(button=>button.addEventListener('click',()=>{
          input.value = button.dataset.days;
          invalidate(form);
        }));
      },
      task:async(fields,form)=>{
        const request = {item:item.code, ...(pack ? {planetId:Number(fields.planet.value)} : {days:Number(fields.days.value)})};
        const controls = $$('input,select,[data-days]',form);
        const accepted = fields.confirmPrice?.checked;
        controls.forEach(control=>{control.disabled=true;});
        try {
          if (!reviewed) {
            const quote = await send('/api/shop/quote',request);
            if (!form.isConnected) return false;
            const {price,balance,quoteId,premiumPercent} = quote;
            if (quote.item !== request.item || !quoteId || !Number.isSafeInteger(price) || price <= 0 ||
                !Number.isSafeInteger(balance) || !Number.isFinite(premiumPercent) ||
                (pack ? !quote.resources || price !== balance || quote.planetId !== request.planetId : quote.days !== request.days))
              throw new Error(t('commerce.error.price_changed'));
            const enough = balance >= price;
            const planet = pack && home.planets.find(p=>Number(p.id)===quote.planetId);
            const summary = pack ? costList(quote.resources) + premiumExamples({...item,effects:quote.resources},planet)
              : `<strong>${escapeHtml(t('commerce.lasts_days',{count:quote.days}))}</strong>`;
            $('[data-flex-quote]',form).innerHTML = `${summary}
              <small>${escapeHtml(t('commerce.flex.premium',{rate:premiumPercent.toLocaleString(language)}))}</small>
              <p class="premium-price"><span>${escapeHtml(t('commerce.price'))}</span>${darkMatterNamed(price)}</p>
              ${enough ? `<p>${escapeHtml(t('commerce.flex.left',{amount:darkMatterText(balance-price)}))}</p>
              <div class="field"><label class="flex-confirm"><input type="checkbox" id="flex-confirm" name="confirmPrice" required aria-describedby="flex-confirm-error">
                ${escapeHtml(t('commerce.flex.confirm',{amount:darkMatterText(price)}))}</label><p class="field-error" id="flex-confirm-error" hidden></p></div>`
                : `<p class="order-reason">${escapeHtml(t('commerce.topup.short',{amount:darkMatterText(price-balance)}))}</p>`}`;
            if (enough) {
              reviewed = {...request,price,quoteId};
              $('[type="submit"]',form).textContent = t('commerce.purchase.pay',{price:darkMatterText(price)});
              fields.confirmPrice.focus();
            }
            return false;
          }
          if (!accepted || reviewed.days !== request.days || reviewed.planetId !== request.planetId) {
            invalidate(form);
            return false;
          }
          await send('/api/shop/custom-purchases',keys.sign(reviewed));
          keys.done();
          shell.refresh();
          reload();
          return t('commerce.purchase.done',{name});
        } catch(error) {
          if (error.code) invalidate(form);
          throw error;
        } finally {
          controls.forEach(control=>{control.disabled=false;});
        }
      }
    });
  }

  function itemCard(item, shop, planet) {
    const next = shop.resourcePacks.find((pack) => pack.item === item.code)?.availableAt;
    const isWaiting = isMoment(next) && unixOf(next) * 1000 > serverNow();
    const symbol = ITEM_SYMBOLS[item.group] || { booster: 'energy', officer: 'account', resource_pack: 'metal' }[item.category] || 'shop';
    const isPack = item.category === 'resource_pack';
    const duration = item.durationHours ? item.durationHours % 24 ? t('commerce.lasts_hours', { count: numeric(item.durationHours) }) : t('commerce.lasts_days', { count: item.durationHours / 24 }) : t('commerce.once_a_day');
    const about = named(`commerce.product.${isPack ? 'resource_pack' : item.group}`, item.description || '');
    const active = shop.effects?.some((effect) => effect.item === item.code && unixOf(effect.startsAt) * 1000 <= serverNow() && unixOf(effect.endsAt) * 1000 > serverNow());
    const benefits = isPack ? costList(item.effects) : `<ul class="premium-perks">${effectLines(item.effects).map(line => `<li>${escapeHtml(line)}</li>`).join('')}</ul>`;
    const examples = isPack ? premiumExamples(item, planet) : item.group === 'ad_free' ? ''
      : `<div data-shop-example="${escapeHtml(item.code)}"><small class="premium-context">${escapeHtml(t('gameplay.loading'))}</small></div>`;
    const sale = saleNote({ regular: item.regularPrice ? darkMatterText(item.regularPrice) : '', endsAt: item.saleEndsAt, stockLeft: item.stockLeft });
    const waiting = isWaiting ? `<p class="order-reason">${icon('clock')}<span>${escapeHtml(t('commerce.again_in'))} ${countdown(unixOf(next))}</span></p>` : '';
    return orderCard({
      symbol, portrait: shopArt(item.code, item.category), title: premiumName(item), key: item.code, thing: item.category === 'officer' ? symbol : '',
      about, badge: `<span class="premium-duration">${icon('clock')}${escapeHtml(duration)}</span>${active ? statusChip(t('commerce.active'), 'good') : ''}`,
      body: `<div class="shop-specs"><div class="premium-benefits">${benefits}${examples}</div>
        ${waiting}${sale}<p class="item-price premium-price"><span>${escapeHtml(t('commerce.price'))}</span>${darkMatter(item.price)}</p></div>`,
      action: `<button type="button" data-item="${escapeHtml(item.code)}"${isWaiting ? refusal(t('tooltips.shop_wait', { time: shortMoment(unixOf(next)) })) : ''} aria-label="${escapeHtml(t('commerce.get_named', { name: premiumName(item) }))}">${escapeHtml(t('commerce.get'))}</button>${flexShopButton(item, shop, isWaiting)}`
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
  function openPurchase(item, { shop, home, me, reload, keys, packOffer }) {
    const isPack = item.category === 'resource_pack';
    const name = premiumName(item);
    const price = numeric(item.price);
    let quote;
    formDialog({
      title: t('commerce.purchase.title', { name }), submit: t('commerce.purchase.pay', { price: darkMatterText(price) }),
      fields: `<div class="shop-preview">${shopArt(item.code, item.category)}<div>${isPack ? costList(item.effects) : `<ul class="effects">${effectLines(item.effects).map((line) => `<li>${escapeHtml(line)}</li>`).join('')}</ul>`}</div></div><dl class="plan-facts"><div>${icon('shop')}<dt>${escapeHtml(t('commerce.price'))}</dt><dd data-price>${darkMatter(price)}</dd></div><div>${icon('darkMatter')}<dt>${escapeHtml(t('commerce.balance'))}</dt><dd data-balance>${darkMatter(shop.balance)}</dd></div></dl>
        ${isPack ? choiceHtml({ fieldId: 'pack-to', name: 'planet', label: t('commerce.purchase.colony'), value: home.planet.id, options: home.planets.map((planet) => [planet.id, `${planet.name} ${place(planet)}`]) })
          : fieldHtml({ fieldId: 'gift-to', name: 'giftTo', label: t('commerce.gift.to'), required: false, max: 50, hint: t('commerce.gift.hint'), more: 'autocomplete="off" autocapitalize="off" spellcheck="false"' })}
        ${isPack ? `<div data-pack-result>${premiumExamples(item, home.planet)}</div>` : ''}
        <div class="rename-form">${fieldHtml({ fieldId: 'item-code', hint: codeWarning(shop.codePolicy), name: 'code', label: t('commerce.code.label'), required: false, max: 50, more: 'autocomplete="off" autocapitalize="characters" spellcheck="false"' })}<button type="button" class="secondary" data-try>${escapeHtml(t('commerce.code.try'))}</button></div>`,
      opened: (form) => {
        if (isPack) form.elements.planet.addEventListener('change', () => {
          $('[data-pack-result]', form).innerHTML = premiumExamples(item, home.planets.find(p => String(p.id) === form.elements.planet.value));
        });
        quote = wirePurchasePrice(form, item, price, numeric(shop.balance), false, packOffer);
      },
      task: async (fields) => {
        const price = quote.current();
        if (price === null) return false;
        const giftTo = fields.giftTo?.value.trim();
        const code = fields.code.value.trim();
        if (giftTo && giftTo === me.username) throw new Error(t('commerce.error.not_as_a_gift'));
        const answer = await send('/api/shop/purchases', keys.sign({
          item: item.code, price, ...(isPack ? { planetId: numeric(fields.planet.value) } : {}), ...(giftTo ? { giftTo } : {}), ...(code ? { promoCode: code } : {})
        })).catch(error => quote.refused(error));
        if (answer === false) return false;
        keys.done();
        shell.refresh();
        reload();
        return answer.giftId ? t('commerce.gift.sent', { item: name, name: giftTo }) : t('commerce.purchase.done', { name });
      }
    });
  }

  /** The price of one thing with a code, or null if the code does not count for it. */
  function codePrice(answer, code, currency = null) {
    const found = answer.prices.find((price) => price.code === code && (price.currency ?? null) === currency);
    return found ? numeric(found.price) : null;
  }

  function giftCodePanel() {
    return `<section class="panel"><h2>${escapeHtml(t('commerce.pack_gift.title'))}</h2><p>${escapeHtml(t('commerce.pack_gift.redeem_hint'))}</p><div class="button-row"><button type="button" data-redeem-pack>${escapeHtml(t('commerce.pack_gift.redeem'))}</button><a href="/shop?tab=buy">${escapeHtml(t('commerce.pack_gift.send'))}</a></div></section>`;
  }

  function redeemPack(reload, policy) {
    formDialog({
      opened: (form) => {
        const erase = () => { form.elements.giftToken.value = ''; window.removeEventListener('pagehide', erase); };
        form.closest('dialog').addEventListener('close', erase, { once: true });
        window.addEventListener('pagehide', erase, { once: true });
      },
      title: t('commerce.pack_gift.redeem'), submit: t('commerce.pack_gift.redeem'),
      fields: fieldHtml({
        fieldId: 'redeem-pack', name: 'giftToken', label: t('commerce.pack_gift.code'),
        hint: t('commerce.pack_gift.redeem_hint') + ' ' + codeWarning(policy), max: 128,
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

