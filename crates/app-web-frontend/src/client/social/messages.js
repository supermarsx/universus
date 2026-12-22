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
    form.addEventListener('submit', async (event) => { event.preventDefault(); const data = Object.fromEntries(new FormData(form)); try { const result = await api('/api/messages/send', { method: 'POST', body: jsonBody(data) }); feedback(form, `Message queued as ${result.messageId}.`); form.reset(); } catch (error) { feedback(form, error.message, true); } });
  }

