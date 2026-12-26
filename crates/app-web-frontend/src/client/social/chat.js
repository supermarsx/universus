  // --- Chat ------------------------------------------------------------------------

  const CHAT_PAGE = 50;
  /** Older lines leave the page, so that a long evening does not slow it down. */
  const CHAT_KEPT = 300;

  function muteText(mute) {
    const until = mute.until ? t('social.chat.muted_until', { time: formatDateTime(unixOf(mute.until) * 1000) }) : t('social.chat.muted');
    return mute.reason ? `${until} ${t('shell.error.account_banned_reason', { reason: mute.reason })}` : until;
  }

  async function loadChat(root, drafts = new Map()) {
    root._chatStop?.();
    const reload = () => loadChat(root, drafts);
    loading(root, t('gameplay.loading'));
    let channels; let me;
    try { [channels, me] = await Promise.all([api('/api/chat/channels'), api('/api/users/me')]); }
    catch (error) { return failure(root, error, reload); }
    if (!root.isConnected) return;
    if (!channels.length) {
      root.innerHTML = `<section class="panel">${emptyState(t('social.chat.none'))}</section>`;
      return finish(root);
    }
    const keys = orderKeys();
    const wanted = root.dataset.channel || query().get('channel');
    let current = channels.find((channel) => String(channel.id) === wanted || channel.kind === wanted) || channels[0];
    const channelName = (channel) => named(`social.chat.channel_${channel.kind}`, channel.kind);
    root.innerHTML = `<div class="chat"><div class="tabs" role="tablist" aria-label="${escapeHtml(t('social.chat.channels'))}">${channels.map((channel) => `<button type="button" class="tab" role="tab" id="channel-${escapeHtml(channel.id)}" aria-controls="chat-room" aria-selected="${channel === current}" data-channel="${escapeHtml(channel.id)}">${escapeHtml(channelName(channel))} <span class="new-dot" data-new hidden><span class="sr-only">${escapeHtml(t('social.chat.new_lines'))}</span></span></button>`).join('')}</div>
      <section class="panel chat-room" id="chat-room" role="tabpanel" aria-labelledby="channel-${escapeHtml(current.id)}"><div class="chat-scroll" tabindex="0" role="region" aria-label="${escapeHtml(t('social.chat.lines'))}"><button type="button" class="secondary compact-button" data-older hidden>${escapeHtml(t('social.older'))}</button><div class="chat-log" role="log" aria-live="polite" aria-relevant="additions"></div></div>
      <form method="post" id="chat-form" class="chat-form" novalidate><label class="sr-only" for="chat-text">${escapeHtml(t('social.chat.your_line'))}</label><input id="chat-text" name="text" autocomplete="off" placeholder="${escapeHtml(t('social.chat.your_line'))}" required><button type="submit">${escapeHtml(t('social.chat.send'))}</button><p class="form-feedback" role="status"></p></form></section></div>`;
    const log = $('.chat-log', root);
    const scroll = $('.chat-scroll', root);
    const form = $('#chat-form', root);
    const older = $('[data-older]', root);
    const input = form.elements.text;
    wireChatMentions(log, input, me);
    const restoreDraft = () => {
      root.dataset.channel = current.id;
      input.value = drafts.get(current.id) || '';
      const full = root.closest('.chat-popup')?.querySelector('a');
      if (full) full.href = '/chat?channel=' + id(current.id);
    };
    restoreDraft();
    input.addEventListener('input', () => drafts.set(current.id, input.value));
    const atEnd = () => scroll.scrollHeight - scroll.scrollTop - scroll.clientHeight < 60;
    const toEnd = () => { if (floatingChat.follows()) scroll.scrollTop = scroll.scrollHeight; };
    const known = (line) => $$('[data-line]', log).some((node) => node.dataset.line === String(line));

    function lineHtml(line) {
      const isMine = String(line.authorId) === String(me.id);
      const name = line.author || t('social.deleted_player');
      const tools = isMine || !line.author ? '' : `<span class="line-tools"><button type="button" class="tool" data-report-line="${escapeHtml(line.id)}"${tipText(t('social.report.open'))} aria-label="${escapeHtml(t('social.chat.report_line', { name }))}">${icon('flag')}</button><button type="button" class="tool" data-block-author="${escapeHtml(line.author)}"${tipText(t('social.block.open'))} aria-label="${escapeHtml(t('social.block.title', { name }))}">${icon('block')}</button></span>`;
      return `<li class="chat-line${isMine ? ' is-mine' : ''}" data-line="${escapeHtml(line.id)}" data-author="${escapeHtml(line.authorId ?? '')}"><div class="chat-meta">${chatAuthor(line.authorId, line.author)} <small>${escapeHtml(shortOf(line.sentAt))}</small></div><p dir="auto">${chatText(line.text, me.username)}</p>${tools}</li>`;
    }
    function add(lines) {
      const follows = atEnd();
      const fresh = lines.filter((line) => !known(line.id));
      if (!fresh.length) return;
      $('.empty-state', log)?.remove();
      $('.chat-lines', log)?.insertAdjacentHTML('beforeend', fresh.map(lineHtml).join(''));
      if (follows) {
        const kept = $$('[data-line]', log);
        kept.slice(0, Math.max(0, kept.length - CHAT_KEPT)).forEach((node) => node.remove());
        if (kept.length > CHAT_KEPT) older.hidden = false;
        toEnd();
      }
    }

    /** Whether the player may write, and if not, why. */
    function drawForm() {
      const input = form.elements.text;
      input.maxLength = numeric(current.maxLength) || 500;
      input.disabled = Boolean(current.mute);
      refuse($('[type="submit"]', form), current.mute ? muteText(current.mute) : '');
      feedback(form, current.mute ? muteText(current.mute) : '', Boolean(current.mute));
    }

    async function draw() {
      const channel = current;
      log.setAttribute('aria-live', 'off');
      loading(log, t('gameplay.loading'));
      drawForm();
      try {
        const history = await api(`/api/chat/channels/${id(channel.id)}/lines?limit=${CHAT_PAGE}`, { method: 'GET' });
        if (channel !== current) return;
        log.innerHTML = `${history.lines.length ? '' : emptyState(t('social.chat.empty'))}<ol class="chat-lines">${history.lines.map(lineHtml).join('')}</ol>`;
        older.hidden = !history.hasMore;
        finish(log);
        await floatingChat.ready();
        if (channel === current && root.isConnected) toEnd();
        window.setTimeout(() => log.setAttribute('aria-live', 'polite'), 0);
      } catch (error) { if (channel === current) failure(log, error, draw); }
    }

    async function catchUp() {
      const channel = current;
      const last = $$('[data-line]', log).at(-1)?.dataset.line;
      if (!last) return draw();
      const answer = await captureApi(`/api/chat/channels/${id(channel.id)}/lines?after=${id(last)}&limit=${CHAT_PAGE}`);
      if (!answer.ok || channel !== current) return;
      if (answer.value.hasMore) return draw();
      add(answer.value.lines);
    }

    /** After joining or leaving an alliance, or a new mute. */
    async function drawChannels() {
      const answer = await captureApi('/api/chat/channels');
      if (!answer.ok || !root.isConnected) return;
      const same = answer.value.map((channel) => channel.id).join() === channels.map((channel) => channel.id).join();
      if (!same) return reload();
      channels = answer.value;
      current = channels.find((channel) => channel.id === current.id);
      drawForm();
    }

    wireTabs($('.tabs', root), (tab) => {
      const next = channels.find((channel) => String(channel.id) === tab.dataset.channel);
      if (!next || next === current) return;
      current = next;
      restoreDraft();
      $('[data-new]', tab).hidden = true;
      $('#chat-room', root).setAttribute('aria-labelledby', tab.id);
      delete log.dataset.loaded;
      draw();
    });
    older.addEventListener('click', () => withButtonLock(older, async () => {
      const first = $('[data-line]', log);
      const channel = current;
      if (!first) return;
      try {
        const history = await api(`/api/chat/channels/${id(channel.id)}/lines?before=${id(first.dataset.line)}&limit=${CHAT_PAGE}`);
        if (channel !== current) return;
        const height = scroll.scrollHeight;
        log.setAttribute('aria-live', 'off');
        first.insertAdjacentHTML('beforebegin', history.lines.map(lineHtml).join(''));
        scroll.scrollTop += scroll.scrollHeight - height;
        older.hidden = !history.hasMore;
        window.setTimeout(() => log.setAttribute('aria-live', 'polite'), 0);
      } catch (error) { tellRefusal(error, 'chat'); }
    }));
    log.addEventListener('click', (event) => {
      const button = event.target.closest('[data-report-line], [data-block-author]');
      if (!button) return;
      if (button.dataset.reportLine) return openReport({ title: t('social.report.line_title'), address: `/api/chat/lines/${id(button.dataset.reportLine)}/report` });
      const { author } = button.closest('[data-line]').dataset;
      // The server sends no more of them; what is on the screen goes now.
      openBlock(button.dataset.blockAuthor, (block) => {
        if (block.scope !== 'messages') $$('[data-line]', log).filter((node) => node.dataset.author === author).forEach((node) => node.remove());
      });
    });
    form.addEventListener('submit', (event) => {
      event.preventDefault();
      const input = form.elements.text;
      const channel = current;
      const text = input.value.trim();
      if (!text) return input.focus();
      withButtonLock($('[type="submit"]', form), async () => {
        feedback(form, '');
        try {
          const { line } = await send(`/api/chat/channels/${id(channel.id)}/lines`, keys.sign({ text }));
          keys.done();
          if (drafts.get(channel.id)?.trim() === text) drafts.delete(channel.id);
          if (!root.isConnected || channel.id !== current.id) return;
          if (input.value.trim() === text) input.value = '';
          add([line]);
          toEnd();
        } catch (error) {
          if (!root.isConnected || channel.id !== current.id) return;
          if (error.answer?.mute) { current.mute = error.answer.mute; drawForm(); } else feedback(form, reasonOf(error), true);
        }
        input.focus();
      });
    });

    const stop = root._chatStop = realtime.on((event) => {
      if (!root.isConnected) return stop();
      if (event.type === 'resync') { drawChannels(); return catchUp(); }
      const { eventType: type = '', payload = {} } = event.data || {};
      const isHere = String(payload.channelId) === String(current.id);
      if (type === 'chat.line') {
        if (isHere) add([payload]);
        else $$('[data-channel]', root).filter((tab) => tab.dataset.channel === String(payload.channelId)).forEach((tab) => { $('[data-new]', tab).hidden = false; });
      } else if (type === 'chat.deleted') $$('[data-line]', log).filter((node) => node.dataset.line === String(payload.lineId)).forEach((node) => node.remove());
      else if (type === 'chat.changed' && isHere) catchUp();
      else if (['chat.mute_changed', 'alliance.membership_changed'].includes(type)) drawChannels();
    });
    if (root.dataset.view === 'chat') whenLeft(root, stop);
    finish(root);
    await draw();
  }

  // One shell per document. Only the small unread listener runs while closed.
  // Never leave a second set of room controls beside the full Chat page.
  const floatingChat = (() => {
    let dock;
    let room;
    let stop;
    let look;
    let generation = 0;
    let preferences;
    let channel = '';
    const drafts = new Map();

    function close(refocus = false) {
      if (!room) return;
      channel = room.dataset.channel || channel;
      room._chatStop?.();
      room.remove();
      room = null;
      const button = $('.chat-bubble', dock);
      $('.chat-popup', dock).hidden = true;
      button.setAttribute('aria-expanded', 'false');
      button.hidden = false;
      if (refocus) button.focus({ preventScroll: true });
    }

    function open() {
      if (room) return;
      const popup = $('.chat-popup', dock);
      const button = $('.chat-bubble', dock);
      button.hidden = true;
      button.setAttribute('aria-expanded', 'true');
      $('[data-new]', button).hidden = true;
      popup.hidden = false;
      room = document.createElement('div');
      room.className = 'chat-compact';
      room.dataset.channel = channel;
      popup.append(room);
      $('[data-fold]', popup).focus({ preventScroll: true });
      loadChat(room, drafts);
    }

    function mount() {
      dock = document.createElement('aside');
      dock.className = 'chat-dock';
      dock.setAttribute('aria-label', t('account.look.chat'));
      dock.innerHTML = `<button type="button" class="chat-bubble" aria-controls="chat-popup" aria-expanded="false"${tipText(t('social.chat.open'))}>${icon('chat')}<span class="sr-only">${escapeHtml(t('social.chat.open'))}</span><span class="new-dot" data-new hidden><span class="sr-only">${escapeHtml(t('social.chat.new_lines'))}</span></span></button>
        <section class="chat-popup" id="chat-popup" aria-labelledby="chat-caption" hidden>
          <div class="chat-caption"><h2 id="chat-caption">${icon('chat')}${escapeHtml(t('page.chat'))}</h2>
          <a href="/chat">${escapeHtml(t('social.chat.full'))}</a>
          <button type="button" class="tool" data-fold aria-label="${escapeHtml(t('shell.close'))}"${tipText(t('shell.close'))}>${icon('close')}</button></div>
        </section>`;
      $('.chat-bubble', dock).addEventListener('click', open);
      $('[data-fold]', dock).addEventListener('click', () => close(true));
      dock.addEventListener('keydown', (event) => {
        if (room && event.key === 'Escape') { event.preventDefault(); close(true); }
      });
      document.body.append(dock);
      stop = realtime.on((event) => {
        const type = event.data?.eventType;
        if (room || !look.chatUnread || type !== 'chat.line') return;
        $('[data-new]', dock).hidden = false;
      });
    }

    function remove() {
      if (!dock) return;
      close();
      stop();
      dock.remove();
      dock = null;
    }

    function draw() {
      if (!look?.chatAllowed || !look.floatingChat || meta('staff-view') || signedOut) {
        remove();
        drafts.clear();
        channel = '';
        return;
      }
      if ($('#content [data-view="chat"]')) return remove();
      if (!dock) mount();
      dock.dataset.side = look.chatPosition === 'left' ? 'left' : 'right';
      if (!look.chatUnread) $('[data-new]', dock).hidden = true;
    }

    function apply(value) {
      generation++;
      look = value;
      draw();
    }

    async function read() {
      const turn = ++generation;
      const answer = await captureApi('/api/themes/current', { fresh: true });
      if (turn === generation && answer.ok) apply(answer.value);
    }

    function start() {
      if (meta('staff-view')) return;
      const observer = new MutationObserver(draw);
      observer.observe(document.body, { attributes: true, attributeFilter: ['data-page'] });
      const outside = (event) => {
        if (room && !dock.contains(event.target) && !event.target.closest('dialog')) close();
      };
      const keyboard = () => {
        const seen = window.visualViewport;
        if (!dock || !seen) return;
        const hidden = window.innerHeight - seen.height - seen.offsetTop;
        dock.style.setProperty('--chat-keyboard', seen.scale < 1.05 && hidden > 120 ? Math.round(hidden) + 'px' : '0px');
      };
      document.addEventListener('pointerdown', outside);
      document.addEventListener('focusin', outside);
      window.visualViewport?.addEventListener('resize', keyboard);
      window.visualViewport?.addEventListener('scroll', keyboard);
      const sync = realtime.on((event) => { if (event.type === 'resync') read(); });
      signedOutHandlers.add(() => {
        observer.disconnect();
        sync();
        document.removeEventListener('pointerdown', outside);
        document.removeEventListener('focusin', outside);
        window.visualViewport?.removeEventListener('resize', keyboard);
        window.visualViewport?.removeEventListener('scroll', keyboard);
        apply(null);
      });
      preferences = read();
    }

    return { start, apply, ready: () => preferences, follows: () => look?.chatAutoScrollAllowed !== false && look?.chatAutoScroll !== false };
  })();
