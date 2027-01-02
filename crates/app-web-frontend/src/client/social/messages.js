  // --- Messages -----------------------------------------------------------------

  const MESSAGE_KINDS = ['player', 'battle', 'espionage', 'alliance', 'system'];
  const MESSAGE_PAGE = 30;
  const MESSAGE_ICONS = { player: 'messages', battle: 'm-attack', espionage: 'm-espionage', alliance: 'alliance', system: 'info' };
  /** The page of a report, by the kinds that messages and notices use. */
  const REPORT_PAGES = { battle: 'battle', missiles: 'missile', espionage: 'spy' };
  const reportAddress = (report) => `/reports?${REPORT_PAGES[report.kind]}=${id(report.id)}`;

  /** Subjects of reports come from the facts, so that every language has them. */
  function messageSubject(message) {
    if (!message.report) return message.subject;
    return t(`social.messages.report_${message.report.kind}`, { place: place(message.report) });
  }

  const editedNote = message => message.editedAt ? ` · ${escapeHtml(t('social.messages.edited'))}` : '';

  // The outbox names the recipient. The role belongs only to the sender.
  function messageSenderBadge(item) {
    if (item.kind !== 'player' || !item.fromUserId || item.fromDeleted || !item.staffBadge) return '';
    const badge = chatBadge(item.staffBadge);
    return badge ? ` ${badge}` : '';
  }

  function messageDeadlines(item) {
    if (item.kind !== 'player' || !item.toUserId || item.fromUserId || item.toDeleted) return {};
    const age = serverNow() - unixOf(item.sentAt) * 1000;
    if (!Number.isFinite(age)) return {};
    return { edit: 30 * 60000 - Math.max(0, age), retract: 5 * 60000 - Math.max(0, age) };
  }

  function messageRow(message, box) {
    const other = box === 'outbox' ? message.to : message.from;
    const gone = box === 'outbox' ? message.toDeleted : message.fromDeleted;
    const who = gone ? escapeHtml(t('social.deleted_player')) : other ? playerName(other) : escapeHtml(t('social.messages.from_game'));
    const text = box === 'outbox' ? t('social.messages.to') : gone || other ? t('social.messages.from') : '';
    return `<li><button type="button" class="report-row message-line${message.unread ? ' is-unread' : ''}" data-message="${escapeHtml(message.id)}"><span class="order-icon">${icon(MESSAGE_ICONS[message.kind] || 'messages')}</span><span class="report-text"><strong dir="auto">${escapeHtml(messageSubject(message))}</strong><small>${text ? `${escapeHtml(text)} ` : ''}${who}${messageSenderBadge(message)}${message.unread ? ` · <span class="unread-word">${escapeHtml(t('social.messages.unread'))}</span>` : ''}</small></span><small>${escapeHtml(shortOf(message.sentAt))}${editedNote(message)}</small></button></li>`;
  }

  async function messagePrivacy(panel) {
    const path = '/api/themes/user/preferences';
    const choices = [['everyone', t('account.look.dm.everyone')], ['alliance', t('account.look.dm.alliance')], ['nobody', t('account.look.dm.nobody')]];
    try {
      let { dmPrivacy } = await api(path);
      if (!panel.isConnected) return;
      panel.innerHTML = choiceHtml({ fieldId: 'message-privacy', name: 'dmPrivacy', label: t('account.look.dm'),
        options: choices, value: dmPrivacy })
        + `<p class="field-hint" id="message-privacy-hint">${escapeHtml(t('account.look.dm_hint'))}</p>`;
      const picker = $('#message-privacy', panel);
      picker.setAttribute('aria-describedby', 'message-privacy-hint');
      picker.addEventListener('change', async () => {
        if (picker.disabled) return;
        picker.disabled = true;
        try {
          const saved = await api(path, { method: 'PUT', body: jsonBody({ dmPrivacy: picker.value }) });
          dmPrivacy = saved.dmPrivacy;
          notify({ tone: 'good', id: 'account', text: t('account.saved') });
        } catch (error) { tellRefusal(error); }
        finally { picker.value = dmPrivacy; picker.disabled = false; }
      });
      finish(panel);
    } catch (error) { failure(panel, error, () => messagePrivacy(panel)); }
  }

  // Keep the open conversation responsive while batching the inbox and
  // its unread counters. Do not retain messages or refresh a departed view.
  function inboxNews(root, draw) {
    let timer, pending = false, busy = false, stopped = false;
    whenLeft(root, () => { stopped = true; clearTimeout(timer); });
    async function flush() {
      timer = null;
      if (busy || stopped || !root.isConnected) return;
      busy = true;
      try {
        do {
          pending = false;
          await draw();
        } while (pending && !timer && !stopped && root.isConnected);
      } finally { busy = false; }
    }
    return () => {
      if (stopped) return;
      pending = true;
      if (!timer) timer = setTimeout(flush, 150);
    };
  }

  async function loadMessages(root) {
    const wanted = query();
    const state = { box: 'inbox', kind: MESSAGE_KINDS.includes(wanted.get('kind')) ? wanted.get('kind') : '' };
    const keys = orderKeys();
    const tabs = [['inbox', t('social.messages.inbox')], ['outbox', t('social.messages.outbox')], ['blocked', t('social.block.list')]];
    const chosen = wantedTab(root, tabs);
    root.innerHTML = `
      <div class="page-bar">${tabStrip(t('page.messages'), tabs, chosen).replaceAll('aria-controls="panel-outbox"', 'aria-controls="panel-inbox"')}<button type="button" data-write>${icon('messages')}<span>${escapeHtml(t('social.messages.write'))}</span></button></div>
      <div id="panel-inbox" role="tabpanel" aria-labelledby="tab-${chosen === 'outbox' ? 'outbox' : 'inbox'}"${chosen === 'blocked' ? ' hidden' : ''}>
        <div class="mail-tools"><fieldset class="segmented"><legend class="sr-only">${escapeHtml(t('social.messages.folder'))}</legend>${['', ...MESSAGE_KINDS].map((kind) => `<label><input type="radio" name="kind" value="${kind}"${kind === state.kind ? ' checked' : ''}><span>${escapeHtml(t(`social.messages.kind_${kind || 'all'}`))} <span class="count-badge" data-unread="${kind}" hidden></span></span></label>`).join('')}</fieldset><button type="button" class="secondary compact-button" data-read-all>${escapeHtml(t('social.messages.read_all'))}</button></div>
        <div class="mail-layout"><section class="panel" aria-label="${escapeHtml(t('social.messages.list'))}"><div id="message-list"></div></section><section class="panel mail-open" id="message-detail" aria-label="${escapeHtml(t('social.messages.open'))}" tabindex="-1">${emptyState(t('social.messages.none_open'))}</section></div>
      </div>
      <div id="panel-blocked" role="tabpanel" aria-labelledby="tab-blocked"${chosen === 'blocked' ? '' : ' hidden'}><section class="panel stacked-form" id="dm-settings"></section><section class="panel" id="block-list"></section></div>`;
    state.box = chosen === 'outbox' ? 'outbox' : 'inbox';
    const list = $('#message-list', root);
    const detail = $('#message-detail', root);
    let newest = 0;
    let listVersion = 0;
    let detailVersion = 0;
    const expiry = [];
    function clearExpiry() {
      while (expiry.length) clearTimeout(expiry.pop());
    }

    const listAddress = (before = '') => `/api/messages?box=${state.box}${state.kind ? `&kind=${state.kind}` : ''}&limit=${MESSAGE_PAGE}${before ? `&before=${id(before)}` : ''}`;
    const wireRows = () => $$('[data-message]:not([data-wired])', list).forEach((button) => {
      button.dataset.wired = 'true';
      button.addEventListener('click', () => open(button.dataset.message));
    });

    async function drawCounts() {
      const answer = await shell.messageCounts();
      if (!answer.ok) return;
      $$('[data-unread]', root).forEach((badge) => {
        const count = numeric(badge.dataset.unread ? answer.value.byKind?.[badge.dataset.unread] : answer.value.unreadCount);
        badge.hidden = !count;
        badge.textContent = formatNumber(count);
      });
    }

    async function draw() {
      const version = ++listVersion;
      const { box, kind } = state;
      loading(list, t('gameplay.loading'));
      $('.mail-tools [data-read-all]', root).hidden = box === 'outbox';
      drawCounts();
      try {
        const messages = await api(listAddress());
        if (version !== listVersion || box !== state.box || kind !== state.kind) return;
        newest = numeric(messages[0]?.id);
        list.innerHTML = messages.length ? `<ul class="report-list">${messages.map((message) => messageRow(message, box)).join('')}</ul>${olderButton(messages, MESSAGE_PAGE)}` : emptyState(t(box === 'outbox' ? 'social.messages.outbox_empty' : 'social.messages.inbox_empty'));
        wireRows();
        wireOlder(list, '[data-older]', () => $('.report-list', list), (before) => api(listAddress(before)), (message) => messageRow(message, box), MESSAGE_PAGE, wireRows);
        markOpen();
        finish(list);
      } catch (error) {
        if (version === listVersion && box === state.box && kind === state.kind) failure(list, error, draw);
      }
    }
    const markOpen = () => $$('[data-message]', list).forEach((row) => row.toggleAttribute('aria-current', row.dataset.message === detail.dataset.open));

    async function open(message, quiet = false) {
      const version = ++detailVersion;
      detail.dataset.open = message;
      markOpen();
      if (!quiet) loading(detail, t('gameplay.loading'));
      try {
        const item = await api(`/api/messages/${id(message)}`);
        if (version !== detailVersion || detail.dataset.open !== message) return;
        showMessage(item);
        finish(detail);
        if (quiet) return;
        detail.focus({ preventScroll: true });
        if (window.matchMedia('(max-width: 60rem)').matches) detail.scrollIntoView();
        const row = $$('[data-message]', list).find((button) => button.dataset.message === message);
        row?.classList.remove('is-unread');
        if (row) $('.unread-word', row)?.remove();
        drawCounts();
        shell.refresh();
      } catch (error) {
        if (version === detailVersion && detail.dataset.open === message) failure(detail, error, () => open(message));
      }
    }

    function showMessage(item) {
      const isMine = Boolean(item.toUserId || item.to) && !item.fromUserId;
      const other = isMine ? { player: item.toUserId, name: item.toDeleted ? '' : item.to } : { player: item.fromUserId, name: item.fromDeleted ? '' : item.from };
      const isPlayer = item.kind === 'player' || Boolean(other.player);
      clearExpiry();
      const limits = messageDeadlines(item);
      const direct = item.kind === 'player' && other.player && other.name && !item.report;
      const action = (name, label, path, primary = false) =>
        `<button type="button" class="${primary ? 'primary' : 'secondary'} compact-button" data-${name}><svg width="18" height="18" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="${path}"/></svg>${escapeHtml(label)}</button>`;
      const actions = [
        direct && !isMine ? action('answer', t('social.messages.answer'), 'M10 5 3 12l7 7M3 12h11q7 0 7 8', true) : '',
        direct ? action('forward', t('social.messages.forward'), 'M14 5l7 7-7 7m7-7H10q-7 0-7 8') : '',
        limits.edit > 0 ? action('mail-edit', t('social.messages.edit'), 'M4 20l5-1L21 7l-4-4L5 15zM14 6l4 4') : '',
        limits.retract > 0 ? action('mail-retract', t('social.messages.retract'), 'M6 4v5h5M6 9a8 8 0 1 1-1 6M10 11l5 5m0-5-5 5') : '',
        action('delete', t('social.messages.delete'), 'M3 6h18M9 6V3h6v3m-9 0 1 15h10l1-15m-8 5v6m4-6v6'),
        !isMine && isPlayer ? reportFlag(t('social.report.message_title')) : '',
        !isMine && other.player && other.name ? action('block', t('social.block.open'), 'M3 12a9 9 0 1 0 18 0 9 9 0 0 0-18 0M6 6l12 12') : ''
      ].join('');
      const report = item.report && REPORT_PAGES[item.report.kind];
      detail.innerHTML = `<article class="mail"><h2 dir="auto">${escapeHtml(messageSubject(item))}</h2><p class="mail-head">${isPlayer ? `${escapeHtml(isMine ? t('social.messages.to') : t('social.messages.from'))} ${playerLink(other.player, other.name)}${messageSenderBadge(item)}${item.allianceTag ? ` <bdi>[${escapeHtml(item.allianceTag)}]</bdi>` : ''}` : escapeHtml(t('social.messages.from_game'))} · ${momentOf(item.sentAt)}${editedNote(item)}</p><div class="mail-actions" role="group" aria-label="${escapeHtml(t('social.manage.actions'))}">${actions}</div><div class="mail-body" dir="auto">${escapeHtml(report ? t('social.messages.report_text', { place: place(item.report) }) : item.body)}</div>${report ? `<p><a class="button" href="${reportAddress(item.report)}">${escapeHtml(t('social.messages.open_report'))}</a></p>` : ''}</article>`;
      for (const [action, ms] of Object.entries(limits)) {
        const button = $(`[data-mail-${action}]`, detail);
        if (button) expiry.push(setTimeout(() => button.remove(), ms));
      }
      const message = String(item.id);
      $('[data-mail-edit]', detail)?.addEventListener('click', () => formDialog({
        title: t('social.messages.edit'), text: t('social.messages.edit_window'), submit: t('social.block.confirm'),
        fields: fieldHtml({ fieldId: 'amend-subject', name: 'subject', label: t('social.messages.subject'), value: item.subject, max: 100 })
          + fieldHtml({ fieldId: 'amend-body', name: 'body', label: t('social.messages.text'), kind: 'textarea', value: item.body, rows: 8, max: 5000 }),
        task: async fields => {
          if (!(messageDeadlines(item).edit > 0)) throw new Error(t('social.error.message_edit_expired'));
          await send(`/api/messages/${id(message)}/edit`, { subject: fields.subject.value.trim(), body: fields.body.value.trim() });
          if (detail.dataset.open === message) open(message, true);
          draw();
          return t('social.saved');
        }
      }));
      wireDeeds(detail, '[data-mail-retract]', async () => {
        if (!await confirmAction({ title: t('social.messages.retract'), text: t('social.messages.retract_hint'),
          confirm: t('social.messages.retract'), danger: true })) return '';
        if (!(messageDeadlines(item).retract > 0)) throw new Error(t('social.error.message_delete_expired'));
        await send(`/api/messages/${id(message)}/delete`, {});
        if (detail.dataset.open === message) closeDetail();
        return t('social.messages.deleted');
      }, draw);
      function draft(forward) {
        const heading = forward ? t('social.messages.forward') : t('social.messages.answer');
        const prefix = forward ? t('social.messages.fwd', { subject: '' }).trim() : t('social.messages.re', { subject: '' }).trim();
        const subject = item.subject || '';
        const repeated = forward ? subject.toLowerCase().startsWith(prefix.toLowerCase()) : /^re\s*:/i.test(subject);
        const title = repeated ? subject : forward ? t('social.messages.fwd', { subject }) : t('social.messages.re', { subject });
        write(forward ? '' : other.name, Array.from(title).slice(0, 100).join(''), { heading, message, forward, body: forward ? item.body : '' });
      }
      $('[data-answer]', detail)?.addEventListener('click', () => draft(false));
      $('[data-forward]', detail)?.addEventListener('click', () => draft(true));
      $('[data-report]', detail)?.addEventListener('click', () => openReport({ title: t('social.report.message_title'), address: `/api/messages/${id(item.id)}/report` }));
      $('[data-block]', detail)?.addEventListener('click', () => openBlock(other.name, () => { drawBlocks(); draw(); }, other.player));
      wireDeeds(detail, '[data-delete]', async () => {
        const sure = await confirmAction({ title: t('social.messages.delete_title'), text: t('social.messages.delete_text'), confirm: t('social.messages.delete'), danger: true });
        if (!sure) return '';
        await api(`/api/messages/${id(item.id)}`, { method: 'DELETE' });
        if (detail.dataset.open === message) closeDetail();
        return t('social.messages.deleted');
      }, draw);
    }

    function closeDetail() {
      clearExpiry();
      delete detail.dataset.open;
      delete detail.dataset.loaded;
      detail.innerHTML = emptyState(t('social.messages.none_open'));
    }

    /** The text stays in the form until the server has the message. */
    function write(to = '', subject = '', draft = {}) {
      clearExpiry();
      delete detail.dataset.open;
      markOpen();
      detail.setAttribute('aria-busy', 'false');
      detail.innerHTML = `<h2>${escapeHtml(draft.heading || t('social.messages.write'))}</h2><form method="post" id="compose-form" class="roomy-form" novalidate>${fieldHtml({ fieldId: 'compose-to', name: 'to', label: t('social.messages.recipient'), value: to, max: 50, more: 'autocomplete="off" autocapitalize="off" spellcheck="false"' })}${fieldHtml({ fieldId: 'compose-subject', name: 'subject', label: t('social.messages.subject'), value: subject, max: 100 })}${fieldHtml({ fieldId: 'compose-body', name: 'body', label: t('social.messages.text'), kind: 'textarea', rows: 9, max: 5000, value: draft.body, hint: draft.forward ? t('social.messages.review') : '' })}<p class="form-feedback" role="status"></p><div class="button-row"><button type="submit">${escapeHtml(t('social.messages.send'))}</button><button type="button" class="secondary" data-discard>${escapeHtml(t('shell.cancel'))}</button></div></form>`;
      const form = $('#compose-form', detail);
      $('[data-discard]', form).addEventListener('click', () => {
        if (draft.message) return open(draft.message);
        closeDetail();
        $('[data-write]', root).focus();
      });
      whenSent(form, async (fields) => {
        await send('/api/messages/send', keys.sign({ to: fields.to.value.trim(), subject: fields.subject.value.trim(), body: fields.body.value.trim() }));
        keys.done();
        notify({ tone: 'good', id: 'message', text: t('social.messages.sent', { name: fields.to.value.trim() }) });
        if (form.isConnected) closeDetail();
        if (state.box === 'outbox') draw();
      });
      $(to ? (subject ? '#compose-body' : '#compose-subject') : '#compose-to', detail).focus();
      if (window.matchMedia('(max-width: 60rem)').matches) detail.scrollIntoView();
    }

    async function drawBlocks() {
      messagePrivacy($('#dm-settings', root));
      const target = $('#block-list', root);
      loading(target, t('gameplay.loading'));
      try {
        const blocks = await api('/api/player-blocks');
        const scopes = Object.fromEntries(BLOCK_SCOPES());
        target.innerHTML = `${panelHead(t('social.block.list'), blocks.length)}<p>${escapeHtml(t('social.block.text'))}</p><form method="post" id="block-form" class="rename-form" novalidate>${fieldHtml({ fieldId: 'block-name', name: 'username', label: t('social.block.name'), max: 50, more: 'autocomplete="off" autocapitalize="off" spellcheck="false"' })}<button type="submit" class="secondary">${escapeHtml(t('social.block.open'))}</button><p class="form-feedback" role="status"></p></form>${blocks.length ? `<ul class="plain-list">${blocks.map((block) => `<li><span>${playerLink(block.blockedUserId, block.username)} <button type="button" class="secondary compact-button" data-edit-mute="${escapeHtml(block.blockedUserId)}">${escapeHtml(t('social.block.edit', { scope: scopes[block.scope] ?? block.scope }))}</button></span><button type="button" class="secondary compact-button" data-unblock="${escapeHtml(block.blockedUserId)}" data-name="${escapeHtml(block.username)}">${escapeHtml(t('social.block.undo'))}</button></li>`).join('')}</ul>` : emptyState(t('social.block.none'))}`;
        whenSent($('#block-form', target), async (fields) => openBlock(fields.username.value.trim(), drawBlocks));
        const byId = new Map(blocks.map(block => [String(block.blockedUserId), block]));
        $$('[data-edit-mute]', target).forEach(button => button.addEventListener('click', () => {
          const block = byId.get(button.dataset.editMute);
          openBlock(block.username, drawBlocks, block);
        }));
        wireDeeds(target, '[data-unblock]', async (button) => { await unblock(button.dataset.unblock, byId.get(button.dataset.unblock).scope); return t('social.block.undone', { name: button.dataset.name }); }, drawBlocks);
        finish(target);
      } catch (error) { failure(target, error, drawBlocks); }
    }

    wireTabs($('.tabs', root), (tab) => {
      root.dataset.tab = tab.dataset.tab;
      playerPaths.select('tab', tab.dataset.tab, ['message', 'to', 'coordinates']);
      const isBlocked = tab.dataset.tab === 'blocked';
      $('#panel-inbox', root).hidden = isBlocked;
      $('#panel-blocked', root).hidden = !isBlocked;
      if (isBlocked) return drawBlocks();
      $('#panel-inbox', root).setAttribute('aria-labelledby', tab.id);
      if (state.box === tab.dataset.tab) return;
      state.box = tab.dataset.tab;
      delete list.dataset.loaded;
      closeDetail();
      draw();
    });
    $$('[name="kind"]', root).forEach((input) => input.addEventListener('change', () => { state.kind = input.value; delete list.dataset.loaded; draw(); }));
    $('[data-write]', root).addEventListener('click', () => {
      if (!$('#panel-blocked', root).hidden) $('#tab-inbox', root).click();
      write();
    });
    // Only what the player has seen: a message that arrives meanwhile stays unread.
    wireDeeds(root, '[data-read-all]', async () => {
      if (!newest) return '';
      await send('/api/messages/read', { ...(state.kind ? { kind: state.kind } : {}), upTo: newest });
      shell.refresh();
      return t('social.messages.all_read');
    }, draw);
    const refreshInbox = inboxNews(root, draw);
    follow(root, ['message'], (payload, type) => {
      if (detail.dataset.open && detail.dataset.open === String(payload?.messageId)) {
        if (type === 'message.retracted') closeDetail();
        if (type === 'message.edited') open(detail.dataset.open, true);
      }
      refreshInbox();
    });
    if (chosen === 'blocked') drawBlocks();
    await draw();
    root.setAttribute('aria-busy', 'false');
    if (wanted.get('message')) open(wanted.get('message'));
    else if (wanted.get('to')) write(wanted.get('to'));
    else if (wanted.has('coordinates') && chosen !== 'blocked') {
      const at = parsePlace(wanted.get('coordinates'));
      if (at && placeKey(at) === wanted.get('coordinates')) {
        write('', t('gameplay.galaxy.place') + ' ' + place(at), { body: place(at) });
      }
    }
  }

