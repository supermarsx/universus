  // References are plain text. Only generate local destinations from bounded numbers.
  function globalChatText(text, mine) {
    const tags = /\[(?:([1-9]\d{0,3}):([1-9]\d{0,3}):([1-9]\d?)|(?:u|universe):([1-9]\d{0,8}))\]/gi;
    let html = '', start = 0;
    for (const match of text.matchAll(tags)) {
      html += chatText(text.slice(start, match.index), mine);
      const [, galaxy, system, position, universe] = match;
      html += universe
        ? `<button type="button" class="link-button" data-chat-universe="${universe}" aria-haspopup="dialog">${escapeHtml(t('social.chat.universe'))} #${universe}</button>`
        : galaxyLink({ galaxy, system, position });
      start = match.index + match[0].length;
    }
    return html + chatText(text.slice(start), mine);
  }

  function showChatUniverse(item) {
    const dialog = document.createElement('dialog');
    dialog.className = 'thing-window';
    dialog.setAttribute('aria-labelledby', 'chat-universe-title');
    const info = t('social.chat.universe_info', { speed: formatNumber(item.speed), players: formatNumber(item.playerCount) });
    dialog.innerHTML = `<div class="dialog-heading"><h2 id="chat-universe-title">${escapeHtml(item.name)} · #${numeric(item.id)}</h2>
      <button type="button" class="tool" data-close autofocus aria-label="${escapeHtml(t('shell.close'))}">${icon('close')}</button></div><p>${escapeHtml(info)}</p>`;
    dialog.addEventListener('close', () => dialog.remove(), { once: true });
    document.body.append(dialog);
    openDialog(dialog);
  }

  // Trade tokens remain plain text until a trade room renders them. Never act
  // on a player's description: open the current listing by id before accepting.
  function chatTradeText(line, mine) {
    const tags = /\[(?:(metal|crystal|deuterium)(?::([1-9]\d{0,14}))?|([1-9]\d{0,3}):([1-9]\d{0,3}):([1-9]\d{0,2})|trade:([1-9]\d{0,18}))\]/g;
    let html = '';
    let start = 0;
    for (const match of line.text.matchAll(tags)) {
      html += chatText(line.text.slice(start, match.index), mine);
      const [, resource, count, galaxy, system, position, listing] = match;
      if (listing) {
        html += `<button type="button" class="link-button chat-listing" data-chat-listing="${listing}">${icon('market')}${escapeHtml(t('commerce.trade.listing', { id: listing }))}</button>`;
      } else if (resource) {
        html += count ? amountOf({ resource, amount: Number(count) }) : `<span class="amount">${icon(resource)}${escapeHtml(RESOURCE_LABELS[resource]())}</span>`;
      } else html += galaxyLink({ galaxy, system, position });
      start = match.index + match[0].length;
    }
    return html + chatText(line.text.slice(start), mine);
  }

  function tradeDraft(listing) {
    const good = ({ resource, amount }) => `[${resource}:${amount}]`;
    return [good(listing.offered), '→', good(listing.wanted), listing.place && place(listing.place), `[trade:${listing.id}]`].filter(Boolean).join(' ');
  }

  function autoTradeOrder(fields) {
    const good = name => ({ resource: fields[name].value, amount: Number((name === 'offered' ? fields.offeredAmount : fields.wantedAmount).value) });
    const offered = good('offered');
    const wanted = good('wanted');
    const ships = shipsFrom(fields);
    if (!ships.small_cargo && !ships.large_cargo) throw new Error(t('social.market.no_ships'));
    if (offered.resource === wanted.resource || ![offered, wanted].every(({ resource, amount }) => TRADE_GOODS.includes(resource) && Number.isSafeInteger(amount) && amount > 0)) throw new Error(t('commerce.trade.different'));
    return { planetId: numeric(fields.from.value), offered, wanted, ships };
  }

  function proposeChatTrade({ planets, planet }, keys, insert) {
    const endpoint = '/api/marketplace/listings/auto-match';
    const good = (name, label, value) => `<div class="field-grid">${choiceHtml({ fieldId: 'trade-' + name, name, label, value, options: goodsOptions() })}${fieldHtml({ fieldId: 'trade-amount-' + name, name: name === 'offered' ? 'offeredAmount' : 'wantedAmount', label: t('social.amount'), kind: 'number', more: 'min="1" step="1" inputmode="numeric"' })}</div>`;
    formDialog({
      title: t('commerce.trade.auto'), text: t('commerce.trade.explain'), submit: t('commerce.trade.review'),
      fields: `${planetChoice('trade-from', planets, planet)}
        ${good('offered', t('social.market.offered'), 'metal')}
        ${good('wanted', t('social.market.wanted'), 'crystal')}
        <fieldset><legend>${escapeHtml(t('social.market.ships'))}</legend>${shipFields('trade', planet)}</fieldset>`,
      opened(form) {
        form.elements.from.addEventListener('change', () => {
          const chosen = planets.find(item => String(item.id) === form.elements.from.value);
          for (const ship of ['small_cargo', 'large_cargo']) {
            $(`#trade-${ship}-hint`, form).textContent = t('social.market.ships_here', { count: held(chosen, ship) });
          }
        });
      },
      async task(fields, form) {
        const order = autoTradeOrder(fields);
        const quote = await send(endpoint + '/quote', order);
        if (!form.isConnected) return '';
        const { listing, matched, expectedListingId, maxFee, maxFuel } = quote;
        const origin = planets.find(item => numeric(item.id) === order.planetId);
        const text = [
          `${origin.name} ${place(origin)} · ${amountText(order.offered)} → ${amountText(order.wanted)}`,
          `${unitName('small_cargo')} × ${order.ships.small_cargo} · ${unitName('large_cargo')} × ${order.ships.large_cargo}`,
          matched ? `${listing.seller.username} ${listing.place ? place(listing.place) : ''}` : t('social.market.sell_text'),
          `${t('social.market.fee')} · ${amountText({ resource: order.offered.resource, amount: maxFee })}`,
          `${t('social.market.fuel')} · ${amountText({ resource: 'deuterium', amount: maxFuel })}`
        ].join('  ·  ');
        const ok = await confirmAction({ title: matched ? t('commerce.trade.found') : t('commerce.trade.post'), text, confirm: matched ? t('social.market.accept') : t('social.market.offer') });
        if (!ok || !form.isConnected) return false;
        const result = await send(endpoint, keys.sign({ ...order, expectedListingId, maxFee, maxFuel }));
        keys.done();
        shell.refresh();
        if (!result.matched) insert(tradeDraft(result.listing));
        return result.matched ? t('social.market.accepted') : t('social.market.listed');
      }
    });
  }

  function wireChatTrade(root, input, current) {
    const keys = orderKeys();
    const accept = orderKeys();
    const bar = document.createElement('div');
    bar.className = 'chat-trade-bar';
    const button = (action, symbol, label, compact = false) => `<button type="button" class="secondary compact-button" data-trade="${action}" aria-label="${escapeHtml(label)}"${tipText(label)}>${icon(symbol)}${compact ? '' : escapeHtml(label)}</button>`;
    bar.innerHTML = TRADE_GOODS.map(key => button(key, key, RESOURCE_LABELS[key](), true)).join('')
      + button('place', 'galaxy', t('commerce.trade.location'), true)
      + button('share', 'market', t('commerce.trade.share'), true)
      + button('auto', 'swap', t('commerce.trade.auto'));
    input.form.prepend(bar);
    const reference = document.createElement('button');
    reference.type = 'button';
    reference.className = 'secondary compact-button chat-reference';
    reference.setAttribute('aria-label', t('social.chat.reference'));
    reference.setAttribute('aria-haspopup', 'dialog');
    reference.dataset.tip = t('social.chat.reference');
    reference.innerHTML = icon('galaxy');
    reference.hidden = true;
    input.after(reference);

    function insert(text, room = null) {
      if (!input.isConnected || (room === null ? current().kind !== 'trade' : current().id !== room) || input.disabled) return;
      const start = input.selectionStart ?? input.value.length;
      const end = input.selectionEnd ?? start;
      const value = (start && !/\s/.test(input.value[start - 1]) ? ' ' : '') + text + ' ';
      if (input.value.length + value.length - (end - start) > input.maxLength) {
        notify({ tone: 'warn', id: 'trade', text: t('commerce.trade.full') });
        return;
      }
      input.setRangeText(value, start, end, 'end');
      input.dispatchEvent(new Event('input', { bubbles: true }));
      input.focus();
    }

    function share(label, options, room = null) {
      if (!options.length) throw new Error(t('social.market.none_mine'));
      formDialog({
        title: label, submit: t('commerce.trade.insert'),
        fields: choiceHtml({ fieldId: 'trade-link', name: 'token', label, options }),
        task: fields => insert(fields.token.value, room)
      });
    }

    $('.chat-room', root).addEventListener('click', event => {
      const link = event.target.closest('[data-chat-universe], .chat-reference');
      if (link && current().kind === 'global') {
        const room = current().id;
        const active = () => input.isConnected && current().id === room;
        return withButtonLock(link, async () => {
          try {
            if (link === reference) {
              if (input.disabled) return;
              const [{ planets }, universes] = await Promise.all([chosenPlanet(root), api('/api/universe')]);
              if (active()) share(t('social.chat.reference'), [
                ...planets.map(at => [place(at), `${at.name} ${place(at)}`]),
                ...universes.map(item => [`[universe:${item.id}]`, `${t('social.chat.universe')} #${item.id} · ${item.name}`])
              ], room);
            } else {
              const item = await api('/api/universe/' + id(link.dataset.chatUniverse));
              if (active()) showChatUniverse(item);
            }
          } catch (error) { if (active()) tellRefusal(error, 'chat'); }
        });
      }
      const target = event.target.closest('[data-trade], [data-chat-listing]');
      if (!target || current().kind !== 'trade') return;
      const room = current().id;
      const active = () => input.isConnected && current().id === room;
      withButtonLock(target, async () => {
        try {
          const { trade, chatListing } = target.dataset;
          if (chatListing) {
            const { listing } = await api('/api/marketplace/listings/' + id(chatListing));
            if (!active()) return;
            if (listing.status !== 'open' || listing.planetId) {
              notify({ tone: 'info', id: 'market', text: listing.status === 'open' ? t('social.market.yours') : named('social.market.status_' + listing.status, listing.status) });
              return;
            }
            const { planets, planet } = await chosenPlanet(root);
            if (active()) openAccept(listing, planets, planet, accept, null);
            return;
          }
          if (input.disabled) return;
          if (TRADE_GOODS.includes(trade)) return insert(`[${trade}]`);
          if (trade === 'share') {
            const { listings } = await api('/api/marketplace/my-listings');
            if (active()) share(t('commerce.trade.share'), listings.filter(row => row.status === 'open').map(row => [tradeDraft(row), `${amountText(row.offered)} → ${amountText(row.wanted)} ${row.place ? place(row.place) : ''} #${row.id}`]));
            return;
          }
          const places = await chosenPlanet(root);
          if (!active()) return;
          if (trade === 'place') share(t('commerce.trade.location'), places.planets.map(at => [place(at), `${at.name} ${place(at)}`]));
          if (trade === 'auto') proposeChatTrade(places, keys, text => { if (active()) insert(text); });
        } catch (error) { tellRefusal(error, 'market'); }
      });
    });
    return () => {
      bar.hidden = current().kind !== 'trade' || Boolean(current().mute);
      reference.hidden = current().kind !== 'global' || Boolean(current().mute);
    };
  }
