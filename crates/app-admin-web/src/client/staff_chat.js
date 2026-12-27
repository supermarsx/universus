  // Private to the staff site. Channel numbers are local to a shard, so keep
  // the universe in every selection, draft, command and request.
  registerView('staff-chat', async root => {
    const label = key => escapeHtml(t(key));
    const keyOf = channel => `${channel.universeId}/${channel.id}`;
    const headers = universeId => ({ 'X-Universus-Universe': String(universeId) });
    const nameOf = channel => channel.isGeneral ? t('admin.chat.general') : channel.name + (channel.archived ? ' · ' + t('admin.chat.archived') : '');
    const drafts = new Map();
    const commands = new Map();
    let channels = [];
    let current;
    let shownOptions;
    let shownScopes;
    let last = 0;
    let busy = false;
    let pending = false;
    let sending = false;
    let manageable = new Set();
    let editing;
    loading(root, t('admin.chat.loading'));
    let initial;
    try { initial = await staffApi('/api/admin/chat/channels'); } catch (error) { return failure(root, error); }
    if (!root.isConnected) return;
    root.innerHTML = `<div class="panel staff-chat">
      <div class="staff-chat-bar">
        <label>${label('admin.chat.channel')}<select data-channel></select></label>
        <button type="button" class="secondary compact-button" data-refresh>${label('overview.refresh')}</button>
      </div>
      <details hidden><summary>${label('admin.chat.create')}</summary>
        <form class="staff-chat-bar" method="post">
          <label>${label('people.universe')}<select name="universe" required></select></label>
          <label>${label('admin.chat.name')}<input name="channel" required maxlength="48" autocomplete="off"></label>
          <button type="submit">${label('admin.chat.create')}</button>
        </form></details>
      <p class="callout" data-missing hidden>${label('admin.chat.missing')}</p>
      <h2 dir="auto"></h2>
      <details data-manage hidden><summary>${label('admin.chat.manage')}</summary>
        <form class="staff-chat-bar" method="post">
          <label>${label('admin.chat.name')}<input name="rename" maxlength="48" autocomplete="off" required></label>
          <label>${label('admin.chat.state')}<select name="state">
            <option value="open">${label('admin.chat.open')}</option>
            <option value="archived">${label('admin.chat.archived')}</option>
          </select></label>
          <button type="submit">${label('admin.chat.save')}</button>
        </form>
        <p class="field-hint">${label('admin.chat.archive_hint')}</p>
      </details>
      <p class="callout" data-readonly hidden>${label('shell.error.staff_chat_archived')}</p>
      <div class="staff-log" role="log" aria-live="polite" aria-relevant="additions" tabindex="0" aria-label="${label('admin.chat.title')}"></div>
      <button type="button" class="secondary compact-button" data-jump hidden>${label('admin.chat.jump')}</button>
      <p role="status" class="form-feedback" data-state></p>
      <form class="staff-compose" method="post" autocomplete="off">
        <label>${label('admin.chat.message')}<textarea name="message" rows="2" required maxlength="1000" dir="auto"></textarea></label>
        <button type="submit">${label('admin.chat.send')}</button>
      </form>
      <p class="field-hint">${label('admin.chat.hint')}</p></div>`;
    const picker = $('[data-channel]', root);
    const create = $('details form', root);
    const manager = $('[data-manage]', root);
    const editor = $('form', manager);
    const scope = create.elements.universe;
    const compose = $('.staff-compose', root);
    const message = compose.elements.message;
    const log = $('.staff-log', root);
    const status = $('[data-state]', root);
    const jump = $('[data-jump]', root);
    const atBottom = () => log.scrollHeight - log.clientHeight - log.scrollTop < 36;
    const bottom = () => { log.scrollTop = log.scrollHeight; jump.hidden = true; };
    const failed = error => {
      status.classList.add('is-error');
      status.textContent = error.message;
    };
    const clear = () => { status.classList.remove('is-error'); status.textContent = ''; };
    const enable = () => {
      picker.disabled = sending || !channels.length;
      message.disabled = sending || !current || Boolean(current.archived);
      $('[data-readonly]', root).hidden = !current?.archived;
      manager.hidden = !current || current.isGeneral || !manageable.has(current.universeId);
      for (const field of editor.elements) field.disabled = sending || manager.hidden;
      $('button', compose).disabled = message.disabled || !message.value.trim();
      $('button', create).disabled = sending;
      create.elements.channel.disabled = sending;
      scope.disabled = sending;
    };
    function choose(channel) {
      manager.open = false;
      if (current) drafts.set(keyOf(current), message.value);
      current = channel;
      picker.value = current ? keyOf(current) : '';
      message.value = current ? drafts.get(keyOf(current)) || '' : '';
      $('h2', root).textContent = current ? `${current.universeName} · #${nameOf(current)}` : t('admin.chat.none');
      log.replaceChildren();
      last = 0;
      jump.hidden = true;
      clear();
      enable();
    }
    function list({ channels: rows, scopes, unavailableShards }, selected) {
      const universe = scope.value;
      channels = rows;
      const title = row => `${row.name} (#${row.id})`;
      const allowed = scopes.filter(item => item.canCreate);
      manageable = new Set(allowed.map(item => item.id));
      const option = (id, name) => `<option value="${escapeHtml(id)}" dir="auto">${escapeHtml(name)}</option>`;
      const options = scopes.map(item => `<optgroup label="${escapeHtml(title(item))}">${channels
        .filter(row => row.universeId === item.id)
        .map(row => option(keyOf(row), '#' + nameOf(row))).join('')}</optgroup>`).join('');
      if (shownOptions !== options) picker.innerHTML = shownOptions = options;
      $('details', root).hidden = !allowed.length;
      const places = allowed.map(item => option(String(item.id), title(item))).join('');
      if (shownScopes !== places) scope.innerHTML = shownScopes = places;
      if (allowed.some(item => String(item.id) === universe)) scope.value = universe;
      $('[data-missing]', root).hidden = !unavailableShards?.length;
      const next = channels.find(row => keyOf(row) === selected);
      // A missing shard must never redirect a draft to a different universe.
      if (!current || !next || keyOf(current) !== selected) choose(next || (!selected ? channels[0] : null));
      else {
        picker.value = selected;
        if (current.revision !== next.revision) {
          current = next;
          $('h2', root).textContent = current.universeName + ' · #' + nameOf(current);
        }
      }
      enable();
    }
    function append(lines, own) {
      const follow = own || !last || atBottom();
      for (const line of lines) {
        if (line.id <= last) continue;
        last = line.id;
        log.insertAdjacentHTML('beforeend', `<article${line.mine ? ' class="mine"' : ''}>
          <div><bdi>${escapeHtml(line.name)}</bdi><time datetime="${new Date(line.sentAt * 1000).toISOString()}">${escapeHtml(formatDateTime(line.sentAt * 1000))}</time></div>
          <p dir="auto">${escapeHtml(line.text)}</p></article>`);
      }
      while (log.childElementCount > 300) log.firstElementChild.remove();
      if (follow) bottom();
      else if (lines.length) jump.hidden = false;
    }
    async function read({ refresh = false, own = false } = {}) {
      if (busy) { pending = true; return; }
      busy = true;
      try {
        if (refresh) {
          const updated = await staffApi('/api/admin/chat/channels');
          if (!root.isConnected) return;
          list(updated, current && keyOf(current));
        }
        const target = current;
        if (!target) return;
        for (;;) {
          const result = await staffApi(`/api/admin/chat/channels/${target.id}/lines?after=${last}`, { headers: headers(target.universeId) });
          if (!root.isConnected || current !== target) return;
          const before = last;
          append(result.lines, own);
          if (!result.hasMore || last === before) break;
        }
        if (!last && !status.classList.contains('is-error')) status.textContent = t('admin.chat.empty');
        else if (last && !status.classList.contains('is-error')) clear();
      } catch (error) { if (root.isConnected) failed(error); }
      finally {
        busy = false;
        if (pending && root.isConnected) { pending = false; await read({ refresh: true }); }
      }
    }

    async function write(form, target, value) {
      if (sending || !value || target?.archived) return;
      sending = true;
      enable();
      clear();
      const universeId = target?.universeId ?? Number(scope.value);
      const key = target ? keyOf(target) : 'create/' + universeId;
      if (commands.get(key)?.value !== value) commands.set(key, { value, id: crypto.randomUUID() });
      const commandId = commands.get(key).id;
      try {
        const request = { headers: headers(universeId), body: jsonBody(target
          ? { text: value, commandId } : { name: value, universeId, commandId }) };
        const response = target
          ? await staffApi(`/api/admin/chat/channels/${target.id}/lines`, { method: 'POST', ...request })
          : await staffApi('/api/admin/chat/channels', { method: 'POST', ...request });
        commands.delete(key);
        if (!root.isConnected) return;
        if (target) {
          drafts.delete(key);
          if (current && keyOf(current) === key) message.value = '';
          // Read from the last cursor so concurrent replies are included.
          await read({ own: true });
        } else {
          form.elements.channel.value = '';
          $('details', root).open = false;
          const updated = await staffApi('/api/admin/chat/channels');
          if (!root.isConnected) return;
          list(updated, keyOf(response.channel));
          await read();
        }
      } catch (error) { failed(error); }
      finally {
        sending = false;
        enable();
        if (root.isConnected && !$('dialog[open]')) {
          const field = !target && $('details', root).open ? create.elements.channel : message;
          field.focus({ preventScroll: true });
        }
      }
    }
    log.addEventListener('scroll', () => { if (atBottom()) jump.hidden = true; });
    jump.addEventListener('click', () => { bottom(); log.focus(); });
    picker.addEventListener('change', () => { choose(channels.find(row => keyOf(row) === picker.value)); read(); });
    $('[data-refresh]', root).addEventListener('click', () => { clear(); read({ refresh: true }); });
    message.addEventListener('input', enable);
    message.addEventListener('keydown', event => {
      if (event.key !== 'Enter' || event.shiftKey || event.isComposing || event.keyCode === 229) return;
      event.preventDefault();
      if (!event.repeat && message.value.trim()) compose.requestSubmit();
    });
    compose.addEventListener('submit', event => {
      event.preventDefault();
      if (current) write(compose, current, message.value.trim());
    });
    create.addEventListener('submit', event => {
      event.preventDefault();
      if (scope.value) write(create, null, create.elements.channel.value.trim());
    });
    $('summary', manager).addEventListener('click', () => {
      if (manager.open || manager.hidden || !current) return;
      editing = { ...current };
      editor.elements.rename.value = editing.name;
      editor.elements.state.value = editing.archived ? 'archived' : 'open';
    });
    editor.addEventListener('submit', async event => {
      event.preventDefault();
      if (sending || manager.hidden || !manager.open || !editing || keyOf(editing) !== keyOf(current)) return;
      const { universeId, id, revision } = editing;
      const edit = { id, revision, name: editor.elements.rename.value.trim(), archived: editor.elements.state.value === 'archived' };
      sending = true;
      enable();
      try {
        await staffApi('/api/admin/chat/channels', { method: 'POST', headers: headers(universeId), body: jsonBody({ universeId, edit }) });
        manager.open = false;
        clear();
        await read({ refresh: true });
        $('summary', manager).focus();
      } catch (error) { failed(error); }
      finally { sending = false; enable(); }
    });
    list(initial);
    page.refreshChat = () => read({ refresh: true });
    finish(root);
    await read();
  });
