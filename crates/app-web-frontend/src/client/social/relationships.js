  // A declaration is social only. On someone else's profile the private row
  // represents the viewer; action targets always refer to the other player.
  function relationshipPanel(player, mine, data) {
    const button = (action, label, peer, revision = '') =>
      `<button type="button" class="secondary compact-button" data-relationship="${action}" data-peer="${numeric(peer)}" data-revision="${numeric(revision)}">${escapeHtml(label)}</button>`;
    const rows = data.entries.map(entry => {
      const editable = Boolean(entry.revision);
      const peer = editable && !mine ? player : entry;
      const pending = entry.state === 'request';
      const status = pending ? (entry.incoming ? t('social.relations.incoming') : t('social.relations.outgoing'))
        : entry.state === 'war' ? t('social.relations.enemies') : t('social.relations.friends');
      const control = (action, label) => button(action, label, peer.id, entry.revision);
      const actions = [];
      if (editable) {
        if (pending && entry.incoming) actions.push(control('accept', t('social.relations.accept')));
        if (!pending) actions.push(entry.sharing ? control('hide', t('social.relations.hide')) : control('share', t('social.relations.share')));
        actions.push(control('cancel', pending ? (entry.incoming ? t('social.relations.decline') : t('shell.cancel')) : t('social.relations.remove')));
      }
      const visibility = !editable ? '' : entry.public ? t('social.relations.visible') : entry.sharing ? t('social.relations.waiting') : '';
      return `<li><div>${playerLink(peer.id, peer.username)} ${statusChip(status, entry.state === 'friends' ? 'good' : 'warn')}
        ${visibility ? `<small>${escapeHtml(visibility)}</small>` : ''}</div>
        ${actions.length ? `<div class="button-row">${actions.join('')}</div>` : ''}</li>`;
    });
    const start = !mine && data.canContact ? `<div class="button-row">
      ${button('request', t('social.relations.request'), player.id)}
      ${button('war', t('social.relations.war'), player.id)}</div>` : '';
    if (!rows.length && !start && !mine) return '';
    return `<section class="panel profile-relations">${panelHead(t('social.relations.title'))}
      <p class="field-hint">${escapeHtml(t('social.relations.hint'))}</p>${start}
      ${rows.length ? `<ul class="plain-list">${rows.join('')}</ul>` : ''}</section>`;
  }

  async function loadRelationships(slot, player, mine) {
    if (!slot || meta('staff-view')) return;
    const result = await captureApi(`/api/users/${id(player.id)}/relationships`, { fresh: true });
    if (!result.ok || !slot.isConnected || !Array.isArray(result.value?.entries)) return;
    slot.innerHTML = relationshipPanel(player, mine, result.value);
    wireDeeds(slot, '[data-relationship]', async button => {
      const { relationship: action, peer, revision } = button.dataset;
      const name = button.closest('li')?.querySelector('.player-link')?.textContent || player.username;
      const title = button.textContent + ' · ' + name;
      if (!await confirmAction({ title, text: t(action === 'cancel' ? 'social.relations.cooldown' : 'social.relations.hint'),
        confirm: button.textContent, danger: action === 'cancel' || action === 'war' })) return '';
      try {
        await api(`/api/users/${id(peer)}/relationships`, {
          method: 'PUT', body: jsonBody({ action, ...(Number(revision) ? { revision: Number(revision) } : {}) })
        });
      } catch (error) {
        if (error.status !== 400) throw error;
        notify({ tone: 'warn', text: t('social.relations.refused') });
        await loadRelationships(slot, player, mine);
        return '';
      }
      return t('social.saved');
    }, () => loadRelationships(slot, player, mine));
  }
