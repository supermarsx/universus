  async function loadNotifications(root) {
    const list = $('#notification-list', root); const reload = () => loadNotifications(root);
    loading(list, 'Checking command alerts…');
    try {
      const notifications = await api('/api/notifications?limit=50');
      list.innerHTML = notifications.length ? notifications.map((item) => `<article class="notification-row ${item.readAt || item.read ? '' : 'unread'}"><div><span class="eyebrow">${escapeHtml(item.category || 'system')} · priority ${escapeHtml(item.priority)}</span><h3>${escapeHtml(item.title)}</h3><p>${escapeHtml(item.message)}</p>${item.metadata?.event === 'joint_attack_invitation' ? `<a href="/fleet?join=${id(item.metadata.groupId)}">${escapeHtml(t('gameplay.joint.join'))}</a>` : ''}</div>${item.readAt || item.read ? '<span class="status-chip">Read</span>' : `<button type="button" class="secondary mark-read" data-notification="${escapeHtml(item.id)}">Mark read</button>`}</article>`).join('') : '<div class="empty-state">All clear. No notifications have been issued.</div>';
      $$('.mark-read', list).forEach((button) => button.addEventListener('click', async () => { try { await api(`/api/notifications/${button.dataset.notification}/read`, { method: 'POST' }); reload(); } catch (error) { button.textContent = error.message; } }));
      finish(list);
    } catch (error) { failure(list, error, reload); }
    $('#mark-all-read', root).addEventListener('click', async () => { try { await api('/api/notifications/read-all', { method: 'POST' }); reload(); } catch (error) { $('#notification-feedback', root).textContent = error.message; } });
  }

