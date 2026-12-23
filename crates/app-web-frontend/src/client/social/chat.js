  // --- Chat ------------------------------------------------------------------------

  const CHAT_PAGE = 50;
  /** Older lines leave the page, so that a long evening does not slow it down. */
  const CHAT_KEPT = 300;

  function muteText(mute) {
    const until = mute.until ? t('social.chat.muted_until', { time: formatDateTime(unixOf(mute.until) * 1000) }) : t('social.chat.muted');
    return mute.reason ? `${until} ${t('shell.error.account_banned_reason', { reason: mute.reason })}` : until;
  }

  async function loadChat(root) {
    const reload = () => loadChat(root);
    loading(root, t('gameplay.loading'));
    let channels; let me;
    try { [channels, me] = await Promise.all([api('/api/chat/channels'), api('/api/users/me')]); }
    catch (error) { return failure(root, error, reload); }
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
    const atEnd = () => scroll.scrollHeight - scroll.scrollTop - scroll.clientHeight < 60;
    const toEnd = () => { scroll.scrollTop = scroll.scrollHeight; };
    const known = (line) => $$('[data-line]', log).some((node) => node.dataset.line === String(line));

    function lineHtml(line) {
      const isMine = String(line.authorId) === String(me.id);
      const name = line.author || t('social.deleted_player');
      const tools = isMine || !line.author ? '' : `<span class="line-tools"><button type="button" class="tool" data-report-line="${escapeHtml(line.id)}" title="${escapeHtml(t('social.report.open'))}" aria-label="${escapeHtml(t('social.chat.report_line', { name }))}">${icon('flag')}</button><button type="button" class="tool" data-block-author="${escapeHtml(line.author)}" title="${escapeHtml(t('social.block.open'))}" aria-label="${escapeHtml(t('social.block.title', { name }))}">${icon('block')}</button></span>`;
      return `<li class="chat-line${isMine ? ' is-mine' : ''}" data-line="${escapeHtml(line.id)}" data-author="${escapeHtml(line.authorId ?? '')}"><div class="chat-meta">${playerLink(line.authorId, line.author)} <small>${escapeHtml(shortOf(line.sentAt))}</small></div><p dir="auto">${escapeHtml(line.text)}</p>${tools}</li>`;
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
      $('[type="submit"]', form).disabled = Boolean(current.mute);
      feedback(form, current.mute ? muteText(current.mute) : '', Boolean(current.mute));
    }

    async function draw() {
      const channel = current;
      log.setAttribute('aria-live', 'off');
      loading(log, t('gameplay.loading'));
      drawForm();
      try {
        const history = await api(`/api/chat/channels/${id(channel.id)}/lines?limit=${CHAT_PAGE}`);
        if (channel !== current) return;
        log.innerHTML = `${history.lines.length ? '' : emptyState(t('social.chat.empty'))}<ol class="chat-lines">${history.lines.map(lineHtml).join('')}</ol>`;
        older.hidden = !history.hasMore;
        finish(log);
        toEnd();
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
      if (!same) { root.dataset.channel = current.id; stop?.(); return loadChat(root); }
      channels = answer.value;
      current = channels.find((channel) => channel.id === current.id);
      drawForm();
    }

    wireTabs($('.tabs', root), (tab) => {
      const next = channels.find((channel) => String(channel.id) === tab.dataset.channel);
      if (!next || next === current) return;
      current = next;
      root.dataset.channel = next.id;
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
      const text = input.value.trim();
      if (!text) return input.focus();
      withButtonLock($('[type="submit"]', form), async () => {
        feedback(form, '');
        try {
          const { line } = await send(`/api/chat/channels/${id(current.id)}/lines`, keys.sign({ text }));
          keys.done();
          if (input.value.trim() === text) input.value = '';
          add([line]);
          toEnd();
        } catch (error) {
          if (error.answer?.mute) { current.mute = error.answer.mute; drawForm(); } else feedback(form, reasonOf(error), true);
        }
        input.focus();
      });
    });

    root._chatStop?.();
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
    finish(root);
    await draw();
  }

