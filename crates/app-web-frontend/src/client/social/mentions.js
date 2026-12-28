  // Chat remains plain text on the wire. Match the gateway's username
  // alphabet, keeping addresses, malformed handles and punctuation intact.
  function chatText(text, mine) {
    const pattern = /(?<![\p{L}\p{N}_@-])@([a-z0-9_-]{3,32})(?![\p{L}\p{N}_-])/giu;
    let html = '';
    let start = 0;
    for (const match of text.matchAll(pattern)) {
      const key = match[1].toLowerCase();
      html += escapeHtml(text.slice(start, match.index));
      html += `<span class="chat-mention${key === mine?.toLowerCase() ? ' for-me' : ''}" data-mention="${escapeHtml(key)}">${escapeHtml(match[0])}</span>`;
      start = match.index + match[0].length;
    }
    return html + escapeHtml(text.slice(start));
  }

  function chatAuthor(authorId, name) {
    if (!name || !authorId) return escapeHtml(t('social.deleted_player'));
    return `<button type="button" class="link-button player-link" data-chat-player="${escapeHtml(authorId)}" aria-controls="chat-card" aria-expanded="false">${playerName(name)}</button>`;
  }

  function mentionToken(value, caret) {
    const found = value.slice(0, caret).match(/(?<![\p{L}\p{N}_@-])@([a-z0-9_-]{0,32})$/iu);
    if (!found) return null;
    const tail = value.slice(caret).match(/^[a-z0-9_-]*/i)[0];
    return { start: caret - found[0].length, end: caret + tail.length, prefix: found[1].toLowerCase() };
  }

  function mentionIdentity(person, expanded = false) {
    const { name, avatar, badges = [], allianceTag, rank } = person;
    const picture = avatar ? shopArt(avatar, 'cosmetic') : escapeHtml(name.slice(0, 1).toUpperCase());
    const facts = [allianceTag ? '[' + allianceTag + ']' : '', rank ? t('social.rank.position') + ' ' + formatNumber(rank) : ''];
    const medals = (badges || []).slice(0, expanded ? 6 : 3).map(badge => {
      const label = badgeName(badge);
      return `<span class="mention-medal">${badgePicture(badge)}<span class="sr-only">${escapeHtml(label)}</span></span>`;
    }).join('');
    return `<span class="mention-identity"><span class="mention-avatar" aria-hidden="true">${picture}</span>
      <span class="mention-name"><strong><bdi>@${escapeHtml(name)}</bdi>${person.staffBadge ? ' ' + chatBadge(person.staffBadge) : ''}</strong><span>${escapeHtml(facts.filter(Boolean).join(' · '))}</span></span>
      ${medals ? `<span class="mention-medals">${medals}</span>` : ''}</span>`;
  }

  function wireChatMentions(log, input, me) {
    const form = input.form;
    const room = form.closest('.chat-room');
    const label = escapeHtml(t('social.chat.mentions'));
    form.insertAdjacentHTML('beforeend', `<ul class="chat-suggestions" id="chat-suggestions" role="listbox" aria-label="${label}" hidden></ul>`);
    const menu = $('.chat-suggestions', form);
    input.setAttribute('role', 'combobox');
    input.setAttribute('aria-autocomplete', 'list');
    input.setAttribute('aria-controls', menu.id);
    input.setAttribute('aria-expanded', 'false');
    input.placeholder = t('social.chat.prompt');
    let people = new Map();
    let matches = [];
    let selected = -1;
    let generation = 0, searchTimer;

    function clear() {
      generation++;
      clearTimeout(searchTimer);
      menu.hidden = true;
      input.setAttribute('aria-expanded', 'false');
      input.removeAttribute('aria-activedescendant');
      selected = -1;
    }

    function suggest(event) {
      clear();
      const token = mentionToken(input.value, input.selectionStart);
      if (event?.isComposing || !token || input.selectionStart !== input.selectionEnd || input.disabled) return;
      const recent = [...people.values()].filter(person => person.id !== String(me.id)
        && person.name.toLowerCase().startsWith(token.prefix));
      const showMatches = list => {
        matches = list.slice(0, 5);
        if (!matches.length) return;
        menu.innerHTML = matches.map((person, index) => `<li id="chat-option-${index}" data-option="${index}" role="option" aria-selected="false">${mentionIdentity(person)}</li>`).join('');
        input.setAttribute('aria-expanded', 'true');
        menu.hidden = false;
      };
      showMatches(recent);
      if (token.prefix.length < 2) return;
      const turn = generation;
      searchTimer = setTimeout(async () => {
        if (turn !== generation || !input.isConnected || input !== document.activeElement) return;
        const result = await captureApi('/api/chat/mentions?prefix=' + encodeURIComponent(token.prefix));
        // A delayed answer must never replace a keyboard selection or reopen
        // a dismissed list. Only send the handle prefix, never the draft.
        if (turn !== generation || selected >= 0 || !result.ok || !input.isConnected ||
            input !== document.activeElement || mentionToken(input.value, input.selectionStart)?.prefix !== token.prefix) return;
        const unique = new Map();
        for (const player of result.value) {
          if (String(player.id) === String(me.id) || !/^[a-z0-9_-]{3,32}$/i.test(player.username)) continue;
          unique.set(String(player.id), { ...player, name: player.username });
        }
        for (const person of recent) if (!unique.has(person.id)) unique.set(person.id, person);
        showMatches([...unique.values()]);
      }, 180);
    }

    function insert(name) {
      if (input.disabled) return;
      const token = mentionToken(input.value, input.selectionStart);
      const start = token?.start ?? input.selectionStart;
      const end = token?.end ?? input.selectionEnd;
      const space = start && !/\s/.test(input.value[start - 1]) ? ' ' : '';
      const add = space + '@' + name + (/^\s/.test(input.value.slice(end)) ? '' : ' ');
      input.focus();
      if (input.value.length + add.length - (end - start) > input.maxLength) return;
      input.setRangeText(add, start, end, 'end');
      input.dispatchEvent(new Event('input', { bubbles: true }));
      clear();
    }

    input.addEventListener('input', suggest);
    input.addEventListener('click', suggest);
    input.addEventListener('blur', clear);
    form.addEventListener('submit', clear);
    input.addEventListener('keydown', event => {
      if (event.isComposing) return;
      if (menu.hidden) { if (event.key === 'Escape') clear(); return; }
      if (['ArrowLeft', 'ArrowRight', 'Home', 'End'].includes(event.key)) return clear();
      if (!['ArrowUp', 'ArrowDown', 'Escape', 'Enter'].includes(event.key)) return;
      if (event.key === 'Enter' && selected < 0) return;
      event.preventDefault();
      event.stopPropagation();
      if (event.key === 'Escape') return clear();
      if (event.key === 'Enter') return insert(matches[selected].name);
      const down = event.key === 'ArrowDown';
      selected = (selected < 0 ? (down ? 0 : matches.length - 1)
        : (selected + (down ? 1 : -1) + matches.length) % matches.length);
      [...menu.children].forEach((item, index) => item.setAttribute('aria-selected', String(index === selected)));
      const item = menu.children[selected];
      input.setAttribute('aria-activedescendant', item.id);
      item.scrollIntoView({ block: 'nearest' });
    });
    menu.addEventListener('pointerdown', event => event.preventDefault());
    menu.addEventListener('click', event => {
      const item = event.target.closest('[data-option]');
      if (item) insert(matches[item.dataset.option].name);
    });

    // Keep popups inside the room so a folded dock leaves no global handlers.
    const card = document.createElement('div');
    form.before(card);
    card.id = 'chat-card';
    card.className = 'chat-card';
    card.hidden = true;
    let current = null;
    let timer;
    function hide() {
      clearTimeout(timer);
      current?.setAttribute('aria-expanded', 'false');
      current = null;
      card.hidden = true;
    }
    function show(target) {
      clearTimeout(timer);
      if (!target.isConnected || current === target) return;
      hide();
      current = target;
      const who = target.dataset.chatPlayer;
      const author = target.hasAttribute('data-mention') ? null : target.closest('[data-line]')?.dataset;
      const name = author?.handle || $('bdi', target)?.textContent || target.textContent.slice(1);
      target.setAttribute('aria-expanded', 'true');
      const canMention = !input.disabled && who !== String(me.id) && /^[a-z0-9_-]{3,32}$/i.test(name);
      card.innerHTML = `<div><span data-chat-identity>${mentionIdentity({ name, avatar: author?.avatar })}</span><button type="button" class="tool" data-dismiss-card aria-label="${escapeHtml(t('shell.close'))}">${icon('close')}</button></div>
        <small role="status">${escapeHtml(t('gameplay.loading'))}</small>
        <div><a href="/players?id=${id(who)}">${escapeHtml(t('page.players'))}</a>
        ${who !== String(me.id) ? `<button type="button" class="tool" data-private-player aria-label="${escapeHtml(t('social.chat.private', { name }))}"${tipText(t('social.chat.private', { name }))}>${icon('messages')}</button>` : ''}
        ${canMention ? `<button type="button" class="secondary compact-button" data-mention-player>@ ${escapeHtml(t('social.chat.mention'))}</button>` : ''}</div>`;
      card.hidden = false;
      const frame = room.getBoundingClientRect();
      const at = target.getBoundingClientRect();
      const top = at.bottom - frame.top + 4;
      card.style.top = Math.max(0, top + card.offsetHeight <= frame.height ? top : at.top - frame.top - card.offsetHeight - 4) + 'px';
      card.style.left = Math.max(0, Math.min(at.left - frame.left, frame.width - card.offsetWidth - 2)) + 'px';
      $('[data-private-player]', card)?.addEventListener('click', () => { hide(); privateChatMessage(name, who); });
      $('[data-mention-player]', card)?.addEventListener('click', () => { hide(); insert(name); });
      const status = $('small', card);
      captureApi('/api/users/' + id(who) + '/profile').then(answer => {
        if (!status.isConnected) return;
        const player = answer.value;
        if (!answer.ok) { status.textContent = answer.error; return; }
        $('[data-chat-identity]', card).innerHTML = mentionIdentity({
          name: player.username || name, allianceTag: player.alliance?.tag, rank: player.ranks?.total,
          avatar: player.avatar, badges: player.badges, staffBadge: player.staffBadge
        }, true);
        status.textContent = [
          player.scores?.total != null ? t('social.points') + ' ' + formatNumber(player.scores.total) : '',
          player.onVacation ? t('social.on_vacation') : ''
        ].filter(Boolean).join(' · ');
        card.style.top = Math.max(0, Math.min(card.offsetTop, room.clientHeight - card.offsetHeight - 4)) + 'px';
      });
    }
    const trigger = '[data-chat-player]';
    log.addEventListener('pointerover', event => {
      const target = event.target.closest(trigger);
      if (!target || target.contains(event.relatedTarget) || event.pointerType !== 'mouse' || card.contains(document.activeElement)) return;
      clearTimeout(timer);
      timer = setTimeout(() => show(target), 250);
    });
    function leave() {
      clearTimeout(timer);
      if (!card.contains(document.activeElement) && !document.activeElement?.closest(trigger)) timer = setTimeout(hide, 320);
    }
    log.addEventListener('pointerout', event => {
      const target = event.target.closest(trigger);
      if (target && !target.contains(event.relatedTarget)) leave();
    });
    card.addEventListener('pointerenter', () => clearTimeout(timer));
    card.addEventListener('pointerleave', leave);
    log.addEventListener('focusin', event => {
      const target = event.target.closest(trigger);
      if (target) show(target);
    });
    function activate(event) {
      const target = event.target.closest(trigger);
      if (!target) return;
      show(target);
      $('a', card).focus({ preventScroll: true });
    }
    log.addEventListener('click', activate);
    function dismiss() {
      current?.focus({ preventScroll: true });
      hide();
    }
    card.addEventListener('click', event => { if (event.target.closest('[data-dismiss-card]')) dismiss(); });
    room.addEventListener('keydown', event => {
      if (event.key === 'Escape' && current) { event.stopPropagation(); dismiss(); }
      else if (['Enter', ' '].includes(event.key) && event.target.matches('[data-mention][data-chat-player]')) {
        event.preventDefault();
        activate(event);
      }
    });
    room.addEventListener('focusout', event => {
      if (!card.contains(event.relatedTarget) && event.relatedTarget !== current) hide();
    });
    log.parentElement.addEventListener('scroll', hide);

    // Rebuild from visible authors after history, socket, removal or channel
    // changes. Unmatched handles stay text and never trigger a directory lookup.
    new MutationObserver(changes => {
      // Reaction changes and quote previews do not alter the player roster.
      if (changes.every(change => change.target.closest?.('.chat-reactions, .chat-quote'))) return;
      if (!current?.isConnected) hide();
      people = new Map();
      for (const author of $$('.chat-meta [data-chat-player]', log).reverse()) {
        const name = $('bdi', author).textContent;
        const key = name.toLowerCase();
        if (!people.has(key) && /^[a-z0-9_-]{3,32}$/i.test(name)) people.set(key, { name, id: author.dataset.chatPlayer });
      }
      for (const span of $$('[data-mention]', log)) {
        const key = span.dataset.mention;
        const who = key === me.username?.toLowerCase() ? me.id : people.get(key)?.id;
        if (who) {
          span.dataset.chatPlayer = who;
          span.tabIndex = 0;
          span.setAttribute('role', 'button');
          span.setAttribute('aria-controls', card.id);
          span.setAttribute('aria-expanded', String(span === current));
        } else {
          for (const attr of ['data-chat-player', 'tabindex', 'role', 'aria-controls', 'aria-expanded']) span.removeAttribute(attr);
        }
      }
      if (!menu.hidden && selected < 0) suggest();
    }).observe(log, { childList: true, subtree: true });
  }
