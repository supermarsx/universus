  // Only the chosen tab opens a fixed read-only view. Never send the staff
  // address or session data back to the game.
  async function listenForReview() {
    if (typeof BroadcastChannel !== 'function' || !(can('user:read') || can('content:moderate'))) return;
    const current = async () => {
      const state = await api('/api/admin/session', { fresh: true });
      return state.open && state.review;
    };
    const valid = id => Number.isSafeInteger(id) && id > 0;
    const tab = crypto.randomUUID();
    const edited = new WeakSet();
    document.addEventListener('input', event => {
      const content = event.target.closest?.('#content');
      if (content) edited.add(content);
    }, true);
    const busy = () => edited.has(document.querySelector('#content')) ||
      document.querySelector('dialog[open], #main.changing-page, #content [aria-busy="true"]');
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
      const { kind, target, room, requestId } = data;
      if (typeof requestId !== 'string' || requestId.length !== 36 || data.status || (data.tab && data.tab !== tab)) return;
      if (kind === 'chat') {
        if (!can('content:moderate') || !owner.chat || !['global', 'help', 'trade'].includes(room)) return;
      } else if (kind !== 'player' || !can('user:read') || !owner.player || room !== '') return;
      const reply = status => { if (!signedOut) channel.postMessage({ requestId, tab, status }); };
      if (!data.tab) return reply('ready');
      const run = async (confirmed = false) => {
        if (signedOut || sessionTimes.end() <= serverNow()) return;
        try {
          const fresh = await current();
          if (!fresh?.[kind] || fresh.userId !== owner.userId || fresh.universeId !== owner.universeId || fresh.shard !== owner.shard) throw new Error();
          const path = kind === 'player'
            ? '/players?id=' + target + '&shard=' + encodeURIComponent(fresh.shard)
            : '/chat-log?universe=' + fresh.universeId + '&channel=' + room + '&author=' + target;
          if (signedOut || sessionTimes.end() <= serverNow()) return;
          if (!confirmed && busy()) {
            reply('pending');
            notify({ id: 'review', text: t(kind === 'chat' ? 'people.review.chat' : 'people.review.player', { id: String(target) }),
              action: { label: t('people.review.open'), run: () => run(true) } });
            return;
          }
          const url = new URL(apiPrefix + path, location.origin);
          await visitStaffPage(url, 'push');
          reply(location.href === url.href ? 'opened' : 'failed');
        } catch {
          reply('failed');
          notify({ tone: 'danger', text: t('people.review.unavailable') });
        }
      };
      void run();
    };
  }
