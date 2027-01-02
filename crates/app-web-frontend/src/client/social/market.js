  // --- Marketplace -----------------------------------------------------------------

  const TRADE_GOODS = ['metal', 'crystal', 'deuterium'];
  const MARKET_PAGE = 20;
  const goodsOptions = () => TRADE_GOODS.map((name) => [name, RESOURCE_LABELS[name]()]);
  /** 1000 is the usual rate: more means the buyer pays more than usual. */
  const priceWord = (milli) => tipWord(escapeHtml(t('social.market.rate', { percent: formatNumber(numeric(milli) / 10) })), tipText(t('tooltips.market_rate')));

  const tradeLine = (listing) => `<span class="trade-line">${amountOf(listing.offered)}<span class="trade-arrow">${icon('swap')}<span class="sr-only">${escapeHtml(t('social.market.for'))}</span></span>${amountOf(listing.wanted)}</span>`;

  const marketSortKeys = ['created', 'seller', 'place', 'offered', 'wanted', 'price', 'expires', 'own'];
  const marketSortLabels = () => ['social.market.created', 'social.player', 'gameplay.galaxy.place',
    'social.market.you_get', 'social.market.you_give', 'social.market.price', 'social.market.ends_in', 'social.market.yours'];
  const marketDefaults = () => ({ page: 1, sort: 'created', direction: 'desc' });
  const marketRanges = [['min','max','social.market.you_get'], ['minWanted','maxWanted','social.market.you_give'], ['minPrice','maxPrice','social.market.percent']];
  const isMarketPrice = key => key === 'minPrice' || key === 'maxPrice';
  const marketExtra = ['seller', 'galaxy', 'system', 'expiresWithin', 'hideOwn', ...marketRanges.flatMap(([low, high]) => [low, high])];

  function marketAddress(query) {
    const params = new URLSearchParams({ page: query.page, pageSize: MARKET_PAGE });
    for (const key of ['offered','wanted','sort','direction', ...marketExtra]) {
      const value = query[key];
      if (value) params.set(key, isMarketPrice(key) ? Math.round(Number(value) * 10) : value);
    }
    return '/api/marketplace/listings?' + params;
  }

  function marketControls(query) {
    const select = (name, title, options = goodsOptions(), empty = t('social.market.any')) =>
      choiceHtml({ fieldId: 'filter-' + name, name, label: title, value: query[name], empty, options, required: false });
    const field = (name, title, kind = 'number') => fieldHtml({
      fieldId: 'filter-' + name, name, label: title, value: query[name], kind, required: false,
      more: kind === 'search' ? 'maxlength="64" autocomplete="off"' : isMarketPrice(name)
        ? 'min="0" step="0.1" inputmode="decimal"' : 'min="1" step="1" inputmode="numeric"'
    });
    const labels = marketSortLabels();
    return `<form class="market-filter" id="market-filter" method="post">
      <div class="market-quick">
        ${select('offered', t('social.market.you_get'))}${select('wanted', t('social.market.you_give'))}
        ${select('sort', t('social.market.sort'), marketSortKeys.map((key,i) => [key, t(labels[i])]), '')}
        ${select('direction', t('social.market.direction'), [['asc', t('social.market.asc')],['desc', t('social.market.desc')]], '')}
      </div>
      <details${query.expanded ? ' open' : ''}><summary>${escapeHtml(t('social.market.filters'))} <span data-filter-count></span></summary>
        <div class="market-ranges">
          ${marketRanges.map(([low,high,key]) => `<fieldset><legend>${escapeHtml(t(key))}</legend>
            ${field(low, t('social.market.min'))}${field(high, t('social.market.max'))}</fieldset>`).join('')}
        </div>
        <div class="market-quick">
          ${field('seller', t('social.player'), 'search')}${field('galaxy', t('gameplay.galaxy.galaxy'))}
          ${field('system', t('gameplay.galaxy.system'))}${field('expiresWithin', t('social.market.expires'))}
        </div>
        <label class="market-own"><input type="checkbox" name="hideOwn"${query.hideOwn ? ' checked' : ''}> ${escapeHtml(t('social.market.hide_own'))}</label>
      </details>
      <button type="button" class="link-button" data-market-reset>${escapeHtml(t('gameplay.production.reset'))}</button>
      <p class="field-error" role="alert" hidden></p>
    </form>`;
  }

  function marketResults(found, me, query) {
    const pages = Math.max(1, Math.ceil(numeric(found.total) / MARKET_PAGE));
    return panelHead(t('social.market.offers'), numeric(found.total)) + (found.listings.length
      ? offerTable(found.listings, me, query) + (pages > 1 ? pager(query.page, pages) : '')
      : emptyState(t('social.market.empty')));
  }

  function marketHeading(label, key, query) {
    const current = query.sort === key;
    const direction = current && query.direction === 'asc' ? 'desc' : 'asc';
    const action = [t('social.market.sort'), key === 'own' ? t('social.market.yours') : t(marketSortLabels()[marketSortKeys.indexOf(key)]), t('social.market.' + direction)].join(' · ');
    return `<th scope="col"${current ? ' aria-sort="' + (direction === 'desc' ? 'ascending' : 'descending') + '"' : ''}>
      <button type="button" class="link-button" data-market-sort="${key}" aria-label="${escapeHtml(action)}"${tipText(action)}>${label}<span aria-hidden="true">${current ? direction === 'desc' ? '↑' : '↓' : '↕'}</span></button></th>`;
  }

  function offerTable(listings, me, query = marketDefaults()) {
    const headers = ['social.player', 'social.market.you_get', 'social.market.you_give',
      'social.market.price', 'social.market.ends_in', 'social.market.accept'].map(key => escapeHtml(t(key)));
    const offers = listings.map(listing => {
      const own = String(listing.seller.userId) === String(me.id);
      const action = own ? `<span class="status-chip">${escapeHtml(t('social.market.yours'))}</span>`
        : `<span class="trade-actions">${tradePlannerButton(listing)}<button type="button" data-accept="${escapeHtml(listing.id)}" aria-label="${escapeHtml(t('social.market.accept_named', { offered: amountText(listing.offered), wanted: amountText(listing.wanted) }))}">${headers[5]}</button></span>`;
      return `<tr data-listing="${escapeHtml(listing.id)}">
        <th scope="row">${playerLink(listing.seller.userId, listing.seller.username)}${listing.place ? `<small>${galaxyLink(listing.place)}</small>` : ''}</th>
        <td data-label="${headers[1]}">${amountOf(listing.offered)}</td>
        <td data-label="${headers[2]}">${amountOf(listing.wanted)}</td>
        <td data-label="${headers[3]}">${priceWord(listing.priceMilli)}</td>
        <td data-label="${headers[4]}">${countdown(listing.expiresAt)}</td>
        <td>${action}</td>
      </tr>`;
    });
    return `<div class="offer-sheet"><table class="offer-table">
      <caption class="sr-only">${escapeHtml(t('social.market.offers'))}</caption>
      <thead><tr>${headers.map((label, index) => marketHeading(label, ['seller','offered','wanted','price','expires','own'][index], query)).join('')}</tr></thead>
      <tbody>${offers.join('')}</tbody></table></div>`;
  }

  /** One of the two flights of a trade: whose goods, and how far they are. */
  function deliveryLine(delivery, goods, label) {
    if (!delivery) return '';
    const state = delivery.delivered === true ? statusChip(t('social.market.delivered'), 'good')
      : delivery.delivered === false ? statusChip(t('social.market.went_back'), 'warn') : countdown(delivery.arrivesAt);
    const back = delivery.returnsAt && numeric(delivery.returnsAt) * 1000 > serverNow() ? `<small>${escapeHtml(t('social.market.ships_back', { time: shortMoment(delivery.returnsAt) }))}</small>` : '';
    return `<li>${icon('m-transport')}<span><strong>${escapeHtml(label)}</strong> ${amountOf(goods)}${back}</span>${state}</li>`;
  }

  function myTradeRow(listing, me) {
    const isSeller = String(listing.seller.userId) === String(me.id);
    const other = isSeller ? listing.buyer : listing.seller;
    const status = named(`social.market.status_${listing.status}`, listing.status);
    const tone = { under_way: 'good', completed: 'good', cancelled: '', expired: 'warn' }[listing.status] || '';
    const deliveries = [deliveryLine(listing.goodsDelivery, listing.offered, isSeller ? t('social.market.you_send') : t('social.market.you_get')), deliveryLine(listing.paymentDelivery, listing.wanted, isSeller ? t('social.market.you_get') : t('social.market.you_send'))].join('');
    return `<li class="trade is-mine" data-listing="${escapeHtml(listing.id)}" data-status="${escapeHtml(listing.status)}"><div>${tradeLine(listing)}<small>${escapeHtml(isSeller ? t('social.market.you_sell') : t('social.market.you_buy'))}${other ? ` · ${playerLink(other.userId, other.username)}` : ''} · ${momentOf(listing.acceptedAt || listing.createdAt)}</small></div><div class="trade-end">${statusChip(status, tone)}${listing.status === 'open' ? countdown(listing.expiresAt) : ''}</div>${listing.status === 'open' && isSeller ? `<button type="button" class="secondary" data-withdraw="${escapeHtml(listing.id)}">${escapeHtml(t('social.market.withdraw'))}</button>` : ''}${deliveries ? `<ul class="delivery-list">${deliveries}</ul>` : ''}</li>`;
  }

  const shipFields = (prefix, planet) => `<div class="field-grid">${['small_cargo', 'large_cargo'].map((ship) => fieldHtml({ fieldId: `${prefix}-${ship}`, name: ship, label: unitName(ship), kind: 'number', required: false, hint: t('social.market.ships_here', { count: held(planet, ship) }), more: 'min="0" step="1" inputmode="numeric" placeholder="0"' })).join('')}</div>`;
  const held = (planet, ship) => new Map(presentUnits(planet.ships)).get(ship) || 0;
  const shipsFrom = (fields) => ({ small_cargo: Math.floor(numeric(fields.small_cargo.value)), large_cargo: Math.floor(numeric(fields.large_cargo.value)) });
  const planetChoice = (fieldId, planets, chosen) => choiceHtml({ fieldId, name: 'from', label: t('social.market.colony'), value: chosen.id, options: planets.map((planet) => [planet.id, `${planet.name} ${place(planet)}`]) });

  /**
   * Asks the server what an order would cost while the player fills in the
   * form. `order()` gives the body or null; `show(quote)` its HTML.
   */
  function wireQuote(form, target, order, ask, show) {
    let timer = 0;
    let last = '';
    const update = async () => {
      const body = order();
      const written = jsonBody(body);
      if (written === last) return;
      last = written;
      if (!body) { target.innerHTML = ''; return; }
      const answer = await captureApi(ask, { method: 'POST', body: written });
      if (last !== written || !target.isConnected) return;
      target.innerHTML = answer.ok ? show(answer.value.quote) : `<p class="plan-hint is-error">${icon('warning')}<span>${escapeHtml(answer.error)}</span></p>`;
    };
    const later = () => { window.clearTimeout(timer); timer = window.setTimeout(update, 350); };
    form.addEventListener('input', later);
    form.addEventListener('change', later);
    update();
  }

  const planFacts = (rows) => `<dl class="plan-facts">${rows.filter(Boolean).map(([symbol, label, value]) => `<div>${icon(symbol)}<dt>${escapeHtml(label)}</dt><dd>${value}</dd></div>`).join('')}</dl>`;

  async function loadMarketplace(root) {
    const reload = () => loadMarketplace(root);
    loading(root, t('gameplay.loading'));
    const filters = root._market ||= { query: marketDefaults(), keys: orderKeys(), acceptKeys: orderKeys() };
    try {
      const address = marketAddress(filters.query);
      const [{ planet, planets }, me, found, mine, past, sale] = await Promise.all([
        chosenPlanet(root), api('/api/users/me'), api(address), api('/api/marketplace/my-listings'), api(`/api/marketplace/my-history?limit=${MARKET_PAGE}`), captureApi('/api/marketplace/auction')
      ]);
      const open = mine.listings;
      pageHead.fill({ place: planet, facts: [['market', t('social.market.offers'), formatNumber(found.total)], ['fleet', t('social.market.mine'), formatNumber(open.length)]] });
      const seen = new Set(open.map((listing) => listing.id));
      const trades = [...open, ...past.transactions.filter((listing) => !seen.has(listing.id))];
      const underWay = trades.filter((listing) => [listing.goodsDelivery, listing.paymentDelivery].some((delivery) => delivery && delivery.delivered === null));
      const tabs = [['offers', t('social.market.offers')], ['mine', t('social.market.mine'), open.length + underWay.length], ['sell', t('social.market.sell')]];
      const auction = sale?.ok && sale.value?.enabled ? sale.value : null;
      if (auction) tabs.push(['auction', t('gameplay.classes.auctioneer')]);
      const chosen = wantedTab(root, tabs);
      root.innerHTML = `${tabStrip(t('page.marketplace'), tabs, chosen)}
        ${auction ? tabPanel('auction', chosen, `<section class="panel">
          ${panelHead(t('gameplay.classes.auctioneer'))}
          <p>${escapeHtml(t('gameplay.classes.auctioneer_hint'))}</p>
          ${auction.won ? `<p class="callout">${escapeHtml(t('gameplay.classes.won'))}</p>` : ''}
          <div class="panel-heading"><strong>${escapeHtml(t('gameplay.classes.current'))} · ${icon('metal')} ${formatNumber(auction.bid)}</strong>
            <span>${escapeHtml(t('gameplay.classes.closes'))} · ${escapeHtml(shortMoment(auction.close))}</span></div>
          <form id="auction-bid" class="field-grid" method="post">
            ${planetChoice('bid-from', planets, planet)}
            ${fieldHtml({fieldId:'bid-metal',name:'bid',label:t('gameplay.classes.metal'),kind:'number',more:`min="${auction.bid+1}" step="1" inputmode="numeric" required`})}
            <button type="submit"${auction.leading ? ' disabled' : ''}>${escapeHtml(t(auction.leading ? 'gameplay.classes.leading' : 'gameplay.classes.bid'))}</button>
            <button type="button" class="secondary" data-auction-refresh>${icon('refresh')}${escapeHtml(t('gameplay.classes.refresh'))}</button>
          </form></section>`) : ''}
        ${tabPanel('offers', chosen, `${marketControls(filters.query)}<section class="panel" data-market-results>${marketResults(found, me, filters.query)}</section>`)}
        ${tabPanel('mine', chosen, `<section class="panel">${panelHead(t('social.market.mine'))}${trades.length ? `<ul class="trade-list">${trades.map((listing) => myTradeRow(listing, me)).join('')}</ul>${olderButton(past.transactions, MARKET_PAGE)}` : emptyState(t('social.market.none_mine'))}</section>`)}
        ${tabPanel('sell', chosen, `<div class="fleet-layout sell-layout"><section class="panel"><h2>${escapeHtml(t('social.market.sell'))}</h2><p>${escapeHtml(t('social.market.sell_text'))}</p><form method="post" id="sell-form" class="roomy-form" novalidate>${planetChoice('sell-from', planets, planet)}<div class="field-grid">${choiceHtml({ fieldId: 'sell-goods', name: 'offered', label: t('social.market.offered'), empty: t('social.choose'), options: goodsOptions() })}${fieldHtml({ fieldId: 'sell-amount', name: 'offeredAmount', label: t('social.amount'), kind: 'number', more: 'min="1" step="1" inputmode="numeric"' })}</div><div class="field-grid">${choiceHtml({ fieldId: 'want-goods', name: 'wanted', label: t('social.market.wanted'), empty: t('social.choose'), options: goodsOptions() })}${fieldHtml({ fieldId: 'want-amount', name: 'wantedAmount', label: t('social.amount'), kind: 'number', more: 'min="1" step="1" inputmode="numeric"' })}</div><fieldset><legend>${escapeHtml(t('social.market.ships'))}</legend>${shipFields('sell', planet)}</fieldset><p class="form-feedback" role="status"></p><button type="submit">${escapeHtml(t('social.market.offer'))}</button></form></section><aside class="panel" aria-label="${escapeHtml(t('social.market.costs'))}"><h2>${escapeHtml(t('social.market.costs'))}</h2><div id="sell-quote" aria-live="polite"></div><p class="field-hint">${escapeHtml(t('social.market.costs_text'))}</p></aside></div>`)}`;
      keepTab(root);
      $('[data-auction-refresh]',root)?.addEventListener('click',reload);
      $('#auction-bid',root)?.addEventListener('submit', event => {
        event.preventDefault();
        const fields = event.currentTarget.elements;
        const bid = Number(fields.bid.value);
        const planetId = Number(fields.from.value);
        if (!Number.isSafeInteger(bid) || bid <= auction.bid || auction.leading) return;
        withButtonLock(event.currentTarget.querySelector('button[type="submit"]'), async () => {
          if (!await confirmAction({title:t('gameplay.classes.bid') + ' · ' + formatNumber(bid),text:t('gameplay.classes.auctioneer_hint'),confirm:t('gameplay.classes.bid')})) return;
          try {
            await send('/api/marketplace/auction', {planetId, close:auction.close, bid});
            shell.refresh();
            await reload();
          } catch (error) { notify({tone:'danger',text:error.message}); }
        });
      });
      const form = $('#market-filter', root);
      const results = $('[data-market-results]', root);
      const fields = form.elements;
      const advanced = $('details', form);
      const errorLine = $('[role="alert"]', form);
      const updateCount = () => {
        const count = marketExtra.filter(key => filters.query[key]).length;
        $('[data-filter-count]', form).textContent = count ? '(' + formatNumber(count) + ')' : '';
      };
      updateCount();
      advanced.addEventListener('toggle', () => { filters.query.expanded = advanced.open; });
      let request = 0, pending, listings = found.listings;
      function readFilters(currentPage) {
        const values = { page: currentPage, expanded: advanced.open };
        for (const [key, value] of new FormData(form)) values[key] = value.trim();
        values.hideOwn = fields.hideOwn.checked;
        for (const [low, high] of marketRanges) {
          const invalid = values[low] && values[high] && Number(values[low]) > Number(values[high]);
          fields[high].setCustomValidity(invalid ? t('social.market.range_error') : '');
        }
        return values;
      }
      // Only replace the offer panel. Keep focus, the sale draft and the other tabs intact.
      async function refreshOffers(currentPage = 1, focus = '') {
        clearTimeout(pending);
        const serial = ++request;
        const values = readFilters(currentPage);
        const invalid = $('input:invalid', form);
        if (invalid) {
          advanced.open = true;
          errorLine.textContent = invalid.validationMessage;
          errorLine.hidden = false;
          results.removeAttribute('aria-busy');
          return;
        }
        errorLine.hidden = true;
        results.setAttribute('aria-busy','true');
        try {
          let answer = await api(marketAddress(values));
          if (serial !== request || !form.isConnected) return;
          const last = Math.max(1, Math.ceil(numeric(answer.total) / MARKET_PAGE));
          if (values.page > last) {
            values.page = last;
            answer = await api(marketAddress(values));
            if (serial !== request || !form.isConnected) return;
          }
          values.expanded = advanced.open;
          filters.query = values;
          listings = answer.listings;
          updateCount();
          results.innerHTML = marketResults(answer, me, values);
          pageHead.fill({ place: planet, facts: [['market', t('social.market.offers'), formatNumber(answer.total)], ['fleet', t('social.market.mine'), formatNumber(open.length)]] });
          startCountdowns(root, soon(reloadView));
          if (focus) $(focus, results)?.focus({ preventScroll: true });
        } catch (error) {
          if (serial !== request || !form.isConnected) return;
          errorLine.textContent = error.message;
          errorLine.hidden = false;
        } finally {
          if (serial === request) results.removeAttribute('aria-busy');
        }
      }
      form.addEventListener('submit', event => { event.preventDefault(); refreshOffers(); });
      form.addEventListener('input', event => {
        if (!event.target.matches('input:not([type="checkbox"])')) return;
        ++request;
        clearTimeout(pending);
        pending = setTimeout(() => { if (form.isConnected) refreshOffers(); }, 320);
      });
      form.addEventListener('change', event => {
        if (!event.target.matches('select, input[type="checkbox"]')) return;
        if (event.target.name === 'sort') fields.direction.value = fields.sort.value === 'created' ? 'desc' : 'asc';
        refreshOffers();
      });
      $('[data-market-reset]', form).addEventListener('click', () => {
        const defaults = marketDefaults();
        for (const input of $$('input, select', form)) {
          if (input.type === 'checkbox') input.checked = false;
          else input.value = defaults[input.name] || '';
        }
        refreshOffers();
      });
      results.addEventListener('click', event => {
        const button = event.target.closest('button');
        if (!button || button.getAttribute('aria-disabled') === 'true') return;
        const key = button.dataset.marketSort;
        if (key) {
          fields.direction.value = fields.sort.value === key && fields.direction.value === 'asc' ? 'desc' : 'asc';
          fields.sort.value = key;
          return refreshOffers(1, `[data-market-sort="${key}"]`);
        }
        if (button.dataset.page) return refreshOffers(numeric(button.dataset.page), '[data-page]:not([aria-disabled="true"])');
        const listing = listings.find(item => String(item.id) === (button.dataset.tradePlan || button.dataset.accept));
        if (!listing) return;
        if (button.dataset.tradePlan) tradePlanner(listing, planets, planet, {}, (from, ships) =>
          openAccept(listing, planets, from, filters.acceptKeys, root, ships));
        else openAccept(listing, planets, planet, filters.acceptKeys, root);
      });
      wireDeeds(root, '[data-withdraw]', async (button) => {
        const sure = await confirmAction({ title: t('social.market.withdraw_title'), text: t('social.market.withdraw_text'), confirm: t('social.market.withdraw'), danger: true });
        if (!sure) return '';
        await api(`/api/marketplace/listings/${id(button.dataset.withdraw)}`, { method: 'DELETE' });
        shell.refresh();
        return t('social.market.withdrawn');
      }, reload);
      const mineList = $('#panel-mine .trade-list', root);
      if (mineList) wireOlder($('#panel-mine', root), '[data-older]', () => mineList, async (before) => (await api(`/api/marketplace/my-history?limit=${MARKET_PAGE}&before=${id(before)}`)).transactions, (listing) => myTradeRow(listing, me), MARKET_PAGE);
      wireSell(root, planets, filters.keys, reload);
      startCountdowns(root, soon(reloadView));
      finish(root);
    } catch (error) { failure(root, error, reload); }
  }

  function wireSell(root, planets, keys, reload) {
    const form = $('#sell-form', root);
    const fields = form.elements;
    const order = () => {
      const offered = { resource: fields.offered.value, amount: Math.floor(numeric(fields.offeredAmount.value)) };
      const wanted = { resource: fields.wanted.value, amount: Math.floor(numeric(fields.wantedAmount.value)) };
      const ships = shipsFrom(fields);
      if (!offered.resource || !wanted.resource || offered.amount < 1 || wanted.amount < 1 || !(ships.small_cargo + ships.large_cargo)) return null;
      return { planetId: numeric(fields.from.value), offered, wanted, ships };
    };
    fields.from.addEventListener('change', () => {
      const planet = planets.find((item) => String(item.id) === fields.from.value);
      ['small_cargo', 'large_cargo'].forEach((ship) => { $(`#sell-${ship}-hint`, form).textContent = t('social.market.ships_here', { count: held(planet, ship) }); });
    });
    wireQuote(form, $('#sell-quote', root), order, '/api/marketplace/listings/quote', (quote) => planFacts([
      ['market', t('social.market.price'), priceWord(quote.priceMilli)],
      ['m-transport', t('social.market.leaves'), amountOf(quote.offered)],
      ['shop', t('social.market.fee'), tipWord(amountOf({ resource: quote.offered.resource, amount: quote.fee }), tipText(t('tooltips.market_fee')))],
      ['deuterium', t('social.market.fuel'), amountOf({ resource: 'deuterium', amount: quote.fuelReserved })],
      ['clock', t('social.market.ends'), escapeHtml(shortMoment(quote.expiresAt))]
    ]));
    whenSent(form, async () => {
      const body = order();
      if (!body) return feedback(form, t('social.market.no_ships'), true);
      await send('/api/marketplace/listings', keys.sign(body));
      keys.done();
      notify({ tone: 'good', id: 'market', text: t('social.market.listed') });
      root.dataset.tab = 'mine';
      page.edited = false;
      shell.refresh();
      reload();
    });
  }

  /** What the buyer gives, gets and pays for the way, before anything leaves. */
  function tradePlannerButton(listing) {
    if (!listing.place || !TRADE_GOODS.includes(listing.wanted.resource)) return '';
    const label = t('page.simulator') + ' · ' + place(listing.place);
    return `<button type="button" class="tool" data-trade-plan="${escapeHtml(listing.id)}" aria-haspopup="dialog" aria-label="${escapeHtml(label)}"${tipText(label)}>${icon('nav-simulator')}</button>`;
  }

  // Reuse the flight simulator without leaving the offer or placing an order.
  function tradePlanner(listing, planets, planet, ships, apply) {
    const dialog = document.createElement('dialog');
    dialog.className = 'wide-dialog trade-planner';
    dialog.setAttribute('aria-labelledby', 'trade-plan-title');
    dialog.innerHTML = `<div class="dialog-heading"><h2 id="trade-plan-title">${escapeHtml(t('page.simulator'))} · ${place(listing.place)}</h2>
      <button type="button" class="tool" data-close aria-label="${escapeHtml(t('shell.close'))}">${icon('close')}</button></div>
      <p>${escapeHtml(t('social.market.you_give'))} ${amountOf(listing.wanted)} · <bdi>${escapeHtml(listing.seller.username)}</bdi></p>
      <div data-planner></div>`;
    flightPlanner($('[data-planner]', dialog), planet, planets, {
      place: listing.place, wanted: listing.wanted, ships,
      use(from, selected) { dialog.close(); apply(from, selected); }
    });
    dialog.addEventListener('close', () => dialog.remove(), { once: true });
    document.body.append(dialog);
    openDialog(dialog);
  }

  function openAccept(listing, planets, planet, keys, root, initialShips = null) {
    formDialog({
      title: t('social.market.accept_title'), submit: t('social.market.accept'),
      fields: `<p><bdi>${escapeHtml(listing.seller.username)}</bdi> ${listing.place ? place(listing.place) : ''}</p><p>${tradeLine({ offered: listing.wanted, wanted: listing.offered })}</p><p>${escapeHtml(t('social.market.accept_text', { offered: amountText(listing.offered), wanted: amountText(listing.wanted) }))}</p>${planetChoice('accept-from', planets, planet)}<fieldset><legend>${escapeHtml(t('social.market.ships'))}</legend>${shipFields('accept', planet)}</fieldset><div data-quote aria-live="polite"></div>`,
      opened: (form) => {
        function fill(from, ships) {
          form.elements.from.value = from.id;
          for (const key of ['small_cargo','large_cargo']) form.elements[key].value = ships[key] || '';
          form.elements.from.dispatchEvent(new Event('change', { bubbles: true }));
        }
        $('.dialog-actions [type="submit"]', form)?.insertAdjacentHTML('beforebegin', tradePlannerButton(listing));
        $('[data-trade-plan]', form)?.addEventListener('click', () => {
          const from = planets.find(item => String(item.id) === form.elements.from.value);
          if (from) tradePlanner(listing, planets, from, shipsFrom(form.elements), fill);
        });
        form.elements.from.addEventListener('change', () => {
          const from = planets.find(item => String(item.id) === form.elements.from.value);
          if (!from) return;
          for (const key of ['small_cargo','large_cargo']) {
            $('#accept-' + key + '-hint', form).textContent = t('social.market.ships_here', { count: held(from, key) });
          }
        });
        if (initialShips) fill(planet, initialShips);
        wireQuote(form, $('[data-quote]', form), () => {
          const ships = shipsFrom(form.elements);
          return ships.small_cargo + ships.large_cargo ? { planetId: numeric(form.elements.from.value), ships } : null;
        }, `/api/marketplace/listings/${id(listing.id)}/quote`, (quote) => planFacts([
          ['m-transport', t('social.market.pay_arrives'), escapeHtml(shortMoment(quote.paymentDelivery.arrivesAt))],
          ['clock', t('social.market.goods_arrive'), escapeHtml(shortMoment(quote.goodsDelivery.arrivesAt))],
          ['deuterium', t('social.market.fuel'), amountOf({ resource: 'deuterium', amount: quote.paymentDelivery.fuel })]
        ]));
      },
      task: async (fields) => {
        const ships = shipsFrom(fields);
        if (!(ships.small_cargo + ships.large_cargo)) throw new Error(t('social.market.no_ships'));
        await send(`/api/marketplace/listings/${id(listing.id)}/accept`, keys.sign({ planetId: numeric(fields.from.value), ships }));
        keys.done();
        shell.refresh();
        if (root) { root.dataset.tab = 'mine'; loadMarketplace(root); }
        return t('social.market.accepted');
      }
    });
  }

