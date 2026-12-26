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
      return `<button type="button" class="reaction" data-react="${key}" aria-label="${escapeHtml(name)} · ${count}" aria-pressed="${mine}"${tipText(name)}><span aria-hidden="true">${symbol}</span>${count ? ' ' + formatNumber(count) : ''}</button>`;
    }).join('');
  }

  function chatBadge(badge) {
    if (!['admin', 'moderator'].includes(badge)) return '';
    return `<span class="chat-role role-${badge}">${escapeHtml(badge === 'admin' ? t('social.chat.admin') : t('social.chat.moderator'))}</span>`;
  }

  function chatLine(line, me, channel) {
    const mine = String(line.authorId) === String(me.id);
    const global = channel.kind === 'global';
    const name = line.author || t('social.deleted_player');
    const tool = (attr, title, symbol) => `<button type="button" class="tool" ${attr} aria-label="${escapeHtml(title)}"${tipText(title)}>${icon(symbol)}</button>`;
    const tools = [
      tool('data-chat-reply', t('social.chat.reply', { name }), 'm-return'),
      global ? tool('data-reaction-picker aria-expanded="false"', t('social.chat.react'), 'react') : '',
      ...(!mine && line.author && line.authorId ? [
        tool('data-chat-private', t('social.chat.private', { name }), 'messages'),
        tool(`data-report-line="${escapeHtml(line.id)}"`, t('social.chat.report_line', { name }), 'flag'),
        tool(`data-block-author="${escapeHtml(name)}"`, t('social.block.title', { name }), 'block')
      ] : [])
    ].join('');
    const quote = line.replyToId ? `<button type="button" class="chat-quote" data-quote="${numeric(line.replyToId)}" disabled>${escapeHtml(t('social.chat.earlier'))}</button>` : '';
    return `<li class="chat-line${mine ? ' is-mine' : ''}" tabindex="-1" data-line="${escapeHtml(line.id)}" data-author="${escapeHtml(line.authorId ?? '')}" data-handle="${escapeHtml(name)}">
      <div class="chat-meta"><span>${chatAuthor(line.authorId, line.author)} ${chatBadge(line.staffBadge)} <small>${escapeHtml(shortOf(line.sentAt))}</small></span><span class="line-tools">${tools}</span></div>
      ${quote}<p dir="auto" data-chat-body>${channel.kind === 'trade' ? chatTradeText(line, me.username) : chatText(line.text, me.username)}</p>${global ? `<div class="chat-reactions">${chatReactionHtml(line)}</div>` : ''}</li>`;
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
      replying = null;
      preview.hidden = true;
      label.textContent = '';
      delete label.dataset.quote;
      input.removeAttribute('aria-describedby');
    }
    $('[data-cancel-reply]', preview).addEventListener('click', () => { reset(); input.focus(); });
    const jump = row => { row?.focus({ preventScroll: true }); row?.scrollIntoView({ block: 'nearest' }); };
    label.addEventListener('click', () => jump(find(replying)));

    let menu;
    function closePicker() {
      if (!menu) return;
      menu.closest('[data-line]')?.querySelector('[data-reaction-picker]')?.setAttribute('aria-expanded', 'false');
      menu.remove();
      menu = null;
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
      if (menu && !menu.contains(event.relatedTarget) && !event.relatedTarget?.closest?.('[data-reaction-picker]')) closePicker();
    });
    log.addEventListener('keydown', event => {
      if (menu && event.key === 'Escape') {
        menu.closest('[data-line]')?.querySelector('[data-reaction-picker]').focus();
        closePicker();
      }
    });
    log.addEventListener('click', async event => {
      const button = event.target.closest('button');
      const row = button?.closest('[data-line]');
      if (!row) return closePicker();
      const id = Number(row.dataset.line);
      const same = menu?.closest('[data-line]') === row;
      const picker = button.hasAttribute('data-reaction-picker');
      const fromMenu = menu?.contains(button);
      closePicker();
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
      if (picker && !same) {
        const mine = $$('[data-react][aria-pressed="true"]', row).map(chip => chip.dataset.react);
        button.setAttribute('aria-expanded', 'true');
        menu = document.createElement('div');
        menu.className = 'chat-reactions reaction-options';
        menu.innerHTML = chatReactionHtml({ myReactions: mine }, true);
        row.append(menu);
        $('button', menu).focus();
        return;
      }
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
    return { reset, refresh, target: () => replying, stop() {
      for (const timer of pending.values()) clearTimeout(timer);
      pending.clear();
      closePicker();
    } };
  }
