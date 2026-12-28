  // A review request carries only numeric public identifiers and an allowed
  // room. It can neither navigate to a supplied URL nor authorize any change.
  const staffReview = (() => {
    const valid = value => Number.isSafeInteger(value) && value > 0;
    const rooms = ['global', 'trade', 'help'];
    const supported = () => typeof BroadcastChannel === 'function' && !meta('staff-view');
    const eligible = (me, kind) => supported() && valid(me?.id) && valid(me.universeId)
      && me.reviewTools?.[kind] === true;
    const mode = me => document.body.dataset.reviewMode || me.reviewTools.mode;

    function control(me, target, room = '') {
      const kind = room ? 'chat' : 'player';
      if (!valid(target) || target === me.id || (room && !rooms.includes(room)) || !eligible(me, kind)) return '';
      const state = mode(me);
      return `<button type="button" class="secondary compact-button" data-review="${target}" data-review-room="${room}"
        data-review-owner="${me.id}" data-review-world="${me.universeId}" data-review-style="${state === 'highlight' ? 'highlight' : 'normal'}"${state === 'off' ? ' hidden' : ''}>
        ${icon('manage')}${escapeHtml(t(room ? 'account.look.review_chat' : 'account.look.review_player'))}</button>`;
    }
    function apply(value) {
      if (!['off','normal','highlight'].includes(value)) return;
      document.body.dataset.reviewMode = value;
      for (const button of $$('[data-review]')) {
        button.hidden = value === 'off';
        button.dataset.reviewStyle = value;
      }
    }
    async function request(button) {
      const { review, reviewRoom: room, reviewOwner, reviewWorld } = button.dataset;
      const target = Number(review);
      const kind = room ? 'chat' : 'player';
      if (!valid(target) || (room && !rooms.includes(room))) return;
      try {
        const me = await api('/api/users/me', { fresh: true });
        if (!eligible(me, kind) || me.reviewTools.mode === 'off' || target === me.id
          || Number(reviewOwner) !== me.id || Number(reviewWorld) !== me.universeId) throw new Error();
        const channel = new BroadcastChannel('universus.review.' + me.universeId + '.' + me.id);
        try {
          const requestId = crypto.randomUUID();
          const result = await new Promise(resolve => {
            let chosen;
            const timer = setTimeout(() => resolve(chosen ? 'failed' : 'offline'), 5000);
            channel.onmessage = ({ data }) => {
              if (data?.requestId !== requestId || typeof data.tab !== 'string') return;
              if (!chosen && data.status === 'ready') {
                chosen = data.tab;
                channel.postMessage({ requestId, tab: chosen, kind, target, room });
              } else if (chosen === data.tab && ['opened', 'pending', 'failed'].includes(data.status)) {
                clearTimeout(timer);
                resolve(data.status);
              }
            };
            channel.postMessage({ requestId, kind, target, room });
          });
          if (result === 'failed') throw new Error();
          notify({ id: 'review', text: result === 'opened' ? t('account.look.review_sent')
            : result === 'pending' ? t('account.look.review_pending') : t('account.look.review_offline') });
        } finally { channel.close(); }
      } catch {
        notify({ id: 'review', tone: 'danger', text: t('account.look.review_unavailable') });
      }
    }
    document.addEventListener('click', event => {
      const button = event.target.closest?.('[data-review]');
      if (button && !button.hidden && !button.disabled) withButtonLock(button, () => request(button));
    });
    return { control, apply, supported };
  })();
