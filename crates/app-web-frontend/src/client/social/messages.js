  async function loadMessages(root) {
    const list = $('#message-list', root); const detail = $('#message-detail', root);
    const reload = () => loadMessages(root);
    loading(list, 'Receiving encrypted messages…');
    try {
      const messages = await api('/api/messages');
      list.innerHTML = messages.length ? messages.map((message) => `<button type="button" class="message-row ${message.unread ? 'unread' : ''}" data-message="${escapeHtml(message.id)}"><span class="unread-dot"></span><span><strong>${escapeHtml(message.subject)}</strong><small>${escapeHtml(message.from)}</small></span><time>${new Date(message.sentAt).toLocaleString()}</time></button>`).join('') : '<div class="empty-state">Inbox zero achieved. No messages are waiting.</div>';
      $$('.message-row', list).forEach((button) => button.addEventListener('click', async () => { loading(detail, 'Decrypting message…'); try { const message = await api(`/api/messages/${encodeURIComponent(button.dataset.message)}`); detail.innerHTML = `<article class="message-detail"><span class="eyebrow">From ${escapeHtml(message.from)}</span><h2>${escapeHtml(message.subject)}</h2><p>${escapeHtml(message.body)}</p></article>`; finish(detail); button.classList.remove('unread'); } catch (error) { failure(detail, error, () => button.click()); } }));
      finish(list);
    } catch (error) { failure(list, error, reload); }
    const form = $('#compose-form', root);
    // One key for one message, so that sending the same again after an error stores it once.
    let pending = null;
    form.addEventListener('submit', async (event) => { event.preventDefault(); const data = Object.fromEntries(new FormData(form)); const written = JSON.stringify(data); if (pending?.written !== written) pending = { written, commandId: globalThis.crypto?.randomUUID?.() || `message-${Date.now()}-${Math.random().toString(16).slice(2)}` }; try { await api('/api/messages/send', { method: 'POST', body: jsonBody({ ...data, commandId: pending.commandId }) }); pending = null; feedback(form, 'Message sent.'); form.reset(); } catch (error) { feedback(form, error.message, true); } });
  }

