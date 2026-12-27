  const canManagePlayerEvents = () => can('game:events') && can('admin:manage');
  const playerEventNow = () => Math.floor(clock.now() / 1000);
  const eventUtc = seconds => new Date(seconds * 1000).toISOString().slice(0, 19).replace('T', ' ') + ' UTC';

  // This editor uses UTC even if the administrator changes time zones.
  FIELD_TYPES.eventUtc = {
    input: (field, value, attributes) => `<input ${attributes} type="datetime-local">`,
    read: (field, input) => Date.parse(input.value + 'Z') / 1000,
    show: (field, value) => eventUtc(value)
  };

  function playerEventIds(text) {
    const parts = text.trim().split(/[,\s]+/);
    if (!parts.length || parts.length > 100 || parts.some(id => !/^[1-9]\d*$/.test(id) || Number(id) > 2147483647)) return null;
    return new Set(parts).size === parts.length ? parts.map(Number) : null;
  }

  function playerEventState(event, now = playerEventNow()) {
    if (event.cancelled) return 'cancelled';
    if (now >= event.endsAt) return 'closed';
    if (event.enabled === false) return 'disabled';
    return now >= event.startsAt ? 'running' : 'scheduled';
  }

  function playerEventEditor(universe) {
    const universeId = Number(universe.id);
    // A retry after a network error must keep the original start and command.
    let submitted;
    const required = value => value ? '' : t('shell.field.required');
    return {
      title: `${t('configuration.timed.create')} · ${universe.name} #${universeId}`,
      text: t('configuration.timed.help'), confirm: t('configuration.timed.create'), isNew: true,
      fields: [
        { name: 'enabled', label: t('configuration.timed.enabled'), type: 'check', hint: t('configuration.timed.toggle_hint') },
        { name: 'title', label: t('configuration.name'), max: 100, check: required },
        { name: 'message', label: t('configuration.universes.notice'), type: 'area', max: 2000, rows: 4, check: required },
        { name: 'when', label: t('configuration.starts'), type: 'choice', options: [['now', t('configuration.conflict.now')], ['later', t('configuration.timed.later')]] },
        { name: 'startsAt', label: t('configuration.starts') + ' (UTC)', type: 'eventUtc', onlyIf: ['when', 'later'],
          check: value => Number.isInteger(value) && value > playerEventNow() && value <= playerEventNow() + 365 * 86400 ? '' : t('configuration.timed.date') },
        { name: 'duration', label: t('configuration.timed.duration'), type: 'choice',
          options: [...[15, 60, 360, 1440, 4320, 10080, 43200].map(minutes => [minutes, formatDuration(minutes * 60)]), ['custom', t('configuration.timed.custom')]] },
        { name: 'minutes', label: t('configuration.timed.minutes'), type: 'whole', min: 1, max: 43200, onlyIf: ['duration', 'custom'] },
        { name: 'audience', label: t('configuration.timed.audience'), type: 'choice', options: [['all', t('configuration.timed.all')], ['ids', t('configuration.timed.ids')]] },
        { name: 'playerIds', label: t('configuration.timed.ids'), type: 'area', max: 1400, onlyIf: ['audience', 'ids'],
          hint: t('configuration.timed.id_hint'), check: text => playerEventIds(text) ? '' : t('configuration.timed.id_hint') },
        { name: 'rewardDm', label: t('people.dark_matter'), type: 'whole', min: 0, max: 1000, hint: t('configuration.timed.reward') }
      ],
      values: { enabled: true, when: 'now', duration: 1440, rewardDm: 0 },
      preview: values => {
        submitted = null;
        const end = values.startsAt && eventUtc(values.startsAt + (values.minutes || values.duration) * 60);
        return end ? `<p>${escapeHtml(t('configuration.ends'))} ${escapeHtml(end)}</p>` : '';
      },
      request: values => {
        const { title, message, rewardDm, duration, minutes, audience, playerIds } = values;
        const startsAt = values.when === 'later' ? values.startsAt : playerEventNow();
        const endsAt = startsAt + (duration === 'custom' ? minutes : duration) * 60;
        const ids = audience === 'ids' ? playerEventIds(playerIds) : audience === 'all' ? [] : null;
        if (!ids) throw new Error(t('configuration.timed.id_hint'));
        submitted ||= { universeId, title, message, startsAt, endsAt, rewardDm, playerIds: ids, enabled: values.enabled !== false };
        return { path: '/api/admin/events', body: submitted };
      }
    };
  }

  function showPlayerEvents(target, universe) {
    if (!canManagePlayerEvents()) return;
    const universeId = Number(universe.id);
    const shard = universeOf({ universeId });
    const read = async () => {
      const { events } = await staffApi(`/api/admin/events?universeId=${universeId}`, { headers: shard });
      if (events.some(event => Number(event.universeId) !== universeId)) throw new Error(t('configuration.settings.unavailable'));
      return events;
    };
    return loadPanel(target, read, (events, seen, reload) => {
      const options = { seen, seenOnShard: true, shard, command: true, reload };
      const state = event => t(`configuration.seasons.state.${playerEventState(event)}`);
      const toggleLabel = event => t(event.enabled === false ? 'configuration.timed.enable' : 'configuration.timed.disable');
      const cancellable = event => !event.cancelled && event.endsAt > playerEventNow();
      const heading = `${t('configuration.timed.title')} · ${universe.name} #${universeId}`;
      const audience = event => event.playerIds.length ? event.playerIds.join(', ') : t('configuration.timed.all');
      target.innerHTML = section(heading, dataTable({
        caption: heading, rows: events, empty: t('configuration.timed.empty'), columns: [
          { label: t('configuration.name'), html: event => `<details class="long-text"><summary><bdi>${escapeHtml(event.title)}</bdi></summary><p dir="auto">${escapeHtml(event.message)}</p></details>` },
          { label: t('configuration.payments.state'), html: event => statusChip(state(event), SEASON_TONES[playerEventState(event)]) },
          { label: t('configuration.shop.period') + ' (UTC)', html: event => `${eventUtc(event.startsAt)}<span class="row-note">${eventUtc(event.endsAt)}</span>` },
          { label: t('configuration.timed.audience'), html: event => event.playerIds.length ? `<details><summary>${escapeHtml(t('configuration.timed.ids'))} (${event.playerIds.length})</summary><span class="long-text">${escapeHtml(audience(event))}</span></details>` : escapeHtml(audience(event)) },
          { label: t('people.dark_matter'), value: event => formatNumber(event.rewardDm), number: true },
          { label: t('configuration.timed.claims'), value: event => formatNumber(event.claims), number: true },
          { label: t('configuration.actions'), html: event => cancellable(event) ? actions(actButton('toggle-event', event.id, toggleLabel(event), event.title), actButton('cancel-event', event.id, t('configuration.timed.cancel'), event.title, 'danger')) : '-' }
        ]
      }), {
        text: t('configuration.timed.help'),
        action: actions(actButton('refresh-events', universeId, t('configuration.refresh')), actButton('new-event', universeId, t('configuration.timed.create')))
      });
      wireActions(target, {
        'refresh-events': reload,
        'new-event': () => changeSomething({ ...options, ...playerEventEditor(universe) }),
        'toggle-event': id => {
          const event = events.find(item => String(item.id) === id);
          if (!event || !cancellable(event)) return reload();
          const enabled = event.enabled === false;
          return changeSomething({
            ...options, title: `${toggleLabel(event)} · ${universe.name} #${universeId} · ${event.title} #${event.id}`,
            text: t('configuration.timed.toggle_hint'), confirm: toggleLabel(event),
            rows: [[t('configuration.payments.state'), state(event), state({ ...event, enabled })],
              [t('configuration.timed.audience'), '', audience(event)],
              [t('people.dark_matter'), '', formatNumber(event.rewardDm)],
              [t('configuration.ends'), '', eventUtc(event.endsAt)]],
            request: () => ({ path: `/api/admin/events/${event.id}/enabled`, body: { universeId, enabled } })
          });
        },
        'cancel-event': id => {
          const event = events.find(item => String(item.id) === id);
          if (!event || !cancellable(event)) return reload();
          return changeSomething({
            ...options, title: `${t('configuration.timed.cancel')} · ${universe.name} #${universeId} · ${event.title} #${event.id}`,
            text: t('configuration.timed.stop'), danger: true, confirm: t('configuration.timed.cancel'),
            rows: [[t('configuration.payments.state'), state(event), t('configuration.seasons.state.cancelled')]],
            request: () => ({ path: `/api/admin/events/${event.id}/cancel`, body: { universeId } })
          });
        }
      });
    }, shard);
  }
