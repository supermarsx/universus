  // Reads share a socket. Only the server holds the session token. Never
  // replay a write after losing a connection.
  let staffSocket;
  let requestNumber = 0;
  const awaitingRead = new Map();
  const staffTab = crypto.randomUUID();

  function staffRequest(url, init) {
    const path = url.slice(apiPrefix.length);
    if (changesSomething(init)) init.headers.set('X-Admin-Tab', staffTab);
    if (!path.startsWith('/api/admin/') || (init.method || 'GET') !== 'GET' ||
        staffSocket?.readyState !== 1 || awaitingRead.size >= 16) return fetch(url, init);
    const id = ++requestNumber;
    return new Promise((resolve, reject) => {
      const abort = () => { awaitingRead.delete(id); reject(init.signal.reason); };
      if (init.signal.aborted) return abort();
      init.signal.addEventListener('abort', abort, { once: true });
      awaitingRead.set(id, (answer) => {
        awaitingRead.delete(id);
        init.signal.removeEventListener('abort', abort);
        if (!answer) return resolve(fetch(url, init));
        const headers = new Headers({ 'Content-Type': 'application/json' });
        if (answer.retry) headers.set('Retry-After', answer.retry);
        resolve(new Response(answer.body || null, { status: answer.status, headers }));
      });
      staffSocket.send(JSON.stringify({ id, path, universe: init.headers.get('X-Universus-Universe'), shard: init.headers.get('X-Universus-Shard') }));
    });
  }

  function startStaffSocket() {
    if (!window.WebSocket) return;
    let backoff = 1000;
    let reconnect;
    let refresh;
    let pending = false;
    let connected = false;
    const queue = (delay = 350) => {
      pending = true;
      if (!refresh && !document.hidden && !signedOut) refresh = setTimeout(update, delay);
    };
    let lastInput = Date.now();
    const update = () => {
      refresh = null;
      if (signedOut || !page?.root.isConnected || document.hidden) return;
      const root = page.root;
      // Do not keep an idle operator signed in as other people make changes.
      if (Date.now() - lastInput > 30000 || sessionTimes.end() <= serverNow()) return;
      if (pendingVisit || $('dialog[open]') || root.matches('[aria-busy=true]')) return queue(1000);
      pending = false;
      // The chat appends messages without replacing the focused composer.
      if (root.dataset.view === 'staff-chat') return page.refreshChat?.();
      if (root.dataset.view === 'overview' && !$('#content :focus')) page.load(root);
      else if (!$('#content :focus, #content form, #content input, #content textarea, #content [contenteditable]')) restartView(root);
      else notify({ id: 'updates', text: t('admin.live.changed'), action: {
        label: t('overview.refresh'), run: () => { if (root.isConnected && !$('dialog[open]')) restartView(root); }
      } });
    };
    const connect = () => {
      if (signedOut || document.hidden || Date.now() - lastInput > 30000 || sessionTimes.end() <= serverNow() ||
          staffSocket?.readyState === 0 || staffSocket?.readyState === 1) return;
      const url = new URL(apiPrefix + '/live', location.href);
      url.protocol = location.protocol === 'https:' ? 'wss:' : 'ws:';
      const socket = staffSocket = new WebSocket(url);
      socket.onopen = () => {
        backoff = 1000;
        socket.send('tab:' + staffTab);
        staffLinkGeneration++;
        showStaffUpdate(false);
        document.documentElement.dataset.live = 'connected';
        if (connected || page?.refreshChat) queue();
        connected = true;
      };
      socket.onmessage = ({ data }) => {
        if (data === 'changed') {
          queue();
          return;
        }
        const answer = JSON.parse(data);
        awaitingRead.get(answer.id)?.(answer);
      };
      socket.onclose = () => {
        if (document.documentElement.dataset.live !== 'updating') document.documentElement.dataset.live = 'offline';
        awaitingRead.forEach((reply) => reply(null));
        if (signedOut) return;
        reconnect = setTimeout(connect, backoff);
        backoff = Math.min(30000, backoff * 2);
      };
    };
    const active = () => {
      const idle = Date.now() - lastInput > 30000;
      lastInput = Date.now();
      if (pending || (idle && page?.refreshChat)) queue();
      if (staffSocket?.readyState === 3 || !staffSocket) connect();
    };
    document.addEventListener('pointerdown', active);
    document.addEventListener('keydown', active);
    document.addEventListener('visibilitychange', () => { if (!document.hidden) active(); });
    signedOutHandlers.add(() => {
      clearTimeout(refresh);
      clearTimeout(reconnect);
      staffSocket?.close();
    });
    connect();
  }
