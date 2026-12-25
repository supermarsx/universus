  // --- Buying Dark Matter with money -------------------------------------------------------

  /** Shown wherever a payment is not real, so that nobody takes one for the other. */
  const testMark = () => `<p class="callout test-mode">${escapeHtml(t('commerce.test_mode'))}</p>`;

  function packList(offer) {
    if (!offer.providers.length || !offer.packs.length) {
      return `<section class="panel empty-page">${icon('shop')}<h2>${escapeHtml(t('commerce.buy.unavailable'))}</h2><p>${escapeHtml(t('commerce.buy.unavailable_text'))}</p></section>`;
    }
    const price = (item) => `<li><strong>${escapeHtml(money(item))}</strong>${item.regular ? saleNote({ regular: escapeHtml(money(item.regular)), endsAt: item.saleEndsAt, stockLeft: item.stockLeft }) : ''}</li>`;
    return `<section class="order-section"><h2>${escapeHtml(t('commerce.tab.buy'))}</h2>${offer.providers.every((provider) => provider.isTest) ? testMark() : ''}<p>${escapeHtml(t('commerce.buy.about'))}</p><ul class="order-grid">${offer.packs.map((pack) => orderCard({
      symbol: 'darkMatter', portrait: shopArt(pack.code, 'pack'), title: darkMatterText(pack.darkMatter), about: t('commerce.buy.once'), key: pack.code,
      body: `<ul class="money-list">${pack.prices.map(price).join('')}</ul>`,
      action: `<button type="button" data-pack="${escapeHtml(pack.code)}" aria-label="${escapeHtml(t('commerce.buy.choose_named', { name: darkMatterText(pack.darkMatter) }))}">${escapeHtml(t('commerce.buy.choose'))}</button>`
    })).join('')}</ul></section>`;
  }

  const sellerLines = (seller) => [seller.name, seller.address, seller.contact, seller.taxId && t('commerce.buy.tax_id', { id: seller.taxId })].filter(Boolean);

  /**
   * Everything a buyer must know before being sent to the payment page: what,
   * how much, from whom, and under which terms. Nothing is ticked beforehand.
   */
  function openCheckout(offer, pack) {
    const keys = orderKeys();
    const manyCurrencies = pack.prices.length > 1;
    let found = null; // A code that was tried: { code, prices }.
    const seller = sellerLines(offer.seller);
    const consent = (name, text, link = '') => `<div class="field field-check"><input type="checkbox" id="buy-${name}" name="${name}" required aria-describedby="buy-${name}-error"><label for="buy-${name}">${escapeHtml(text)}${link}</label><p class="field-error" id="buy-${name}-error" hidden></p></div>`;
    formDialog({
      title: t('commerce.checkout.title'), submit: t('commerce.checkout.pay_plain'),
      fields: `<div data-test-mark>${offer.providers.every((provider) => provider.isTest) ? testMark() : ''}</div>
        <dl class="checkout-facts"><div><dt>${escapeHtml(t('commerce.checkout.what'))}</dt><dd>${shopLine(shopArt(pack.code, 'pack'), darkMatterNamed(pack.darkMatter))}</dd></div><div><dt>${escapeHtml(t('commerce.checkout.total'))}</dt><dd data-total aria-live="polite">${manyCurrencies ? escapeHtml(t('commerce.checkout.choose_currency')) : escapeHtml(money(pack.prices[0]))}</dd></div><div><dt>${escapeHtml(t('commerce.checkout.seller'))}</dt><dd>${seller.length ? seller.map((line) => `<span dir="auto">${escapeHtml(line)}</span>`).join('') : escapeHtml(t('commerce.checkout.no_seller'))}</dd></div></dl><p class="field-hint">${escapeHtml(t('commerce.checkout.tax'))}</p>
        ${manyCurrencies ? choiceHtml({ fieldId: 'buy-currency', name: 'currency', label: t('commerce.checkout.currency'), empty: t('social.choose'), options: pack.prices.map((price) => [price.currency, `${price.currency} – ${money(price)}`]) }) : `<input type="hidden" name="currency" value="${escapeHtml(pack.prices[0].currency)}">`}
        ${choiceHtml({ fieldId: 'buy-provider', name: 'provider', label: t('commerce.checkout.provider'), empty: t('social.choose'), options: offer.providers.map((provider) => [provider.provider, provider.isTest ? t('commerce.checkout.provider_test', { name: providerName(provider.provider) }) : providerName(provider.provider)]) })}
        ${choiceHtml({ fieldId: 'buy-country', name: 'country', label: t('commerce.checkout.country'), empty: t('social.choose'), options: countries(offer.allowedCountries) })}
        <div class="rename-form">${fieldHtml({ fieldId: 'buy-code', name: 'code', label: t('commerce.code.label'), required: false, max: 50, more: 'autocomplete="off" autocapitalize="characters" spellcheck="false"' })}<button type="button" class="secondary" data-try>${escapeHtml(t('commerce.code.try'))}</button></div>
        <fieldset class="consents"><legend>${escapeHtml(t('commerce.checkout.consents'))}</legend>${consent('terms', t('commerce.checkout.terms', { version: offer.termsVersion ?? '' }), ` <a href="/terms" target="_blank" rel="noopener">${escapeHtml(t('commerce.checkout.read_terms'))}</a>`)}${consent('now', t('commerce.checkout.now'))}${offer.minimumAge ? consent('age', t('commerce.checkout.age', { age: numeric(offer.minimumAge) })) : ''}</fieldset>
        <p class="field-hint">${escapeHtml(t('commerce.checkout.next'))}</p>`,
      opened: (form) => {
        const fields = form.elements;
        const draw = () => {
          const total = totalOf(fields);
          $('[data-total]', form).innerHTML = total ? `${total.regular ? `<s>${escapeHtml(total.regular)}</s> ` : ''}${escapeHtml(total.text)}` : escapeHtml(t('commerce.checkout.choose_currency'));
          $('[type="submit"]', form).textContent = total ? t('commerce.checkout.pay', { price: total.text }) : t('commerce.checkout.pay_plain');
          const provider = offer.providers.find((item) => item.provider === fields.provider.value);
          if (provider) $('[data-test-mark]', form).innerHTML = provider.isTest ? testMark() : '';
        };
        ['currency', 'provider'].forEach((name) => fields[name].addEventListener('change', draw));
        fields.code.addEventListener('input', () => { if (found) { found = null; draw(); } });
        $('[data-try]', form).addEventListener('click', (event) => withButtonLock(event.currentTarget, async () => {
          const code = fields.code.value.trim();
          feedback(form, '');
          if (!code) return;
          try {
            const answer = await send('/api/shop-enhanced/promotions/validate', { promoCode: code });
            const prices = answer.prices.filter((price) => price.code === pack.code && price.currency);
            if (!prices.length) throw new Error(t('commerce.error.code_not_applicable'));
            found = { code, prices };
            draw();
            feedback(form, t('commerce.code.works'));
          } catch (error) { found = null; draw(); feedback(form, reasonOf(error), true); }
        }));
        draw();
      },
      task: async (fields, form) => {
        const total = totalOf(fields);
        const code = fields.code.value.trim();
        // The buyer agrees to a price that was shown, not to one still to be found.
        if (code && found?.code !== code) throw new Error(t('commerce.code.try_first'));
        const answer = await send('/api/payments/orders', keys.sign({
          pack: pack.code, currency: fields.currency.value, provider: fields.provider.value, country: fields.country.value,
          acceptTerms: fields.terms.checked, acceptImmediateDelivery: fields.now.checked, confirmAge: Boolean(fields.age?.checked),
          locale: language, ...(code ? { promoCode: code } : {}), shownAmountMinor: total.minor
        }));
        keys.done();
        $('[type="submit"]', form).disabled = true;
        if (answer.redirectUrl) window.location.assign(answer.redirectUrl);
        else window.location.assign(`/shop?order=${id(answer.order.id)}`);
      }
    });

    /** The price that is shown, which the server compares with its own. */
    function totalOf(fields) {
      const price = pack.prices.find((item) => item.currency === fields.currency.value);
      if (!price) return null;
      const reduced = found?.prices.find((item) => item.currency === price.currency);
      const minor = reduced ? numeric(reduced.price) : numeric(price.amountMinor);
      // Not every currency has cents: the server gives the price in both forms.
      const digits = new Intl.NumberFormat('en', { style: 'currency', currency: price.currency }).resolvedOptions().maximumFractionDigits;
      return { minor, text: reduced ? money({ currency: price.currency, amount: minor / 10 ** digits }) : money(price), regular: reduced && minor < numeric(price.amountMinor) ? money(price) : '' };
    }
  }

  // --- One order, and the way back from the payment page -----------------------------------

  /** Nothing more is expected of these by itself. */
  const ORDER_OVER = ['paid', 'failed', 'cancelled', 'expired', 'partly_refunded', 'refunded', 'disputed', 'chargeback_won', 'chargeback_lost'];
  const orderTone = (order) => (order.status === 'paid' && order.credited ? 'good' : ['failed', 'chargeback_lost', 'disputed'].includes(order.status) ? 'danger' : ['created', 'pending'].includes(order.status) ? 'warn' : '');
  /** Paid is not credited: only what the server has booked counts as done. */
  function orderState(order) {
    if (order.review === 'waiting') return 'review';
    if (order.review === 'refused') return 'review_refused';
    if (order.status === 'paid' && !order.credited) return 'paid_waiting';
    return order.status;
  }
  const orderStatus = (order) => named(`commerce.order_state.${orderState(order)}`, order.status);

  function orderTable(orders) {
    return dataTable({
      caption: t('commerce.orders_caption'), rows: orders, empty: t('commerce.orders_empty'), columns: [
        { label: t('commerce.checkout.what'), html: (order) => `<a href="/shop?order=${id(order.id)}">${shopLine(shopArt(order.pack, 'pack'), escapeHtml(darkMatterText(order.darkMatter)))}</a>${order.isTest ? ` <span class="status-chip">${escapeHtml(t('commerce.test'))}</span>` : ''}` },
        { label: t('commerce.price'), number: true, value: (order) => money(order.price) },
        { label: t('commerce.order.date'), html: (order) => momentOf(order.createdAt) },
        { label: t('commerce.order.state'), html: (order) => statusChip(orderStatus(order), orderTone(order)) }
      ]
    });
  }

  async function showOrder(root, wanted) {
    const reload = () => showOrder(root, wanted);
    const CHECK_EVERY = 5000;
    const CHECKS = 60;
    let checks = 0;
    window.clearTimeout(root._orderTimer);
    whenLeft(root, () => { checks = CHECKS; window.clearTimeout(root._orderTimer); });
    loading(root, t('gameplay.loading'));

    async function look(isFirst) {
      const order = await api(`/api/payments/orders/${id(wanted)}${isFirst ? '' : '/check'}`, isFirst ? {} : { method: 'POST', body: '{}' });
      if (!root.isConnected) return;
      const previous = root.dataset.orderState;
      const state = orderState(order.order ?? order);
      if (previous !== `${state}`) draw(order.order ?? order);
      root.dataset.orderState = state;
      if (['created', 'pending', 'paid_waiting'].includes(state) && checks < CHECKS) {
        checks += 1;
        root._orderTimer = window.setTimeout(() => look(false).catch(() => {
          // The next look tells; the page never guesses.
          root._orderTimer = window.setTimeout(() => look(true).catch(() => {}), CHECK_EVERY);
        }), checks === 1 ? 500 : CHECK_EVERY);
      } else if (state === 'paid') shell.refresh();
    }

    function draw(order) {
      const state = orderState(order);
      const isWaiting = ['created', 'pending', 'paid_waiting'].includes(state);
      const back = query().get('cancelled') === '1' && isWaiting;
      const about = `commerce.order_about.${back ? 'came_back' : state}`;
      const canPay = !order.review || ['none', 'approved'].includes(order.review);
      root.innerHTML = `<p class="back-link"><a href="/shop?tab=history">${escapeHtml(t('commerce.order.back'))}</a></p>
        <section class="panel order-page" data-state="${escapeHtml(state)}">${order.isTest ? testMark() : ''}<div role="status"><h2>${escapeHtml(orderStatus(order))}</h2><p>${escapeHtml(texts[about] ? t(about, { amount: darkMatterText(order.darkMatter) }) : '')}</p></div>${isWaiting && !back ? `<p class="loading-line"><span class="spinner" aria-hidden="true"></span>${escapeHtml(t('commerce.order.checking'))}</p>` : ''}
        <dl class="checkout-facts"><div><dt>${escapeHtml(t('commerce.checkout.what'))}</dt><dd>${shopLine(shopArt(order.pack, 'pack'), darkMatterNamed(order.darkMatter))}</dd></div><div><dt>${escapeHtml(t('commerce.price'))}</dt><dd>${escapeHtml(money(order.price))}</dd></div><div><dt>${escapeHtml(t('commerce.checkout.provider'))}</dt><dd>${escapeHtml(providerName(order.provider))}</dd></div><div><dt>${escapeHtml(t('commerce.order.date'))}</dt><dd>${momentOf(order.createdAt)}</dd></div><div><dt>${escapeHtml(t('commerce.order.number'))}</dt><dd><code>${escapeHtml(order.reference)}</code></dd></div></dl>
        <div class="button-row">${['created', 'pending'].includes(state) && canPay ? `<button type="button" data-pay>${escapeHtml(t('commerce.order.pay'))}</button><button type="button" class="secondary" data-stop>${escapeHtml(t('commerce.order.cancel'))}</button>` : ''}${state === 'review' ? `<button type="button" class="secondary" data-stop>${escapeHtml(t('commerce.order.cancel'))}</button>` : ''}${ORDER_OVER.includes(order.status) ? `<a class="button" href="/shop">${escapeHtml(t('commerce.order.to_shop'))}</a>` : ''}</div></section>`;
      const pay = $('[data-pay]', root);
      pay?.addEventListener('click', () => withButtonLock(pay, async () => {
        try {
          const answer = await send(`/api/payments/orders/${id(order.id)}/checkout`, { locale: language });
          if (answer.redirectUrl) window.location.assign(answer.redirectUrl); else again();
        } catch (error) { tellRefusal(error); again(); }
      }));
      wireDeeds(root, '[data-stop]', async () => {
        await send(`/api/payments/orders/${id(order.id)}/cancel`);
        return t('commerce.order.cancelled');
      }, again);
      finish(root);
    }
    const again = () => { delete root.dataset.orderState; reload(); };

    try {
      delete root.dataset.orderState;
      await look(true);
      root.setAttribute('aria-busy', 'false');
    } catch (error) { failure(root, error, reload); }
  }

