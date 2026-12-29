  // Public replies only store an ID. Show a preview while its source is visible.
  const reactionLabels = {
    thumbs_up: ['👍', () => t('social.chat.like')], thumbs_down: ['👎', () => t('social.chat.dislike')], rofl: ['😂', () => t('social.chat.laugh')],
    clap: ['👏', () => t('social.chat.applaud')], angry: ['😠', () => t('social.chat.angry')], cry: ['😢', () => t('social.chat.sad')]
  };

  function chatReactionHtml(line, picker = false) {
    return Object.entries(reactionLabels).map(([key, [symbol, label]]) => {
      const count = numeric(line.reactions?.[key]);
      if (!picker && !count) return '';
      const mine = !!line.myReactions?.includes(key);
      const name = label();
      if (picker) return `<button type="button" class="reaction" data-react="${key}" aria-label="${escapeHtml(name)}" aria-pressed="${mine}"><span aria-hidden="true">${symbol}</span></button>`;
      return `<button type="button" class="reaction" data-react="${key}" aria-label="${escapeHtml(name)} · ${count}" aria-pressed="${mine}"${tipText(name)}><span aria-hidden="true">${symbol}</span>${count ? ' ' + formatNumber(count) : ''}</button>`;
    }).join('');
  }

  const chatClock = new Intl.DateTimeFormat(document.documentElement.lang || undefined, { hour: '2-digit', minute: '2-digit', hourCycle: 'h23' });

  // One allowlist for chat, private messages, profiles, rankings and the settings preview.
  const staffLabels = {
    superadmin: () => t('social.chat.superadmin'),
    super_game_master: () => t('social.chat.super_game_master'),
    game_master: () => t('social.chat.game_master'),
    super_mod: () => t('social.chat.super_mod'),
    mod: () => t('social.chat.mod'),
    community_mod: () => t('social.chat.community_mod'),
    support: () => t('social.chat.role_support'),
    staff: () => t('social.chat.staff'),
    admin: () => t('social.chat.admin'),
    moderator: () => t('social.chat.moderator')
  };

  function chatBadgeCode(value) {
    return typeof value === 'string' && Object.hasOwn(staffLabels, value) ? value : '';
  }

  function chatBadgeName(value) {
    const code = chatBadgeCode(value);
    return code ? staffLabels[code]() : '';
  }

  function chatBadge(badge) {
    const label = chatBadgeName(badge);
    return label ? `<span class="chat-role role-${badge}">${escapeHtml(label)}</span>` : '';
  }

  function chatBody(line, me, channel) {
    if (channel.kind === 'trade') return chatTradeText(line, me.username);
    if (channel.kind === 'alliance') return allianceChatText(line.text, me.username);
    if (channel.kind === 'global') return globalChatText(line.text, me.username);
    return chatText(line.text, me.username);
  }

  const chatEditMarker = () => `<span data-edited> · ${escapeHtml(t('social.chat.edited'))}</span>`;

  function updateChatBody(row, change, me, channel) {
    $('[data-chat-body]', row).innerHTML = chatBody(change, me, channel);
    const stamp = $('.chat-meta small', row);
    stamp.classList.add('chat-dated');
    if (!$('[data-edited]', stamp)) stamp.insertAdjacentHTML('beforeend', chatEditMarker());
  }

  function manageChatLine(row, channel, deleting, reader, actions) {
    if (!row?.classList.contains('is-mine') || row.originalText == null) return;
    const key = Number(row.dataset.line);
    const deadline = Number(row.dataset.sent) * 1000 + (deleting ? CHAT_DELETE_WINDOW : CHAT_EDIT_WINDOW);
    const version = row.editedAt;
    const title = deleting ? t('social.chat.delete') : t('social.chat.edit');
    formDialog({
      title, danger: deleting, submit: deleting ? title : t('social.chat.save'),
      text: deleting ? t('social.chat.delete_confirm') : t('social.chat.edit_hint'),
      fields: deleting ? `<p class="chat-quote" dir="auto">${escapeHtml(row.originalText)}</p>`
        : fieldHtml({ fieldId: 'edit-line', name: 'message', label: t('social.messages.text'), value: row.originalText,
          max: numeric(channel.maxLength) || 500, more: 'autocomplete="off"' }),
      opened: form => form.elements.message?.focus(),
      task: async fields => {
        if (serverNow() >= deadline) throw new Error(deleting ? t('social.error.chat_delete_expired') : t('social.error.chat_edit_expired'));
        if (!row.isConnected || version !== row.editedAt) throw new Error(t('social.chat.changed'));
        if (deleting) {
          await send(`/api/chat/lines/${id(key)}/delete`, {});
          reader.remove(key);
          actions.reset(key);
          return;
        }
        const text = fields.message.value.trim();
        if (!text) throw new Error(t('social.chat.your_line'));
        if (text === row.originalText) return;
        if (helpBotQuestion(text) !== null) throw new Error(t('social.chat.bot_disabled'));
        if (allianceCommand(text) && channel.kind !== 'alliance') throw new Error(t('social.chat.alliance_only'));
        reader.edit(await send(`/api/chat/lines/${id(key)}/edit`, { text }));
      }
    });
  }

  function chatLine(line, me, channel) {
    const mine = String(line.authorId) === String(me.id);
    const global = channel.kind === 'global';
    const name = line.author || t('social.deleted_player');
    const tool = (attr, title, symbol) => `<button type="button" class="tool" ${attr} aria-label="${escapeHtml(title)}"${tipText(title)}>${icon(symbol)}</button>`;
    const tools = [
      tool('data-chat-reply', t('social.chat.reply', { name }), 'm-return'),
      global ? tool('data-reaction-picker aria-expanded="false"', t('social.chat.react'), 'react') : ''
    ];
    let more = '';
    const age = serverNow() - unixOf(line.sentAt) * 1000;
    const canEdit = mine && !channel.mute && age < CHAT_EDIT_WINDOW;
    const canDelete = mine && age < CHAT_DELETE_WINDOW;
    if (canEdit || canDelete || (!mine && line.author && line.authorId)) {
      const label = t('social.manage.actions') + ' · ' + name;
      if (!mine) tools.push(tool('data-chat-private', t('social.chat.private', { name }), 'messages'),
        tool(`data-report-line="${escapeHtml(line.id)}"`, t('social.chat.report_line', { name }), 'flag'));
      tools.push(`<button type="button" class="tool" data-chat-more aria-expanded="false" aria-label="${escapeHtml(label)}"${tipText(label)}><span aria-hidden="true">•••</span></button>`);
      const action = (attr, title, symbol, text) => `<button type="button" class="secondary compact-button" ${attr} aria-label="${escapeHtml(title)}">${icon(symbol)}${escapeHtml(t(text))}</button>`;
      more = `<div class="chat-extra" popover="manual" hidden>
        ${canEdit ? action('data-edit-line', t('social.chat.edit'), 'manage', 'social.chat.edit') : ''}
        ${canDelete ? action('data-delete-line', t('social.chat.delete'), 'close', 'social.chat.delete') : ''}
        ${!mine && me.reviewTools ? staffReview.control(me, Number(line.authorId)) + staffReview.control(me, Number(line.authorId), channel.kind) : ''}
        ${mine ? '' : action(`data-block-author="${escapeHtml(name)}"`, t('social.block.title', { name }), 'block', 'social.block.open')}
      </div>`;
    }
    const quote = line.replyToId ? `<button type="button" class="chat-quote" dir="auto" data-quote="${numeric(line.replyToId)}" disabled>${escapeHtml(t('social.chat.earlier'))}</button>` : '';
    const role = chatBadgeCode(line.staffBadge);
    const portrait = line.avatar ? shopArt(line.avatar, 'cosmetic')
      : escapeHtml(Array.from(name.trim())[0]?.toUpperCase() || '');
    const avatar = line.author && line.authorId
      ? `<button type="button" class="chat-initial" aria-label="${escapeHtml(t('page.players') + ' - ' + name)}" data-chat-player="${escapeHtml(line.authorId)}" aria-controls="chat-card" aria-expanded="false">${portrait}</button>`
      : `<span class="chat-initial" aria-hidden="true">${portrait}</span>`;
    const sent = unixOf(line.sentAt);
    const date = new Date(sent * 1000);
    const today = date.toDateString() === new Date(serverNow()).toDateString();
    const stamp = today ? chatClock.format(date) : shortOf(line.sentAt);
    return `<li class="chat-line${mine ? ' is-mine' : ''}" tabindex="-1" data-line="${escapeHtml(line.id)}" data-author="${escapeHtml(line.authorId ?? '')}" data-handle="${escapeHtml(name)}" data-role="${role}" data-avatar="${escapeHtml(line.avatar || '')}" data-sent="${sent}" data-day="${date.toDateString()}"${quote ? ' data-has-reply' : ''}>
      ${avatar}
      <div class="chat-meta"><span class="chat-identity">${chatAuthor(line.authorId, line.author)}${chatBadge(role)}</span><span class="sr-only continued-author">${escapeHtml(name)} ${escapeHtml(chatBadgeName(role))}</span><small${today && !line.editedAt ? '' : ' class="chat-dated"'}><time datetime="${date.toISOString()}"${tipText(shortOf(line.sentAt))}>${escapeHtml(stamp)}</time>${line.editedAt ? chatEditMarker() : ''}</small></div>
      <span class="line-tools">${tools.join('')}</span>${more}
      ${quote}<p dir="auto" data-chat-body>${chatBody(line, me, channel)}</p>${global ? `<div class="chat-reactions">${chatReactionHtml(line)}</div>` : ''}</li>`;
  }

  function chatSnippet(row) {
    const text = $('[data-chat-body]', row)?.textContent || '';
    return row.dataset.handle + ' · ' + (text.length > 92 ? text.slice(0, 90) + '…' : text);
  }

  function pruneChatReplies(root) {
    const quotes = $$('[data-quote]', root);
    if (!quotes.length) return;
    const visible = new Map($$('[data-line]', root).map(row => [row.dataset.line, row]));
    for (const quote of quotes) {
      const source = visible.get(quote.dataset.quote);
      const text = source ? chatSnippet(source) : t('social.chat.earlier');
      if (quote.textContent !== text) quote.textContent = text;
      quote.disabled = !source;
    }
  }

  function privateChatMessage(name, who, source = null) {
    const keys = orderKeys();
    const subject = source ? t('social.messages.re', { subject: t('page.chat') + ' · ' + $('small', source).textContent }) : t('page.chat');
    formDialog({
      title: t('social.chat.private', { name }), text: t('social.chat.private_note', { name }),
      fields: (source ? `<p class="chat-quote" dir="auto">${escapeHtml(chatSnippet(source))}</p>` : '')
        + fieldHtml({ fieldId: 'private-subject', name: 'subject', label: t('social.messages.subject'), value: subject, max: 100 })
        + fieldHtml({ fieldId: 'private-text', name: 'body', label: t('social.messages.text'), kind: 'textarea', rows: 4, max: 5000 }),
      submit: t('social.messages.send'), opened: form => form.elements.body.focus(),
      task: async fields => {
        await send('/api/messages/send', keys.sign({ to: name, toUserId: Number(who), subject: fields.subject.value.trim(), body: fields.body.value.trim() }));
        keys.done();
        return t('social.messages.sent', { name });
      }
    });
  }

  function wireChatActions(root, log, input, channel) {
    const form = input.form;
    form.insertAdjacentHTML('afterbegin', `<div class="reply-preview" hidden><button type="button" class="chat-quote" data-preview-reply></button>
      <button type="button" class="tool" data-cancel-reply aria-label="${escapeHtml(t('shell.cancel'))}">${icon('close')}</button></div>`);
    const preview = $('.reply-preview', form);
    const label = $('[data-preview-reply]', preview);
    const find = id => $('[data-line="' + Number(id) + '"]', log);
    let replying = null;
    function reset(expected = replying) {
      if (expected !== replying) return;
      closePicker();
      replying = null;
      preview.hidden = true;
      label.textContent = '';
      delete label.dataset.quote;
      input.removeAttribute('aria-describedby');
    }
    $('[data-cancel-reply]', preview).addEventListener('click', () => { reset(); input.focus(); });
    const jump = row => { row?.focus({ preventScroll: true }); row?.scrollIntoView({ block: 'nearest' }); };
    label.addEventListener('click', () => jump(find(replying)));

    // A row already accepts focus for reply jumps. Tapping plain text selects it
    // without replacing links, text selection or the normal keyboard tab order.
    log.addEventListener('click', event => {
      const row = event.target.closest('[data-line]');
      if (!row || event.target.closest('button, a, input') || window.getSelection()?.isCollapsed === false) return;
      row.focus({ preventScroll: true });
    });
    function placeTools(event) {
      const row = event.target.closest('[data-line]');
      if (!row || (event.type === 'pointerover' && row.contains(event.relatedTarget))) return;
      const tools = $('.line-tools', row);
      const clip = log.closest('.chat-scroll').getBoundingClientRect();
      const bounds = row.getBoundingClientRect();
      const height = tools.offsetHeight;
      const above = bounds.top - Math.max(0, clip.top) >= height;
      tools.classList.toggle('above', above);
      tools.classList.toggle('below', !above && Math.min(innerHeight, clip.bottom) - bounds.bottom >= height);
    }
    log.addEventListener('pointerover', placeTools);
    log.addEventListener('focusin', placeTools);

    let expanded, dismissTools;
    function closeTools(focus = false) {
      if (!expanded) return;
      const row = expanded;
      expanded = null;
      dismissTools.abort();
      const toggle = $('[data-chat-more]', row);
      toggle.setAttribute('aria-expanded', 'false');
      const panel = $('.chat-extra', row);
      if (panel.isConnected) panel.hidePopover?.();
      panel.hidden = true;
      if (focus) toggle.focus({ preventScroll: true });
    }
    function openTools(row, toggle) {
      expanded = row;
      toggle.setAttribute('aria-expanded', 'true');
      const panel = $('.chat-extra', row);
      panel.hidden = false;
      // The top layer keeps the last line's actions clear of the scroll clip.
      panel.showPopover?.();
      const anchor = toggle.getBoundingClientRect();
      const { width, height } = panel.getBoundingClientRect();
      const gap = 6;
      const below = anchor.bottom + gap;
      const top = below + height + gap <= innerHeight ? below : anchor.top - height - gap;
      panel.style.top = Math.max(gap, top) + 'px';
      panel.style.left = Math.max(gap, Math.min(anchor.right - width, innerWidth - width - gap)) + 'px';
      $('button', panel).focus({ preventScroll: true });
      dismissTools = new AbortController();
      const options = { capture: true, signal: dismissTools.signal };
      document.addEventListener('pointerdown', event => {
        if (!panel.contains(event.target) && !toggle.contains(event.target)) closeTools();
      }, options);
      document.addEventListener('scroll', event => {
        if (event.target.contains(toggle)) closeTools();
      }, options);
      window.addEventListener('resize', () => closeTools(), options);
    }
    let menu, dismissPicker;
    function closePicker(restore = false) {
      if (!menu) return;
      dismissPicker.abort();
      const panel = menu;
      menu = null;
      const toggle = panel.closest('[data-line]')?.querySelector('[data-reaction-picker]');
      toggle?.setAttribute('aria-expanded', 'false');
      panel.remove();
      if (restore) toggle?.focus({ preventScroll: true });
    }
    function openPicker(row, toggle) {
      const mine = $$('[data-react][aria-pressed="true"]', row).map(chip => chip.dataset.react);
      toggle.setAttribute('aria-expanded', 'true');
      menu = document.createElement('div');
      menu.className = 'chat-reactions reaction-options';
      menu.setAttribute('popover', 'manual');
      menu.setAttribute('role', 'group');
      menu.setAttribute('aria-label', t('social.chat.react'));
      menu.innerHTML = chatReactionHtml({ myReactions: mine }, true);
      row.append(menu);
      menu.showPopover?.();
      $('button', menu).focus({ preventScroll: true });
      const viewport = window.visualViewport;
      function placePicker() {
        const anchor = toggle.getBoundingClientRect();
        const { width, height } = menu.getBoundingClientRect();
        const gap = 6;
        const left = (viewport?.offsetLeft || 0) + gap;
        const top = (viewport?.offsetTop || 0) + gap;
        const right = left + (viewport?.width || innerWidth) - gap * 2;
        const bottom = top + (viewport?.height || innerHeight) - gap * 2;
        const above = anchor.top - height - gap;
        const y = above >= top ? above : anchor.bottom + gap;
        menu.style.left = Math.max(left, Math.min(right - width, anchor.left + (anchor.width - width) / 2)) + 'px';
        menu.style.top = Math.max(top, Math.min(bottom - height, y)) + 'px';
      }
      placePicker();
      dismissPicker = new AbortController();
      const options = { capture: true, signal: dismissPicker.signal };
      document.addEventListener('pointerdown', event => {
        if (!menu.contains(event.target) && !toggle.contains(event.target)) closePicker();
      }, options);
      document.addEventListener('scroll', event => {
        if (!event.target.contains(toggle)) return;
        const anchor = toggle.getBoundingClientRect();
        const clip = log.closest('.chat-scroll').getBoundingClientRect();
        if (anchor.bottom < Math.max(0, clip.top) || anchor.top > Math.min(innerHeight, clip.bottom)) closePicker(true);
        else placePicker();
      }, options);
      window.addEventListener('resize', placePicker, options);
      viewport?.addEventListener('resize', placePicker, options);
      viewport?.addEventListener('scroll', placePicker, options);
      const observer = new MutationObserver(() => {
        if (!toggle.isConnected) closePicker();
        else placePicker();
      });
      observer.observe(log, { childList: true, subtree: true });
      dismissPicker.signal.addEventListener('abort', () => observer.disconnect());
    }
    const writes = new WeakSet();
    const pending = new Map();
    const path = id => '/api/chat/lines/' + Number(id) + '/reactions';
    function paint(row, data) {
      if (!row.isConnected || String(data.lineId) !== row.dataset.line) return;
      const chips = $('.chat-reactions', row);
      const focus = chips.contains(document.activeElement) && document.activeElement.dataset.react;
      chips.innerHTML = chatReactionHtml(data);
      if (focus) ($('[data-react="' + focus + '"]', chips) || $('[data-reaction-picker]', row)).focus({ preventScroll: true });
    }
    function refresh(id) {
      const row = find(id);
      if (!row || channel().kind !== 'global' || pending.has(row)) return;
      pending.set(row, setTimeout(async () => {
        pending.delete(row);
        if (!row.isConnected || writes.has(row)) return;
        const ticket = row._reactionVersion = (row._reactionVersion || 0) + 1;
        const result = await captureApi(path(id), { fresh: true });
        if (result.ok && row._reactionVersion === ticket && !writes.has(row)) paint(row, result.value);
      }, 350));
    }
    root.addEventListener('focusout', event => {
      if (expanded && event.relatedTarget && !expanded.contains(event.relatedTarget)) closeTools();
      if (menu && event.relatedTarget && !menu.contains(event.relatedTarget) && !event.relatedTarget.closest?.('[data-reaction-picker]')) closePicker();
    });
    log.addEventListener('keydown', event => {
      if (expanded && event.key === 'Escape') {
        event.preventDefault();
        event.stopPropagation();
        return closeTools(true);
      }
      if (menu && event.key === 'Escape') {
        event.preventDefault();
        event.stopPropagation();
        return closePicker(true);
      }
      if (menu?.contains(event.target) && ['ArrowLeft', 'ArrowRight', 'Home', 'End'].includes(event.key)) {
        event.preventDefault();
        event.stopPropagation();
        const buttons = $$('button', menu);
        const step = event.key === 'ArrowRight' ? 1 : -1;
        const next = event.key === 'Home' ? 0 : event.key === 'End' ? buttons.length - 1
          : (buttons.indexOf(event.target) + buttons.length + step) % buttons.length;
        buttons[next].focus({ preventScroll: true });
        return;
      }
      if (event.key === 'Escape' && event.target.closest('[data-chat-player][aria-expanded="true"]')) return;
      if (event.key === 'Escape' && event.target.closest('[data-line]')) {
        event.stopPropagation();
        input.focus({ preventScroll: true });
      }
    });
    log.addEventListener('click', async event => {
      const button = event.target.closest('button');
      const row = button?.closest('[data-line]');
      const showTools = button?.hasAttribute('data-chat-more') && row !== expanded;
      closeTools(!!button?.closest('.chat-extra'));
      if (!row) return closePicker();
      const id = Number(row.dataset.line);
      const same = menu?.closest('[data-line]') === row;
      const picker = button.hasAttribute('data-reaction-picker');
      const fromMenu = menu?.contains(button);
      closePicker();
      if (showTools) return openTools(row, button);
      if (button.hasAttribute('data-quote')) return jump(find(button.dataset.quote));
      if (button.hasAttribute('data-chat-private')) return privateChatMessage(row.dataset.handle, row.dataset.author, row);
      if (button.hasAttribute('data-chat-reply')) {
        if (input.disabled) return;
        replying = id;
        label.dataset.quote = id;
        label.id = 'reply-to-' + id;
        label.textContent = chatSnippet(row);
        input.setAttribute('aria-describedby', label.id);
        preview.hidden = false;
        input.focus();
        return;
      }
      if (channel().kind !== 'global') return;
      if (picker && !same) return openPicker(row, button);
      const reaction = button.dataset.react;
      if (!reaction || writes.has(row)) return;
      if (fromMenu) $('[data-reaction-picker]', row).focus({ preventScroll: true });
      writes.add(row);
      row._reactionVersion = (row._reactionVersion || 0) + 1;
      try {
        paint(row, await send(path(id), { reaction, active: button.getAttribute('aria-pressed') !== 'true' }));
      } catch (error) { tellRefusal(error, 'chat'); }
      finally { writes.delete(row); }
    });
    return { reset, refresh, expire(row) { if (expanded === row) closeTools(); }, target: () => replying, stop() {
      for (const timer of pending.values()) clearTimeout(timer);
      pending.clear();
      closeTools();
      closePicker();
    } };
  }
