  // --- Chat ------------------------------------------------------------------------

  // Requests are ordinary editable messages. They never dispatch a fleet or transfer stock.
  const allianceCommands = {
    support: () => t('social.chat.support'),
    reinforce: () => t('social.chat.reinforce'),
    resources: () => t('social.chat.resources'),
    coords: () => t('social.chat.coords')
  };
  const allianceCommand = text => /^\/(support|reinforce|resources|coords)(?=\s|$)/i.exec(text)?.[1].toLowerCase();

  function allianceChatText(text, mine) {
    const command = allianceCommand(text);
    if (!command) return chatText(text, mine);
    const content = text.slice(command.length + 1).trim();
    const match = /^\[([1-9]\d{0,3}):([1-9]\d{0,3}):([1-9]\d{0,2})\](?=\s|$)/.exec(content);
    const parts = ['<strong class="alliance-command">' + escapeHtml(allianceCommands[command]()) + '</strong>'];
    let note = content;
    if (match) {
      const [token, galaxy, system, position] = match;
      parts.push(galaxyLink({ galaxy, system, position }));
      note = content.slice(token.length).trim();
    }
    const good = command === 'resources' && /^\[(metal|crystal|deuterium):([1-9]\d{0,14})\](?=\s|$)/.exec(note);
    if (good) {
      parts.push(amountOf({ resource: good[1], amount: Number(good[2]) }));
      note = note.slice(good[0].length).trim();
    }
    if (note) parts.push(chatText(note, mine));
    return parts.join(' ');
  }

  function wireAllianceRequests(root, input, current) {
    const bar = document.createElement('div');
    bar.className = 'chat-alliance-bar';
    bar.innerHTML = `<span>${icon('alliance')}${escapeHtml(t('social.chat.members'))}</span>
      <button type="button" class="secondary compact-button" aria-haspopup="dialog" data-alliance-request>${icon('plus')}${escapeHtml(t('social.chat.request'))}</button>`;
    input.form.prepend(bar);
    const button = $('button', bar);
    const enabled = () => current().kind === 'alliance' && !current().mute && !input.disabled;
    button.addEventListener('click', () => withButtonLock(button, async () => {
      if (!enabled()) return;
      const room = current().id;
      const active = () => input.isConnected && current().id === room && enabled();
      try {
        const { planets, planet } = await chosenPlanet(root);
        if (!active()) return;
        const commands = Object.entries(allianceCommands).map(([key, label]) => [key, label() + ' · /' + key]);
        formDialog({
          title: t('social.chat.request'), text: t('social.chat.request_hint'), submit: t('commerce.trade.insert'),
          fields: choiceHtml({ fieldId: 'aid-type', name: 'command', label: t('social.chat.request'), value: allianceCommand(input.value.trim()) || 'support', options: commands })
            + planetChoice('aid-planet', planets, planet)
            + `<div data-aid-stock><div class="field-grid">${choiceHtml({ fieldId: 'aid-good', name: 'resource', label: t('social.market.wanted'), options: goodsOptions() })}${fieldHtml({ fieldId: 'aid-count', name: 'amount', label: t('social.amount'), kind: 'number', more: 'min="1" max="999999999999999" step="1" inputmode="numeric"' })}</div></div>`,
          opened(form) {
            const refresh = () => {
              const hidden = form.elements.command.value !== 'resources';
              $('[data-aid-stock]', form).hidden = hidden;
              form.elements.resource.disabled = form.elements.amount.disabled = hidden;
            };
            form.elements.command.addEventListener('change', refresh);
            refresh();
          },
          task(fields) {
            if (!active()) throw new Error(t('social.chat.alliance_only'));
            const target = planets.find(item => String(item.id) === fields.from.value);
            const kind = fields.command.value;
            const request = ['/' + kind, place(target)];
            if (kind === 'resources') {
              const count = Number(fields.amount.value);
              if (!Number.isSafeInteger(count) || count < 1 || count >= 1e15) return false;
              request.push(`[${fields.resource.value}:${count}]`);
            }
            const existing = input.value.trim();
            const note = allianceCommand(existing) ? existing.replace(/^\/\w+\s*(?:\[\d+:\d+:\d+\]\s*)?(?:\[(?:metal|crystal|deuterium):\d+\]\s*)?/, '') : existing;
            const value = request.join(' ') + ' ' + note;
            if (value.length > input.maxLength) throw new Error(t('commerce.trade.full'));
            input.value = value;
            input.dispatchEvent(new Event('input', { bubbles: true }));
            window.setTimeout(() => { if (active()) input.focus(); }, 0);
          }
        });
      } catch (error) { if (active()) tellRefusal(error); }
    }));
    return () => { bar.hidden = !enabled(); };
  }

  function muteText(mute) {
    const until = mute.until ? t('social.chat.muted_until', { time: formatDateTime(unixOf(mute.until) * 1000) }) : t('social.chat.muted');
    return mute.reason ? `${until} ${t('shell.error.account_banned_reason', { reason: mute.reason })}` : until;
  }

  // Read state belongs to this signed-in document, shared between both chat
  // views. Remember IDs only. Never count the history request as new traffic.
  const chatUnread = (() => {
    const seen = new Set();
    const pending = new Map();
    let globalId, userId;
    function remember(value) {
      const key = String(value);
      if (seen.has(key)) return false;
      seen.add(key);
      if (seen.size > 512) seen.delete(seen.values().next().value);
      return true;
    }
    function configure(channels, me) {
      userId = String(me.id);
      globalId = String(channels.find(c => c.kind === 'global')?.id);
      for (const [id, line] of pending) {
        if (line.author === userId || !channels.some(c => String(c.id) === line.channel)) pending.delete(id);
      }
    }
    function incoming(line) {
      if (line.id == null || line.channelId == null || !remember(line.id)) return;
      const author = String(line.authorId);
      if (author === userId) return;
      pending.set(String(line.id), { channel: String(line.channelId), author });
      if (pending.size > 512) pending.delete(pending.keys().next().value);
    }
    function remove(id) { remember(id); pending.delete(String(id)); }
    function mute(author) {
      for (const [key, line] of pending) if (line.author === String(author)) pending.delete(key);
    }
    function read(id) {
      for (const [key, line] of pending) if (line.channel === String(id)) pending.delete(key);
    }
    function paint(node, channel, globalOnly = false) {
      const bubble = channel == null;
      const target = bubble ? globalId : String(channel);
      let count = 0;
      for (const line of pending.values()) if (line.channel === target) count++;
      const numbered = target === globalId && count > 0;
      const hidden = !(bubble && !globalOnly ? pending.size : count);
      const value = numbered ? (count > 99 ? '99+' : formatNumber(count)) : '';
      if (node.hidden === hidden && node.dataset.count === value) return;
      node.dataset.count = value;
      node.hidden = hidden;
      node.classList.toggle('has-count', numbered);
      node.textContent = value;
      const label = document.createElement('span');
      label.className = 'sr-only';
      label.textContent = (numbered ? ' ' + t('social.chat.channel_global') + ' · ' : '') + t('social.chat.new_lines');
      node.append(label);
    }
    function reset() { seen.clear(); pending.clear(); globalId = userId = undefined; }
    return { configure, incoming, remove, mute, read, paint, remember, reset, ready: () => userId != null };
  })();

  // Reserve invocations even if this channel has no bot or the feature was
  // switched off mid-draft. A private question must never fall back to /lines.
  function helpBotQuestion(text) {
    const match = /^\s*[@/]helpbot\b[\s,:-]*/i.exec(text);
    if (match) return text.slice(match[0].length).trim();
    return /[@/]helpbot\b/i.test(text) ? '' : null;
  }

  function helpBotReply(reply) {
    const answer = typeof reply?.answer === 'string' ? reply.answer.trim() : '';
    const chapter = reply?.chapter;
    const guide = answer && typeof chapter === 'string' && /^[a-z0-9][a-z0-9_-]*$/.test(chapter)
      && typeof reply.title === 'string' && reply.title.trim()
      ? `<a href="/help/${chapter}">${escapeHtml(reply.title)}</a>` : '';
    return `<strong>${escapeHtml(t('social.chat.bot_private'))}</strong><p dir="auto">${escapeHtml(answer || t('social.chat.bot_unknown'))}</p>${guide}`;
  }

  function wireHelpBot(form, input, current) {
    form.insertAdjacentHTML('afterbegin', `<div class="chat-helpbot" hidden>
      <div><button type="button" class="secondary compact-button" data-ask-bot aria-describedby="bot-privacy">@HelpBot</button>
        <span id="bot-privacy">${escapeHtml(t('social.chat.bot_privacy'))}</span></div>
      <aside hidden><div role="status" aria-live="polite"></div>
        <button type="button" class="tool" data-close-bot aria-label="${escapeHtml(t('shell.close'))}">${icon('close')}</button></aside>
      </div>`);
    const panel = $('.chat-helpbot', form);
    const result = $('aside', panel);
    const body = $('[role="status"]', result);
    const ask = $('[data-ask-bot]', panel);
    const sendButton = $('[type="submit"]', form);
    const limit = () => current().kind === 'help' ? numeric(current().helpBotMaxChars) || 0 : 0;
    let generation = 0;
    function clear() {
      generation++;
      body.replaceChildren();
      result.hidden = true;
    }
    function label() {
      const asking = limit() > 0 && helpBotQuestion(input.value) !== null;
      sendButton.textContent = t(asking ? 'social.chat.bot_ask' : 'social.chat.send');
      input.maxLength = asking ? Math.max(limit() + 16, numeric(current().maxLength) || 500) : numeric(current().maxLength) || 500;
    }
    input.addEventListener('input', label);
    ask.addEventListener('click', () => {
      if (helpBotQuestion(input.value) === null) input.value = '@HelpBot ' + input.value;
      input.dispatchEvent(new Event('input', { bubbles: true }));
      input.focus();
      input.setSelectionRange(input.value.length, input.value.length);
    });
    $('[data-close-bot]', panel).addEventListener('click', () => { clear(); input.focus(); });
    function refresh() {
      clear();
      panel.hidden = limit() <= 0;
      ask.disabled = input.disabled;
      label();
    }
    async function submit(channel, question) {
      if (channel !== current() || limit() <= 0 || input.disabled) throw new Error(t('social.chat.bot_disabled'));
      if (!question || Array.from(question).length > limit()) {
        feedback(form, t('social.chat.bot_length', { count: limit() }), true);
        return false;
      }
      const ticket = ++generation;
      result.hidden = false;
      body.textContent = t('gameplay.loading');
      try {
        const reply = await send(`/api/chat/channels/${id(channel.id)}/helpbot`, { question, locale: document.documentElement.lang });
        if (generation !== ticket || current() !== channel || !form.isConnected) return false;
        body.innerHTML = helpBotReply(reply);
        return !!reply?.answer;
      } catch (error) {
        if (generation === ticket) clear();
        throw error;
      }
    }
    return { refresh, submit, label };
  }

  async function loadChat(root, drafts = new Map()) {
    root._chatStop?.();
    const reload = () => loadChat(root, drafts);
    loading(root, t('gameplay.loading'));
    let channels; let me;
    try { [channels, me] = await Promise.all([api('/api/chat/channels'), api('/api/users/me')]); }
    catch (error) { return failure(root, error, reload); }
    if (!root.isConnected) return;
    chatUnread.configure(channels, me);
    if (!channels.length) {
      root.innerHTML = `<section class="panel">${emptyState(t('social.chat.none'))}</section>`;
      return finish(root);
    }
    const keys = orderKeys();
    const wanted = root.dataset.channel || query().get('channel');
    let current = channels.find((channel) => String(channel.id) === wanted || channel.kind === wanted);
    // Never open a public composer in place of a private room that disappeared.
    if (wanted && !current) {
      for (const key of drafts.keys()) {
        if (!channels.some(channel => channel.id === key)) drafts.delete(key);
      }
      root.innerHTML = `<section class="panel"><p role="status">${escapeHtml(t('social.chat.unavailable'))}</p><button type="button" class="secondary">${escapeHtml(t('social.chat.channels'))}</button></section>`;
      $('button', root).addEventListener('click', () => { root.dataset.channel = channels[0].id; reload(); });
      return finish(root);
    }
    current ||= channels[0];
    const channelSymbols = new Map([['global', 'galaxy'], ['trade', 'swap'], ['alliance', 'alliance'], ['help', 'help']]);
    const channelName = (channel) => named(`social.chat.channel_${channel.kind}`, channel.kind);
    root.innerHTML = `<div class="chat"><div class="tabs" role="tablist" aria-label="${escapeHtml(t('social.chat.channels'))}">${channels.map((channel) => `<button type="button" class="tab" role="tab" id="channel-${escapeHtml(channel.id)}" aria-controls="chat-room" aria-selected="${channel === current}" data-channel="${escapeHtml(channel.id)}"><span class="chat-kind" aria-hidden="true">${icon(channelSymbols.get(channel.kind) ?? 'chat')}</span>${escapeHtml(channelName(channel))} <span class="new-dot" data-new hidden><span class="sr-only">${escapeHtml(t('social.chat.new_lines'))}</span></span></button>`).join('')}</div>
      <section class="panel chat-room" id="chat-room" role="tabpanel" aria-labelledby="channel-${escapeHtml(current.id)}"><div class="chat-scroll" tabindex="0" role="region" aria-label="${escapeHtml(t('social.chat.lines'))}"><button type="button" class="secondary compact-button" data-older hidden>${escapeHtml(t('social.older'))}</button><div class="chat-log" role="log" aria-live="polite" aria-relevant="additions"></div></div>
      <form method="post" id="chat-form" class="chat-form" novalidate><label class="sr-only" for="chat-text">${escapeHtml(t('social.chat.your_line'))}</label><input id="chat-text" name="text" autocomplete="off" placeholder="${escapeHtml(t('social.chat.your_line'))}" required><button type="submit">${escapeHtml(t('social.chat.send'))}</button><p class="form-feedback" role="status"></p></form></section></div>`;
    const log = $('.chat-log', root);
    const scroll = $('.chat-scroll', root);
    const form = $('#chat-form', root);
    const older = $('[data-older]', root);
    const input = form.elements.text;
    wireChatMentions(log, input, me);
    const actions = wireChatActions(root, log, input, () => current);
    const refreshTrade = wireChatTrade(root, input, () => current);
    const refreshRequests = wireAllianceRequests(root, input, () => current);
    const bot = wireHelpBot(form, input, () => current);
    const restoreDraft = () => {
      root.dataset.channel = current.id;
      actions.reset();
      input.value = drafts.get(current.id) || '';
      const full = root.closest('.chat-popup')?.querySelector('a');
      if (full) full.href = '/chat?channel=' + id(current.id);
    };
    restoreDraft();
    input.addEventListener('input', () => drafts.set(current.id, input.value));
    let reader, loadedChannel;
    const paintUnread = () => {
      for (const tab of $$('[data-channel]', root)) chatUnread.paint($('[data-new]', tab), tab.dataset.channel);
    };
    const markRead = () => {
      if (loadedChannel !== current.id || document.hidden || !log.isConnected ||
          scroll.scrollHeight - scroll.scrollTop - scroll.clientHeight >= 60) return;
      chatUnread.read(current.id);
      paintUnread();
    };
    paintUnread();
    scroll.addEventListener('scroll', markRead);
    document.addEventListener('visibilitychange', markRead);
    const toEnd = () => { if (floatingChat.follows()) scroll.scrollTop = scroll.scrollHeight; };
    const add = lines => reader?.append(lines);

    const lineHtml = line => chatLine(line, me, current);
    /** Whether the player may write, and if not, why. */
    function drawForm() {
      const input = form.elements.text;
      input.maxLength = numeric(current.maxLength) || 500;
      input.disabled = Boolean(current.mute);
      refreshTrade();
      refreshRequests();
      bot.refresh();
      refuse($('[type="submit"]', form), current.mute ? muteText(current.mute) : '');
      feedback(form, current.mute ? muteText(current.mute) : '', Boolean(current.mute));
    }

    async function draw() {
      const channel = current;
      reader?.stop();
      loadedChannel = undefined;
      const session = reader = chatHistory({ root, log, scroll, older, channel, lineHtml, toEnd,
        updateLine: (row, change) => updateChatBody(row, change, me, channel), expireTools: actions.expire });
      log.setAttribute('aria-live', 'off');
      loading(log, t('gameplay.loading'));
      drawForm();
      try {
        const history = await api(`/api/chat/channels/${id(channel.id)}/lines?limit=${CHAT_PAGE}`, { method: 'GET' });
        if (reader !== session || !log.isConnected) return;
        for (const line of history.lines) chatUnread.remember(line.id);
        session.loaded(history);
        finish(log);
        await floatingChat.ready();
        if (session === reader && log.isConnected) { loadedChannel = channel.id; toEnd(); markRead(); }
        window.setTimeout(() => { if (reader === session) log.setAttribute('aria-live', 'polite'); }, 0);
      } catch (error) { if (reader === session && log.isConnected) failure(log, error, draw); }
    }

    const catchUp = () => reader?.catchUp();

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
      if (root.dataset.view === 'chat') playerPaths.select('channel', current.id);
      restoreDraft();
      $('#chat-room', root).setAttribute('aria-labelledby', tab.id);
      delete log.dataset.loaded;
      draw();
    });
    log.addEventListener('click', (event) => {
      const own = event.target.closest('[data-edit-line], [data-delete-line]');
      if (own) return manageChatLine(own.closest('[data-line]'), current, own.hasAttribute('data-delete-line'), reader, actions);
      const button = event.target.closest('[data-report-line], [data-block-author]');
      if (!button) return;
      if (button.dataset.reportLine) return openReport({ title: t('social.report.line_title'), address: `/api/chat/lines/${id(button.dataset.reportLine)}/report` });
      const { author } = button.closest('[data-line]').dataset;
      openBlock(button.dataset.blockAuthor, undefined, author);
    });
    const onBlock = ({ detail: { playerId, scope, previousScope } }) => {
      if (!root.isConnected) return;
      if (scope === 'chat' || scope === 'all') {
        const reply = actions.target();
        if (reply && $(`[data-line="${Number(reply)}"]`, log)?.dataset.author === String(playerId)) actions.reset(reply);
        reader?.block(playerId);
        chatUnread.mute(playerId);
        paintUnread();
      } else if (previousScope === 'chat' || previousScope === 'all' || (!scope && !previousScope)) {
        draw();
      }
    };
    document.addEventListener('playerblockchange', onBlock);
    form.addEventListener('submit', (event) => {
      event.preventDefault();
      const input = form.elements.text;
      const channel = current;
      const text = input.value.trim();
      const replyToId = actions.target();
      if (!text) return input.focus();
      const question = helpBotQuestion(text);
      if (question !== null && (channel.kind !== 'help' || !(numeric(channel.helpBotMaxChars) > 0) || input.disabled)) {
        feedback(form, t('social.chat.bot_disabled'), true);
        return input.focus();
      }
      if (allianceCommand(text) && channel.kind !== 'alliance') {
        feedback(form, t('social.chat.alliance_only'), true);
        return input.focus();
      }
      withButtonLock($('[type="submit"]', form), async () => {
        feedback(form, '');
        try {
          if (question !== null) {
            if (await bot.submit(channel, question)) {
              if (drafts.get(channel.id)?.trim() === text) drafts.delete(channel.id);
              if (input.value.trim() === text) { input.value = ''; bot.label(); }
            }
            if (channel === current) input.focus();
            return;
          }
          const { line } = await send(`/api/chat/channels/${id(channel.id)}/lines`, keys.sign({ text, ...(replyToId ? { replyToId } : {}) }));
          keys.done();
          if (drafts.get(channel.id)?.trim() === text) drafts.delete(channel.id);
          if (!root.isConnected || channel.id !== current.id) return;
          if (input.value.trim() === text) input.value = '';
          actions.reset(replyToId);
          add([line]);
          toEnd();
        } catch (error) {
          if (!root.isConnected || channel.id !== current.id) return;
          if (error.answer?.mute) { current.mute = error.answer.mute; drawForm(); } else feedback(form, reasonOf(error), true);
        }
        input.focus();
      });
    });

    const unsubscribe = realtime.on((event) => {
      if (!root.isConnected) return stop();
      if (event.type === 'resync') { drawChannels(); return catchUp(); }
      const { eventType: type = '', payload = {} } = event.data || {};
      const isHere = String(payload.channelId) === String(current.id);
      if (type === 'chat.line') {
        chatUnread.incoming(payload);
        if (isHere) add([payload]);
        paintUnread();
        if (isHere) markRead();
      } else if (type === 'chat.edited' && isHere) {
        reader?.edit(payload);
      } else if (type === 'chat.deleted') {
        actions.reset(Number(payload.lineId));
        reader?.remove(payload.lineId);
        chatUnread.remove(payload.lineId);
        paintUnread();
      }
      else if (type === 'chat.reactions' && isHere) actions.refresh(payload.lineId);
      else if (type === 'chat.changed' && isHere) catchUp();
      else if (['chat.mute_changed', 'alliance.membership_changed'].includes(type)) drawChannels();
    });
    const stop = root._chatStop = () => {
      reader?.stop(); reader = null; actions.stop(); unsubscribe();
      document.removeEventListener('visibilitychange', markRead);
      document.removeEventListener('playerblockchange', onBlock);
    };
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
    let queued;
    let saving = false;
    let timer;
    let avoidNotices;
    // Page padding can outlast notices and says nothing about where they are.
    // Check the saved position, never the temporary displacement or the popup.
    function watchNotices(bubble) {
      const stack = $('#notices');
      if (!stack) return;
      let point;
      function place() {
        if (!point || bubble.hidden || !bubble.isConnected) return;
        bubble.style.removeProperty('--chat-shift');
        if (!stack.childElementCount || dock.hasAttribute('data-moving')) return;
        const bounds = dock.getBoundingClientRect();
        const box = stack.getBoundingClientRect();
        if (!box.width || !box.height) return;
        const width = bubble.offsetWidth, height = bubble.offsetHeight;
        const left = bounds.left + point[0] * (bounds.width - width) / 1000;
        const top = bounds.top + point[1] * (bounds.height - height) / 1000;
        if (left >= box.right || left + width <= box.left || top >= box.bottom || top + height <= box.top) return;
        const above = box.top - height - 8;
        const below = box.bottom + 8;
        const target = below + height <= bounds.bottom && (above < bounds.top || below - top < top - above)
          ? below : Math.max(bounds.top, above);
        bubble.style.setProperty('--chat-shift', target - top + 'px');
      }
      const sizes = new ResizeObserver(place);
      sizes.observe(stack);
      sizes.observe(dock);
      sizes.observe(bubble);
      const changes = new MutationObserver(place);
      changes.observe(stack, { childList: true, subtree: true, attributes: true, attributeFilter: ['class', 'style', 'hidden'] });
      avoidNotices = {
        at(position) { point = position; place(); },
        place,
        stop() { sizes.disconnect(); changes.disconnect(); }
      };
    }
    function locate(point) {
      if (!dock) return;
      const [x, y] = point || [look.chatPosition === 'left' ? 0 : 1000, 1000];
      dock.dataset.resizeCorner = (y >= 500 ? 'n' : 's') + (x >= 500 ? 'w' : 'e');
      dock.style.setProperty('--chat-x', x / 10 + '%');
      dock.style.setProperty('--chat-y', y / 10 + '%');
      avoidNotices?.at([x, y]);
    }

    // The corner furthest from the dock anchor always has room to grow.
    // Percent placement moves both edges, so only a fraction of each change
    // appears at that corner. Scale the gesture so it tracks the pointer.
    function resizeChat(width, height) {
      if (!dock) return;
      const scroll = room && $('.chat-scroll', room);
      const atEnd = scroll && scroll.scrollHeight - scroll.clientHeight - scroll.scrollTop < 3;
      const top = scroll?.getBoundingClientRect().top;
      const anchor = scroll && !atEnd && Array.from($('.chat-lines', scroll)?.children || [])
        .find(row => row.getBoundingClientRect().bottom > top);
      const offset = anchor && anchor.getBoundingClientRect().top - top;
      for (const [axis, value] of [['width', width], ['height', height]]) {
        const name = '--chat-' + axis;
        if (value) dock.style.setProperty(name, value + 'px');
        else dock.style.removeProperty(name);
      }
      if (atEnd) scroll.scrollTop = scroll.scrollHeight;
      else if (anchor) scroll.scrollTop += anchor.getBoundingClientRect().top - scroll.getBoundingClientRect().top - offset;
    }

    function remember(change) {
      Object.assign(look, change);
      queued = { ...queued, ...change };
      clearTimeout(timer);
      timer = setTimeout(persist, 220);
    }

    function resizable(handle, box) {
      let grab, moved;
      const size = () => [box.offsetWidth, box.offsetHeight];
      const clamp = (value, limit) => Math.max(240, Math.min(4096, Math.floor(limit), Math.round(value)));
      const save = ([chatDockWidth, chatDockHeight]) => {
        resizeChat(chatDockWidth, chatDockHeight);
        remember({ chatDockWidth, chatDockHeight });
        $('[data-chat-size]', box).textContent = size().join(' × ');
      };
      const adjust = ([width, height], dx, dy) => [
        dx ? clamp(width + dx, dock.clientWidth) : look.chatDockWidth || Math.max(width, 240),
        dy ? clamp(height + dy, dock.clientHeight) : look.chatDockHeight || Math.max(height, 240)
      ];
      handle.addEventListener('pointerdown', event => {
        if (!event.isPrimary || event.button !== 0) return;
        const [x, y] = look.chatDock || [look.chatPosition === 'left' ? 0 : 1000, 1000];
        const factor = p => p >= 500 ? -1000 / p : 1000 / (1000 - p);
        grab = { pointer: event.pointerId, x: event.clientX, y: event.clientY, fx: factor(x), fy: factor(y), size: size() };
        moved = false;
        handle.setPointerCapture(event.pointerId);
      });
      handle.addEventListener('pointermove', event => {
        if (grab?.pointer !== event.pointerId || !room) return;
        const dx = event.clientX - grab.x;
        const dy = event.clientY - grab.y;
        if (!moved && Math.hypot(dx, dy) < 4) return;
        moved = true;
        grab.next = adjust(grab.size, dx * grab.fx, dy * grab.fy);
        resizeChat(...grab.next);
      });
      const end = event => {
        if (grab?.pointer !== event.pointerId || !dock) return;
        if (event.type === 'pointerup' && grab.next && room) save(grab.next);
        else resizeChat(look.chatDockWidth, look.chatDockHeight);
        grab = null;
      };
      for (const name of ['pointerup', 'pointercancel', 'lostpointercapture']) handle.addEventListener(name, end);
      handle.addEventListener('click', event => {
        if (!moved || !event.detail) save([0, 0]);
        moved = false;
      });
      handle.addEventListener('keydown', event => {
        if (event.ctrlKey || event.altKey || event.metaKey || event.isComposing) return;
        const delta = { ArrowRight: [24, 0], ArrowLeft: [-24, 0], ArrowUp: [0, 24], ArrowDown: [0, -24] }[event.key];
        if (!delta && event.key !== 'Home') return;
        event.preventDefault();
        save(delta ? adjust(size(), ...delta) : [0, 0]);
      });
    }

    async function persist() {
      if (saving || !queued || signedOut) return;
      saving = true;
      try {
        while (queued && !signedOut) {
          const change = queued;
          queued = null;
          const answer = await captureApi('/api/themes/user/preferences', { method: 'PUT', body: jsonBody(change) });
          if (!answer.ok && !signedOut && !queued) notify({ tone: 'warn', id: 'chat', text: answer.error });
        }
      } finally { saving = false; }
    }

    function movable(handle, box) {
      let grab;
      let moved = false;
      const clamp = value => Math.max(0, Math.min(1000, Math.round(value)));
      const move = point => {
        locate(point);
        remember({ chatDock: point });
      };
      handle.addEventListener('pointerdown', event => {
        if (!event.isPrimary || event.button !== 0 || (box !== handle && event.target.closest('button,a'))) return;
        const rect = box.getBoundingClientRect();
        moved = false;
        grab = { pointer: event.pointerId, x: event.clientX, y: event.clientY, left: rect.left, top: rect.top };
        handle.setPointerCapture(event.pointerId);
      });
      handle.addEventListener('pointermove', event => {
        if (grab?.pointer !== event.pointerId || !dock) return;
        const dx = event.clientX - grab.x;
        const dy = event.clientY - grab.y;
        if (!moved && Math.hypot(dx, dy) < 5) return;
        moved = true;
        dock.dataset.moving = '';
        const bounds = dock.getBoundingClientRect();
        const width = bounds.width - box.offsetWidth;
        const height = bounds.height - box.offsetHeight;
        const [x, y] = look.chatDock || [look.chatPosition === 'left' ? 0 : 1000, 1000];
        grab.point = [width > 1 ? clamp((grab.left + dx - bounds.left) * 1000 / width) : x,
          height > 1 ? clamp((grab.top + dy - bounds.top) * 1000 / height) : y];
        locate(grab.point);
      });
      const end = event => {
        if (grab?.pointer !== event.pointerId || !dock) return;
        delete dock.dataset.moving;
        if (event.type === 'pointerup' && grab.point) move(grab.point);
        else locate(look.chatDock);
        grab = null;
      };
      for (const type of ['pointerup', 'pointercancel', 'lostpointercapture']) handle.addEventListener(type, end);
      handle.addEventListener('click', event => {
        if (moved && event.detail) { event.preventDefault(); event.stopImmediatePropagation(); }
        moved = false;
      }, true);
      handle.addEventListener('keydown', event => {
        if (event.target.closest('a,[data-fold]')) return;
        const direction = { ArrowLeft: [-1, 0], ArrowRight: [1, 0], ArrowUp: [0, -1], ArrowDown: [0, 1] }[event.key];
        if (!direction && event.key !== 'Home') return;
        event.preventDefault();
        const initial = [look.chatPosition === 'left' ? 0 : 1000, 1000];
        move(direction ? (look.chatDock || initial).map((value, i) => clamp(value + direction[i] * 50)) : initial);
      });
    }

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
      avoidNotices?.place();
      if (look?.chatUnread && chatUnread.ready()) chatUnread.paint($('[data-new]', button));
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
          <button type="button" class="chat-resize" data-resize-chat aria-label="${escapeHtml(t('social.chat.resize'))}"${tipText(t('social.chat.resize'))}></button>
          <span class="sr-only" data-chat-size role="status"></span>
          <div class="chat-caption"><h2 id="chat-caption">${icon('chat')}${escapeHtml(t('page.chat'))}</h2>
          <a class="tool" href="/chat" aria-label="${escapeHtml(t('social.chat.full'))}"${tipText(t('social.chat.full'))}><svg width="20" height="20" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="M5 19 19 5M6 5h13v13"/></svg></a>
          <button type="button" class="tool" data-fold aria-label="${escapeHtml(t('shell.close'))}"${tipText(t('shell.close'))}>${icon('close')}</button></div>
        </section>`;
      const bubble = $('.chat-bubble', dock);
      const title = $('#chat-caption', dock);
      title.tabIndex = 0;
      const hint = document.createElement('span');
      hint.id = 'chat-move-hint';
      hint.className = 'sr-only';
      hint.textContent = t('social.chat.move');
      dock.append(hint);
      for (const handle of [bubble, title]) handle.setAttribute('aria-describedby', hint.id);
      resizable($('[data-resize-chat]', dock), $('.chat-popup', dock));
      movable(bubble, bubble);
      movable($('.chat-caption', dock), $('.chat-popup', dock));
      bubble.addEventListener('click', open);
      $('[data-fold]', dock).addEventListener('click', () => close(true));
      dock.addEventListener('keydown', (event) => {
        if (room && event.key === 'Escape') { event.preventDefault(); close(true); }
      });
      document.body.append(dock);
      watchNotices(bubble);
      watchUnread([$('[data-new]', bubble)], false);
    }

    let menuBadges = [];
    function watchUnread(nodes, globalOnly) {
      const paint = () => nodes.forEach(node => chatUnread.paint(node, null, globalOnly));
      if (look.chatUnread && chatUnread.ready()) paint();
      // Resolve the global channel lazily. IDs vary between universes.
      let checking;
      const onBlock = ({ detail: { playerId, scope } }) => {
        if (room || !look.chatUnread || (scope !== 'chat' && scope !== 'all')) return;
        chatUnread.mute(playerId);
        if (chatUnread.ready()) paint();
      };
      document.addEventListener('playerblockchange', onBlock);
      const unsubscribe = realtime.on(async (event) => {
        const { eventType, payload } = event.data || {};
        if (room || !look.chatUnread || !payload) return;
        if (eventType === 'chat.deleted') chatUnread.remove(payload.lineId);
        else if (eventType === 'chat.line') chatUnread.incoming(payload);
        else return;
        if (!chatUnread.ready()) {
          if (checking) return;
          checking = true;
          const [channels, me] = await Promise.all([captureApi('/api/chat/channels'), captureApi('/api/users/me')]);
          checking = false;
          if (!nodes[0].isConnected || room || !look?.chatUnread || !channels.ok || !me.ok) return;
          chatUnread.configure(channels.value, me.value);
        }
        paint();
      });
      stop = () => { unsubscribe(); document.removeEventListener('playerblockchange', onBlock); };
    }

    function remove() {
      stop?.();
      stop = null;
      menuBadges.forEach(node => node.remove());
      menuBadges = [];
      if (!dock) return;
      avoidNotices?.stop();
      avoidNotices = null;
      close();
      dock.remove();
      dock = null;
    }

    function draw() {
      if (!look || meta('staff-view') || signedOut || $('#content [data-view="chat"]')) return remove();
      if (!look.chatAllowed || !look.floatingChat) {
        if (menuBadges.length && look.chatUnread) return;
        remove();
        drafts.clear();
        channel = '';
        if (!look.chatUnread) return;
        menuBadges = Array.from(document.querySelectorAll('a.nav-link[href="/chat"]'), link => {
          const badge = document.createElement('span');
          badge.className = 'nav-unread';
          badge.hidden = true;
          link.append(badge);
          return badge;
        });
        if (menuBadges.length) watchUnread(menuBadges, true);
        return;
      }
      if (menuBadges.length) remove();
      if (!dock) mount();
      dock.dataset.side = look.chatPosition === 'left' ? 'left' : 'right';
      locate(look.chatDock);
      resizeChat(look.chatDockWidth, look.chatDockHeight);
      if (!look.chatUnread) $('[data-new]', dock).hidden = true;
      else if (chatUnread.ready()) chatUnread.paint($('[data-new]', dock));
    }

    function apply(value) {
      generation++;
      look = value ? { ...value, ...queued } : value;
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
        clearTimeout(timer);
        queued = null;
        observer.disconnect();
        sync();
        document.removeEventListener('pointerdown', outside);
        document.removeEventListener('focusin', outside);
        window.visualViewport?.removeEventListener('resize', keyboard);
        window.visualViewport?.removeEventListener('scroll', keyboard);
        apply(null);
        chatUnread.reset();
      });
      preferences = read();
    }

    return { start, apply, ready: () => preferences, follows: () => look?.chatAutoScrollAllowed !== false && look?.chatAutoScroll !== false };
  })();
