
  // The gateway bounds each channel by both age and count. Pages are ordered
  // oldest first, and both cursors are exclusive. A new room owns a new reader.
  const CHAT_PAGE = 50;
  const CHAT_KEPT = 5000;
  const CHAT_EDIT_WINDOW = 30 * 60000;
  const CHAT_DELETE_WINDOW = 5 * 60000;
  const CHAT_AGE = 48 * 60 * 60 * 1000;

  // Only fold adjacent messages from the same identity within two minutes.
  // Keep the first visible name on history prepend, expiry and moderation.
  function groupChatLine(row, prior) {
    const current = row.dataset;
    const previous = prior?.dataset;
    const elapsed = Number(current.sent) - Number(previous?.sent);
    if (current.author && current.author === previous?.author && current.handle === previous.handle
        && current.avatar === previous.avatar && current.day === previous.day && current.role === previous.role && current.hasReply === undefined && elapsed >= 0 && elapsed < 120) {
      current.continued = '';
    } else delete current.continued;
  }

  /** Preserve a visible line, including its partial scroll offset. Measuring
   * the whole log would also count unrelated messages arriving at the end. */
  function chatAnchor(scroll, rows) {
    const top = scroll.getBoundingClientRect().top;
    let low = 0;
    let high = rows.length;
    while (low < high) {
      const mid = Math.floor((low + high) / 2);
      if (rows[mid].getBoundingClientRect().bottom <= top) low = mid + 1;
      else high = mid;
    }
    const row = rows[low];
    const before = row?.getBoundingClientRect().top;
    return () => {
      if (row?.isConnected) scroll.scrollTop += row.getBoundingClientRect().top - before;
    };
  }

  function chatHistory({ root, log, scroll, older, channel, lineHtml, toEnd, updateLine, expireTools }) {
    const live = () => !stopped && root.isConnected && log.isConnected;
    const deleted = new Set();
    const blocked = new Set();
    const expires = new Map();
    const editable = new Set();
    const edits = new Map();
    let list;
    let stopped = false;
    let loadingOlder = false;
    let catchingUp = false;
    let repeat = false;
    let expiryTimer;
    let pending = [];
    let lastTop = 0;
    let cursor;

    function stop() {
      stopped = true;
      window.clearTimeout(expiryTimer);
      scroll.removeEventListener('scroll', onScroll);
      older.removeEventListener('click', earlier);
    }

    function prune() {
      if (!live() || !list) return;
      window.clearTimeout(expiryTimer);
      const now = serverNow();
      const rows = list.children;
      const restore = chatAnchor(scroll, rows);
      let next = Infinity;
      let changed = false;
      for (const [key, until] of expires) {
        if (until <= now || deleted.has(key)) {
          const row = list.querySelector(`[data-line="${CSS.escape(key)}"]`);
          row?.remove();
          expires.delete(key);
          changed = true;
        } else next = Math.min(next, until);
      }
      while (rows.length > CHAT_KEPT) {
        expires.delete(rows[0].dataset.line);
        rows[0].remove();
        changed = true;
      }
      if (!rows.length || rows.length >= CHAT_KEPT) older.hidden = true;
      if (changed) {
        for (let i = 0; i < rows.length; i++) groupChatLine(rows[i], rows[i - 1]);
        pruneChatReplies(root);
        restore();
      }
      // Share the history timer across the entire room, including open menus.
      for (const row of editable) {
        const sent = Number(row.dataset.sent) * 1000;
        const del = $('[data-delete-line]', row);
        if (!row.isConnected || now >= sent + CHAT_EDIT_WINDOW || (now >= sent + CHAT_DELETE_WINDOW && !$('[data-edit-line]', row))) {
          expireTools(row);
          $('[data-chat-more]', row).remove();
          $('.chat-extra', row).remove();
          delete row.originalText;
          editable.delete(row);
          continue;
        }
        next = Math.min(next, sent + CHAT_EDIT_WINDOW);
        if (del && now >= sent + CHAT_DELETE_WINDOW) del.remove();
        else if (del) next = Math.min(next, sent + CHAT_DELETE_WINDOW);
      }
      if (Number.isFinite(next)) expiryTimer = window.setTimeout(prune, Math.max(1, next - now));
    }

    function edit(change) {
      const key = String(change.lineId);
      const at = unixOf(change.editedAt);
      if (!live() || deleted.has(key) || !Number.isFinite(at) || typeof change.text !== 'string') return;
      const row = list?.querySelector(`[data-line="${CSS.escape(key)}"]`);
      if (!row) {
        // A live edit can overtake the history response containing the original.
        if ((!list || loadingOlder || catchingUp) && at > (edits.get(key)?.at ?? 0)) edits.set(key, { at, change });
        if (edits.size > CHAT_KEPT) edits.delete(edits.keys().next().value);
        return;
      }
      if (at <= row.editedAt) return;
      const restore = chatAnchor(scroll, list.children);
      row.editedAt = at;
      if (editable.has(row)) row.originalText = change.text;
      updateLine(row, change);
      pruneChatReplies(root);
      restore();
    }

    function insert(lines, before = false) {
      const fresh = [];
      const now = serverNow();
      for (const line of lines) {
        const key = String(line.id);
        const until = unixOf(line.sentAt) * 1000 + CHAT_AGE;
        if (expires.has(key) || deleted.has(key) || blocked.has(String(line.authorId)) || !(until > now)) continue;
        expires.set(key, until);
        const pendingEdit = edits.get(key);
        edits.delete(key);
        fresh.push(pendingEdit && (!line.editedAt || pendingEdit.at > unixOf(line.editedAt))
          ? { ...line, text: pendingEdit.change.text, editedAt: pendingEdit.change.editedAt } : line);
      }
      if (!fresh.length) return;
      $('.empty-state', log)?.remove();
      const rows = list.children;
      const start = before ? 0 : rows.length;
      list.insertAdjacentHTML(before ? 'afterbegin' : 'beforeend', fresh.map(lineHtml).join(''));
      fresh.forEach((line, i) => {
        const row = rows[start + i];
        row.editedAt = line.editedAt ? unixOf(line.editedAt) : 0;
        if (row.classList?.contains('is-mine') && $('[data-chat-more]', row)) {
          row.originalText = line.text;
          editable.add(row);
        }
      });
      const end = before ? Math.min(fresh.length + 1, rows.length) : rows.length;
      for (let i = start; i < end; i++) groupChatLine(rows[i], rows[i - 1]);
      prune();
      pruneChatReplies(root);
    }

    function append(lines) {
      if (!live()) return;
      if (!list || catchingUp) { pending.push(...lines); return; }
      const follows = scroll.scrollHeight - scroll.scrollTop - scroll.clientHeight < 60;
      insert(lines);
      if (follows) toEnd();
    }

    function loaded(history) {
      if (!live()) return;
      log.innerHTML = '<ol class="chat-lines"></ol>';
      list = $('.chat-lines', log);
      cursor = history.lines[0]?.id;
      older.hidden = !history.hasMore || cursor == null;
      insert([...history.lines, ...pending]);
      pending = [];
      if (!list.children.length) list.insertAdjacentHTML('beforebegin', emptyState(t('social.chat.empty')));
      if (repeat) catchUp();
    }

    async function earlier() {
      if (older.hidden || loadingOlder || !live() || cursor == null) return;
      loadingOlder = true;
      older.setAttribute('aria-busy', 'true');
      try {
        const history = await api(`/api/chat/channels/${id(channel.id)}/lines?before=${id(cursor)}&limit=${CHAT_PAGE}`, { method: 'GET' });
        if (!live()) return;
        const restore = chatAnchor(scroll, list.children);
        const next = history.lines[0]?.id;
        log.setAttribute('aria-live', 'off');
        const focused = document.activeElement === older;
        older.hidden = !history.hasMore || next == null || String(next) === String(cursor);
        cursor = next;
        insert(history.lines, true);
        restore();
        lastTop = scroll.scrollTop;
        if (focused && older.hidden) scroll.focus({ preventScroll: true });
        window.setTimeout(() => { if (live()) log.setAttribute('aria-live', 'polite'); }, 0);
      } catch (error) {
        if (live()) tellRefusal(error, 'chat');
      } finally {
        loadingOlder = false;
        if (live()) older.removeAttribute('aria-busy');
      }
    }

    function onScroll() {
      const up = scroll.scrollTop < lastTop;
      lastTop = scroll.scrollTop;
      if (up && lastTop < 160) earlier();
    }

    // Keep the cursor of each page independent from concurrent socket events.
    // Never replace a reader's loaded history just because a gap spans pages.
    async function catchUp() {
      if (catchingUp || !list) { repeat = true; return; }
      catchingUp = true;
      repeat = false;
      const follows = () => scroll.scrollHeight - scroll.scrollTop - scroll.clientHeight < 60;
      let last = list.lastElementChild?.dataset.line;
      try {
        for (let count = 0; live() && count < CHAT_KEPT; count += CHAT_PAGE) {
          const query = last ? `after=${id(last)}&` : '';
          const answer = await captureApi(`/api/chat/channels/${id(channel.id)}/lines?${query}limit=${CHAT_PAGE}`, { method: 'GET' });
          if (!live() || !answer.ok) return;
          const { lines, hasMore } = answer.value;
          const follow = follows();
          if (!last) { cursor = lines[0]?.id; older.hidden = !hasMore || cursor == null; }
          insert(lines);
          if (follow) toEnd();
          const next = lines.at(-1)?.id;
          if (!last || !hasMore || next == null || String(next) === String(last)) break;
          last = next;
        }
      } finally {
        catchingUp = false;
        if (pending.length) append(pending.splice(0));
        if (repeat && live()) catchUp();
      }
    }

    older.hidden = true;
    older.removeAttribute('aria-busy');
    older.addEventListener('click', earlier);
    scroll.addEventListener('scroll', onScroll, { passive: true });
    return {
      loaded, append, catchUp, stop, edit,
      remove(key) { edits.delete(String(key)); deleted.add(String(key)); prune(); },
      block(author) {
        blocked.add(String(author));
        for (const row of list?.children ?? []) if (row.dataset.author === String(author)) deleted.add(row.dataset.line);
        prune();
      }
    };
  }
