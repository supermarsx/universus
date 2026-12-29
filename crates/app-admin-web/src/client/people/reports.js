  // --- Reports and the case queue -------------------------------------------------

  const caseLink = (row) => pageLink(`${row.subjectKind === 'anticheat' ? '/anticheat' : '/reports'}${search({ case: Number(row.id), shard: row.shardId ?? pageShard() })}`, `${say('people.case', { id: String(row.id) })}`);
  const caseState = (row) => statusChip(row.decision ? named('safety.decision', row.decision) : named('safety.status', row.status), row.status === 'open' ? 'warn' : '');

  /** Restore old links, then keep search text out of copied links and request logs. */
  function filterBar(names, fields) {
    const asked = window.history.state?.listFilters ? new URLSearchParams(window.history.state.listFilters) : query();
    return {
      html: `<form class="toolbar search" method="post" novalidate>${fields.map((field) => control({ ...field, value: asked.get(field.name) ?? field.value ?? '' })).join('')}<button type="submit">${say('people.search')}</button></form>`,
      read: (form) => Object.fromEntries(names.map((name) => [name, form.elements[name].type === 'checkbox' ? (form.elements[name].checked ? '1' : '') : form.elements[name].value.trim()])),
      wire(form, show) {
        form.addEventListener('submit', (event) => {
          event.preventDefault();
          if (!validateForm(form)) return;
          window.history.replaceState({ ...window.history.state, listFilters: this.read(form) }, '', window.location.pathname);
          shownPath = window.location.pathname;
          show();
        });
      }
    };
  }

  async function showQueue(root) {
    try { await knowMyself(); } catch (error) { return failure(root, error, () => showQueue(root)); }
    const bar = filterBar(['status', 'mine', 'accused'], [
      { name: 'status', label: t('safety.filter.status'), value: 'open', options: [['open', t('safety.status.open')], ['closed', t('safety.status.closed')], ['all', t('people.search.all')]] },
      { name: 'accused', label: t('safety.filter.accused'), attributes: 'inputmode="numeric" pattern="[0-9]*"' },
      { name: 'mine', label: t('safety.filter.mine'), type: 'checkbox' }
    ]);
    root.innerHTML = `${bar.html}<section class="panel"><div data-list></div></section>`;
    const form = $('form', root);
    const show = () => {
      const { status, mine, accused } = bar.read(form);
      return pagedList($('[data-list]', root), {
        label: t('safety.queue'),
        at: (row) => row.lastReportedAtUnix,
        load: async ({ from, limit, headers }) => listed(await staffApi(`/api/admin/cases${search({ status: status === 'all' ? '' : status, accusedId: accused, assignedTo: mine ? ownId : '', beforeId: from, limit })}`, { headers }), 'cases'),
        draw: (rows) => dataTable({
          caption: t('safety.queue'), rows, empty: t('safety.queue.none'), columns: [
            { label: t('safety.case'), html: caseLink },
            { label: t('safety.about'), value: (row) => named('safety.kind', row.subjectKind) },
            { label: t('safety.accused'), html: (row) => player(row.accusedId, row.accusedName, row.shardId) },
            { label: t('safety.reports'), value: (row) => formatNumber(row.reports), number: true },
            { label: t('safety.last_report'), html: (row) => time(row.lastReportedAtUnix) },
            { label: t('safety.assigned'), html: (row) => row.assignedTo ? staff(row.assignedTo) : say('safety.nobody') },
            { label: t('people.state'), html: caseState }
          ]
        })
      });
    };
    bar.wire(form, show);
    root.setAttribute('aria-busy', 'false');
    await show();
  }

  const DECISIONS = ['no_action', 'warned', 'muted', 'banned', 'removed'];

  /** Assigning, notes and the decision: the same for reports and anti-cheat. */
  function caseTools(row) {
    if (row.status !== 'open' || !can('reports:write')) return '';
    return [
      row.assignedTo === ownId ? button('release', t('safety.release')) : button('take', t('safety.take')),
      button('note', t('safety.note')),
      button('decide', t('safety.decide'), { tone: '' })
    ].join('');
  }

  const notesOf = (notes) => notes.length
    ? `<ul class="entries">${notes.map((item) => `<li>${quote(item.note)}<p class="field-hint">${staff(item.authorId)} &middot; ${time(item.writtenAtUnix)}</p></li>`).join('')}</ul>`
    : `<p class="muted">${say('safety.notes.none')}</p>`;

  const decisionOf = (row) => row.decision ? `<p>${caseState(row)} ${staff(row.decidedBy)} &middot; ${time(row.decidedAtUnix)}</p>${row.decisionReason ? quote(row.decisionReason) : ''}` : '';

  function caseActions(row, load) {
    const about = `${say('people.case', { id: String(row.id) })} &middot; ${player(row.accusedId, row.accusedName)}`;
    const assign = async (staffId, text) => {
      await rowApi(`/api/admin/cases/${row.id}/assign`, { method: 'POST', body: jsonBody({ commandId: crypto.randomUUID(), staffId }) });
      done(text);
      await load();
    };
    const accused = { id: row.accusedId, username: row.accusedName, cases: [{ caseId: row.id, subjectKind: row.subjectKind, status: row.status }] };
    const after = async (changed, text) => { if (changed) { done(text); await load(); } };
    return {
      take: () => assign(ownId, t('safety.taken')),
      release: () => assign(null, t('safety.released')),
      note: async () => after(await change(`/api/admin/cases/${row.id}/notes`, {
        title: t('safety.note'), target: about, reason: false, confirm: t('safety.note.save'), tone: '',
        fields: [{ name: 'note', label: t('safety.note.text'), rows: 4, required: true, hint: t('safety.note.hint'), attributes: 'maxlength="2000"' }],
        body: ({ values }) => ({ note: values.note.value })
      }), t('safety.note.saved')),
      decide: async () => after(await change(`/api/admin/cases/${row.id}/decision`, {
        title: t('safety.decide.title'), target: about, tone: '', confirm: t('safety.decide.confirm'),
        effect: (form) => t(['warned', 'muted', 'banned', 'removed'].includes(form.elements.decision.value) ? 'safety.decide.first' : 'safety.decide.effect'),
        fields: [{ name: 'decision', label: t('safety.decision'), required: true, options: [['', t('safety.decide.choose')], ...DECISIONS.map((name) => [name, named('safety.decision', name)])] }],
        body: ({ values }) => ({ decision: values.decision.value })
      }), t('safety.decided')),
      warn: async () => after(await warnPlayer(accused, row.id), t('people.warn.done')),
      mute: async () => after(await mutePlayer(accused), t('people.mute.done')),
      ban: async () => after(await banPlayer(accused, row.id), t('people.ban.done'))
    };
  }

  /** Buttons for what a decision may follow from. */
  const sanctions = (row) => !row.accusedId || row.accusedId === ownId || row.status !== 'open' ? '' : [
    can('user:warn') ? button('warn', t('people.warn')) : '',
    can('user:mute') ? button('mute', t('people.mute')) : '',
    can('user:ban') ? button('ban', t('people.ban'), { tone: 'danger' }) : ''
  ].join('');

  const chatLines = (lines, tools = true) => `<ol class="talk">${lines.map((line) => `<li${line.deleted ? ' class="is-deleted"' : ''}><p class="field-hint">${player(line.authorId, line.author)} &middot; ${sent(line.sentAt)} ${line.deleted ? statusChip(t('safety.chat.deleted')) : ''}</p>${quote(line.text)}${lineEdits(line)}${tools && !line.deleted ? button('delete-line', t('safety.chat.delete'), { id: line.id, about: String(line.id) }) : ''}</li>`).join('')}</ol>`;
  /** The chat and message parts of the API give times as text. */
  const sent = (value) => {
    const at = typeof value === 'number' ? value * 1000 : Date.parse(value);
    return Number.isFinite(at) ? time(at / 1000) : escapeHtml(value ?? '');
  };

  function lineEdits(line) {
    const history = Array.isArray(line.editHistory) ? line.editHistory : [];
    if (!history.length) return '';
    return `<details class="line-edits"><summary>${escapeHtml(t('safety.chat.edit_history'))} (${history.length})</summary><ol>${history.map(entry => `<li><small>${sent(entry.from)}</small>${quote(entry.text)}</li>`).join('')}</ol></details>`;
  }

  async function deleteLine(id, shardId) {
    if (!await change(`/api/admin/chat/lines/${Number(id)}/delete`, { shardId, title: t('safety.chat.delete_title'), target: say('safety.chat.line', { id: String(id) }), effect: t('safety.chat.delete_effect'), confirm: t('safety.chat.delete') })) return false;
    done(t('safety.chat.delete_done'));
    return true;
  }

  async function showCase(root, id) {
    async function load() {
      loading(root, t('safety.case.loading'));
      let row;
      try { [row] = await Promise.all([rowApi(`/api/admin/cases/${id}`), knowMyself()]); }
      catch (error) { return failure(root, error, load); }
      if (row.subjectKind === 'anticheat' && root.isConnected) return visitStaffPage(new URL(`${apiPrefix}/anticheat?case=${id}`, location.href), 'replace');
      const isMessage = ['private_message', 'alliance_circular'].includes(row.subjectKind);
      const isChat = row.subjectKind === 'chat_line';
      root.innerHTML = `${back('/reports', t('safety.back'))}
        <section class="panel"><div class="panel-heading"><h2>${say('people.case', { id: String(row.id) })} ${caseState(row)}</h2><div class="button-row">${caseTools(row)}</div></div>
          ${facts([[t('safety.about'), escapeHtml(named('safety.kind', row.subjectKind))], [t('safety.accused'), player(row.accusedId, row.accusedName)], [t('people.universe'), escapeHtml(String(row.universeId))], [t('safety.opened'), time(row.openedAtUnix)], [t('safety.assigned'), row.assignedTo ? staff(row.assignedTo) : say('safety.nobody')]])}
          ${decisionOf(row)}${sanctions(row) ? `<div class="button-row sanctions">${sanctions(row)}</div><p class="field-hint">${say('safety.sanction.hint')}</p>` : ''}
        </section>
        <div class="columns">${section(t('safety.reports'), `<ul class="entries">${row.reportList.map((item) => `<li><p><strong>${escapeHtml(named('safety.reason', item.reason))}</strong> <span class="field-hint">${player(item.reporterId)} &middot; ${time(item.reportedAtUnix)}</span></p>${item.text ? `<p class="field-hint">${say('safety.reported_text')}</p>${quote(item.text)}` : ''}${item.note ? `<p class="field-hint">${say('safety.reporter_note')}</p>${quote(item.note)}` : ''}</li>`).join('')}</ul>`)}
        ${section(t('safety.notes'), notesOf(row.notes))}</div>
        ${isMessage || isChat ? section(t(isMessage ? 'safety.messages' : 'safety.chat'), can('content:moderate') ? `<div data-talk><p>${say(isMessage ? 'safety.messages.private' : 'safety.chat.context')}</p>${button('open-talk', t(isMessage ? 'safety.messages.open' : 'safety.chat.open'))}</div>` : `<p>${say('safety.messages.no_right')}</p>`) : ''}`;
      const showLines = (lines) => { $('[data-talk]', root).innerHTML = lines.length ? chatLines(lines) : emptyState(t('safety.chat.none')); };
      let opened = [];
      wireActions(root, {
        ...caseActions(row, load),
        'open-talk': async () => {
          const answer = await act({
            title: t(isMessage ? 'safety.messages.open' : 'safety.chat.open'), target: `${say('people.case', { id: String(row.id) })} &middot; ${player(row.accusedId, row.accusedName)}`, effect: t('safety.messages.recorded'), confirm: t('safety.open'), tone: '',
            send: ({ reason }) => rowApi(`/api/admin/cases/${id}/${isMessage ? 'messages' : 'chat'}`, { method: 'POST', body: jsonBody({ reason }) })
          });
          if (!answer) return;
          if (isChat) { opened = answer.lines; return showLines(opened); }
          $('[data-talk]', root).innerHTML = answer.messages.length ? `<ol class="talk">${answer.messages.map((line) => `<li${line.isContext ? '' : ' class="is-reported"'}><p class="field-hint">${player(line.fromUserId, line.fromUsername)} &middot; ${sent(line.sentAt)} ${line.isContext ? '' : statusChip(t('safety.reported'), 'warn')}</p>${line.subject ? `<p><strong dir="auto">${escapeHtml(line.subject)}</strong></p>` : ''}${quote(line.body)}</li>`).join('')}</ol>` : emptyState(t('safety.messages.none'));
        },
        'delete-line': async (pressed) => {
          if (!await deleteLine(pressed.dataset.id)) return;
          opened = opened.map((line) => String(line.id) === pressed.dataset.id ? { ...line, deleted: true } : line);
          showLines(opened);
        }
      });
      finish(root);
    }
    await load();
  }

  registerView('reports', (root) => chosenId('case') ? showCase(root, chosenId('case')) : showQueue(root));

  // --- Chat log -------------------------------------------------------------------

  const publicRooms = ['global', 'trade', 'help'];
  const lineName = line => t('safety.chat.line', { id: String(line.id) });
  const chatRoom = line => publicRooms.includes(line.channel)
    ? named('safety.channel', line.channel) : t('people.mute.channel', { id: String(line.channelId) });

  function logAuthor(line, shardId) {
    return `<strong>${player(line.authorId, line.author, shardId)}</strong> <span>#${escapeHtml(line.authorId)}</span>`;
  }

  function logEntry(line, shardId) {
    const tool = (action, label, tone) => button(action, t(label), { id: line.id, about: lineName(line), tone });
    const target = line.authorId && line.authorId !== ownId;
    const tools = [
      target && can('user:warn') && tool('warn', 'people.warn'),
      target && can('user:mute') && tool('mute-room', 'safety.chat.mute_room'),
      target && can('user:mute') && tool('mute', 'safety.chat.mute_all'),
      target && can('user:ban') && tool('ban', 'people.ban', 'danger'),
      !line.deleted && can('content:moderate') && tool('delete-line', 'safety.chat.delete', 'danger')
    ].filter(Boolean).join('');
    return `<li class="log-entry${line.deleted ? ' is-deleted' : ''}" data-line="${escapeHtml(line.id)}">
      <div class="log-meta"><span class="log-initial" aria-hidden="true">${escapeHtml(Array.from(line.author || '?')[0].toUpperCase())}</span>
        ${logAuthor(line, shardId)} ${statusChip(chatRoom(line))}
        <span>${escapeHtml(lineName(line))}</span>
        ${line.replyToId ? `<span>${say('safety.chat.reply', { id: String(line.replyToId) })}</span>` : ''}
        ${line.deleted ? statusChip(t('safety.chat.deleted'), 'warn') : ''} ${sent(line.sentAt)}</div>
      ${quote(line.text)}${lineEdits(line)}
      <div class="log-actions">${tool('copy', 'safety.chat.copy')}${tool('by-author', 'safety.chat.by_author')}
        ${publicRooms.includes(line.channel) ? tool('context', 'safety.chat.earlier') : ''}
        ${tools ? `<details><summary>${say('safety.chat.moderate')}<span class="sr-only"> ${escapeHtml(lineName(line))}</span></summary>
          <div class="button-row">${tools}</div></details>` : ''}</div>
      <div data-context hidden></div></li>`;
  }

  const logCounts = page => say('safety.chat.counts', {
    lines: page.length, players: new Set(page.map(line => line.authorId)).size, deleted: page.filter(line => line.deleted).length
  });

  function roomControls(rooms, world) {
    if (!rooms.length || !can('content:moderate')) return '';
    return `<section class="stacked-form"><h2>${escapeHtml(world.name)} · ${say('safety.chat.controls')}</h2>
      ${rooms.map(room => {
        const name = chatRoom(room);
        const tools = { id: room.id, about: name };
        return `<div class="button-row"><strong>${escapeHtml(name)}</strong>
          ${statusChip(room.seconds ? t('safety.chat.interval', { seconds: room.seconds }) : t('safety.chat.off'))}
          ${button('slow', t('safety.chat.slow'), tools)}
          ${room.throughId ? button('clear-room', t('safety.chat.clear'), { ...tools, tone: 'danger' }) : ''}</div>`;
      }).join('')}</section>`;
  }

  registerView('chat-log', async function chatLog(root) {
    let places;
    try { [places] = await Promise.all([staffApi('/api/admin/places'), knowMyself()]); }
    catch (error) { return failure(root, error, () => chatLog(root)); }
    const worlds = places.universes.filter(world => world.shardId);
    const bar = filterBar(['universe', 'channel', 'author'], [
      { name: 'universe', label: t('people.universe'), required: true,
        value: String(worlds.find(world => world.id === 1)?.id ?? worlds[0]?.id ?? ''),
        options: [['', t('people.universe')], ...worlds.map(world => [world.id, `${world.name} (#${world.id})`])] },
      { name: 'channel', label: t('safety.chat.channel'), options: [['', t('safety.chat.all')], ...publicRooms.map(name => [name, named('safety.channel', name)])] },
      { name: 'author', label: t('safety.chat.author'), attributes: 'inputmode="numeric" pattern="[1-9][0-9]*"' },
      // Not kept in the address: it may quote somebody.
      { name: 'text', label: t('safety.chat.text'), type: 'search', attributes: 'maxlength="200" autocomplete="off"' }
    ]);
    root.innerHTML = `<section class="panel">${missingShards(places.unavailableShards || [])}${bar.html}<p class="field-hint">${say('safety.chat.recorded')}</p></section><section class="panel"><div data-list></div></section>`;
    const form = $('form', root);
    const list = $('[data-list]', root);
    const show = () => {
      const { universe, channel, author } = bar.read(form);
      const world = worlds.find(item => String(item.id) === universe);
      if (!world) return;
      const { shardId } = world;
      const text = form.elements.text.value.trim();
      let rooms = [];
      const read = async (filters, includeRooms = false) => {
        const data = await staffApi(`/api/admin/chat${search({ universeId: universe, ...filters })}`,
          { headers: { 'X-Universus-Universe': universe } });
        if (includeRooms) rooms = (data.rooms || []).filter(room => publicRooms.includes(room.channel));
        return data.lines;
      };
      const moderate = async (pressed, clear) => {
        const room = rooms.find(item => String(item.id) === pressed.dataset.id);
        if (!room || !can('content:moderate') || (clear && !room.throughId)) return;
        const title = clear ? t('safety.chat.clear') : t('safety.chat.slow');
        const result = await change(`/api/admin/universes/${Number(universe)}/chat/${clear ? 'clear' : 'slow'}`, {
          shardId, title, target: `${escapeHtml(world.name)} · ${escapeHtml(chatRoom(room))}`,
          effect: clear ? t('safety.chat.clear_effect', { id: String(room.throughId) }) : t('safety.chat.slow_effect'),
          fields: clear ? [] : [{ name: 'seconds', type: 'number', label: t('safety.chat.seconds'),
            required: true, value: String(room.seconds), attributes: 'min="0" max="3600" step="1"' }],
          confirm: title, tone: clear ? 'danger' : 'primary',
          body: ({ values }) => ({ channelId: room.id, ...(clear ? { throughId: room.throughId } : { seconds: Number(values.seconds.value) }) })
        });
        if (result) {
          done(clear ? t('safety.chat.cleared') : t('safety.chat.updated'));
          if (root.isConnected && pressed.isConnected) await show();
        }
      };
      let rows;
      const picked = pressed => rows.find(row => String(row.id) === pressed.dataset.id);
      const sanction = async (pressed, action, kind) => {
        const line = picked(pressed);
        if (!line?.authorId || line.authorId === ownId || !can('user:' + kind)) return;
        if (await action({ id: line.authorId, username: line.author, shardId }, line)) done(t(`people.${kind}.done`));
      };
      wireActions(list, {
        slow: pressed => moderate(pressed, false),
        'clear-room': pressed => moderate(pressed, true),
        warn: pressed => sanction(pressed, row => warnPlayer(row), 'warn'),
        ban: pressed => sanction(pressed, row => banPlayer(row), 'ban'),
        mute: pressed => sanction(pressed, row => mutePlayer(row), 'mute'),
        'mute-room': pressed => sanction(pressed, (row, line) => mutePlayer(row, line.channelId), 'mute'),
        'delete-line': async pressed => {
          const line = picked(pressed);
          if (line.deleted || !can('content:moderate') || !await deleteLine(line.id, shardId)) return;
          line.deleted = true;
          const item = pressed.closest('[data-line]');
          if (item?.isConnected) {
            item.outerHTML = logEntry(line, shardId);
            $('[data-counts]', list).innerHTML = logCounts(rows);
            $(`[data-line="${Number(line.id)}"] [data-act="copy"]`, list).focus();
          }
        },
        copy: async pressed => {
          try { await navigator.clipboard.writeText(picked(pressed).text); }
          catch { throw new Error(t('safety.chat.no_copy')); }
          done(t('safety.chat.copied'));
        },
        'by-author': pressed => {
          form.elements.universe.value = universe;
          form.elements.channel.value = '';
          form.elements.author.value = String(picked(pressed).authorId);
          form.elements.text.value = '';
          form.requestSubmit();
        },
        context: async pressed => {
          const line = picked(pressed);
          const target = $('[data-context]', pressed.closest('[data-line]'));
          if (target.hidden && !target.childElementCount) {
            const lines = await read({ channel: line.channel, beforeId: line.id, limit: 8 });
            if (!target.isConnected) return;
            target.innerHTML = lines.length ? `<ol class="talk">${lines.reverse().map(item =>
              `<li${item.deleted ? ' class="is-deleted"' : ''}><div class="log-meta">${logAuthor(item, shardId)} ${escapeHtml(lineName(item))} ${sent(item.sentAt)} ${item.deleted ? statusChip(t('safety.chat.deleted')) : ''}</div>${quote(item.text)}</li>`).join('')}</ol>` : emptyState(t('safety.chat.none'));
          }
          target.hidden = !target.hidden;
          pressed.setAttribute('aria-expanded', String(!target.hidden));
        }
      });
      return pagedList(list, {
        label: t('safety.chat.log'),
        load: ({ from, limit }) => read({ channel, authorId: author, text, beforeId: from, limit }, true),
        draw: page => {
          rows = page;
          const controls = roomControls(rooms, world);
          if (!page.length) return controls + emptyState(t('safety.chat.none'));
          return `${controls}<div class="panel-heading"><h2>${escapeHtml(world.name)} · ${say('safety.chat.log')}</h2>
            <span class="field-hint" data-counts>${logCounts(page)}</span></div>
            <ol class="talk public-log">${page.map(line => logEntry(line, shardId)).join('')}</ol>`;
        }
      });
    };
    bar.wire(form, show);
    finish(root);
    // Reading the log is put on record, so it opens only when somebody asks.
    if (query().has('universe') && form.checkValidity()) await show();
    else list.innerHTML = emptyState(t('safety.chat.ask'));
  });
