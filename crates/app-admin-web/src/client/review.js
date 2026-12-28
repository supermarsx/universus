  // Passive requests never extend a staff session. The channel cannot read
  // from this tab. The operator must explicitly open a fixed, read-only view.
  async function listenForReview() {
    if (typeof BroadcastChannel !== 'function' || !(can('user:read') || can('content:moderate'))) return;
    const current = async () => {
      const state = await api('/api/admin/session', { fresh: true });
      return state.open && state.review;
    };
    const valid = id => Number.isSafeInteger(id) && id > 0;
    let owner;
    let channel;
    try {
      owner = await current();
      if (signedOut || !valid(owner?.userId) || !valid(owner.universeId) || !owner.shard || !(owner.player || owner.chat)) return;
      channel = new BroadcastChannel('universus.review.' + owner.universeId + '.' + owner.userId);
    } catch { return; }
    signedOutHandlers.add(() => channel.close());
    channel.onmessage = ({ data }) => {
      if (signedOut || sessionTimes.end() <= serverNow() || !data || !valid(data.target) || data.target === owner.userId) return;
      const { kind, target, room } = data;
      if (kind === 'chat') {
        if (!can('content:moderate') || !owner.chat || !['global', 'help', 'trade'].includes(room)) return;
      } else if (kind !== 'player' || !can('user:read') || !owner.player || room !== '') return;
      const run = async () => {
        if (signedOut || sessionTimes.end() <= serverNow()) return;
        try {
          const fresh = await current();
          if (!fresh?.[kind] || fresh.userId !== owner.userId || fresh.universeId !== owner.universeId || fresh.shard !== owner.shard) throw new Error();
          const path = kind === 'player'
            ? '/players?id=' + target + '&shard=' + encodeURIComponent(fresh.shard)
            : '/chat-log?universe=' + fresh.universeId + '&channel=' + room + '&author=' + target;
          location.assign(apiPrefix + path);
        } catch { notify({ tone: 'danger', text: t('people.review.unavailable') }); }
      };
      notify({ id: 'review', text: t(kind === 'chat' ? 'people.review.chat' : 'people.review.player', { id: String(target) }),
        action: { label: t('people.review.open'), run } });
    };
  }
