  // --- Live connection ------------------------------------------------------

  /**
   * One WebSocket to `/ws` for the signed-in page. It comes back by itself,
   * waiting longer each time, and ends for good with the session.
   *
   * An event is a hint that something changed; the API has the truth. So after
   * a gap, or a slow first connection, listeners get `{ type: 'resync' }` and
   * load again. Every event also reaches the document as `universus:event`.
   */
  const realtime = (() => {
    const FIRST_WAIT = 1000;
    const LONGEST_WAIT = 60000;
    const CONNECT_LIMIT = 10000;
    const PING_EVERY = 25000;
    const ANSWER_LIMIT = 10000;
    /** A first connection that takes longer may have missed an event. */
    const QUICK_START = 1000;

    const listeners = new Set();
    const stateListeners = new Set();
    const seen = [];
    let socket = null;
    let state = 'idle';
    let running = false;
    let wasLive = false;
    let startedAt = 0;
    let failures = 0;
    let retryAt = 0;
    let retryTimer = 0;
    let connectTimer = 0;
    let steadyTimer = 0;
    let pingTimer = 0;
    let answerTimer = 0;

    // A WebSocket close carries no HTTP headers. Only a marked maintenance
    // response may change the reconnect label, never a generic 503 or timeout.
    let generation = 0;
    let updateSeen = -Infinity;
    function markedUpdate() {
      if (!running) return;
      updateSeen = performance.now();
      if (state === 'reconnecting') setState('updating');
    }
    document.addEventListener('universus:updating', markedUpdate);

    async function checkUpdate() {
      const current = generation;
      try {
        const response = await window.fetch('/ready', {
          cache: 'no-store', credentials: 'omit', redirect: 'error', signal: AbortSignal.timeout(5000)
        });
        if (generation === current && [502, 503].includes(response.status) &&
            response.headers.get('x-universus-update') === '1') markedUpdate();
      } catch (_) { /* A network failure alone says nothing about an update. */ }
    }

    function setState(next) {
      if (next === 'live' || next === 'stopped' || next === 'offline') {
        generation++;
        updateSeen = -Infinity;
      }
      state = next === 'reconnecting' && (state === 'updating' || performance.now() - updateSeen < 10000)
        ? 'updating' : next;
      stateListeners.forEach((listener) => listener({ state, failures, retryAt }));
    }

    function clearTimers() {
      [retryTimer, connectTimer, steadyTimer, answerTimer].forEach((timer) => window.clearTimeout(timer));
      window.clearInterval(pingTimer);
    }

    /** Forgets the socket at once: closing a dead one can take minutes. */
    function drop() {
      clearTimers();
      const old = socket;
      socket = null;
      if (!old) return;
      old.onopen = old.onmessage = old.onclose = old.onerror = null;
      old.close(1000);
    }

    function emit(event) {
      listeners.forEach((listener) => {
        try { listener(event); } catch (error) { console.error(error); }
      });
      document.dispatchEvent(new CustomEvent('universus:event', { detail: event }));
    }

    function connect() {
      if (!running || socket) return;
      window.clearTimeout(retryTimer);
      if (!navigator.onLine) return setState('offline');
      setState(failures || wasLive ? 'reconnecting' : 'connecting');
      const scheme = window.location.protocol === 'https:' ? 'wss:' : 'ws:';
      socket = new WebSocket(`${scheme}//${window.location.host}/ws`);
      connectTimer = window.setTimeout(lost, CONNECT_LIMIT);
      socket.onmessage = receive;
      socket.onclose = (event) => lost(event.code);
    }

    function receive(message) {
      window.clearTimeout(answerTimer);
      let frame;
      try { frame = JSON.parse(message.data); } catch (_) { return; }
      if (frame.type === 'ready') {
        window.clearTimeout(connectTimer);
        pingTimer = window.setInterval(ping, PING_EVERY);
        // A connection that breaks at once does not count as recovered.
        steadyTimer = window.setTimeout(() => { failures = 0; }, 20000);
        const missedSomething = wasLive || Date.now() - startedAt >= QUICK_START;
        wasLive = true;
        setState('live');
        if (missedSomething) emit({ type: 'resync' });
      } else if (frame.type === 'event') {
        if (seen.includes(frame.event_id)) return;
        seen.push(frame.event_id);
        if (seen.length > 200) seen.shift();
        let data = null;
        try { data = JSON.parse(frame.event); } catch (_) { /* plain text */ }
        emit({ type: 'event', channel: frame.channel, text: frame.event, data });
      }
    }

    function ping() {
      if (socket?.readyState !== WebSocket.OPEN) return;
      socket.send(JSON.stringify({ type: 'ping', nonce: null }));
      window.clearTimeout(answerTimer);
      answerTimer = window.setTimeout(lost, ANSWER_LIMIT);
    }

    function lost(code) {
      drop();
      if (!running) return;
      failures += 1;
      if (!navigator.onLine) return setState('offline');
      const longest = Math.min(LONGEST_WAIT, FIRST_WAIT * 2 ** (failures - 1));
      // Spread out, so that players do not all return in the same second.
      const wait = longest / 2 + Math.random() * longest / 2;
      retryAt = Date.now() + wait;
      retryTimer = window.setTimeout(connect, wait);
      setState('reconnecting');
      if (failures === 1 && state !== 'updating') checkUpdate();
      // The browser hides why a connection was refused. If the session is
      // over, this request finds out and leads to the sign-in page. A server
      // that ended it may also want the address verified, which only a game
      // route says.
      if (code === 1008) captureApi('/api/users/me');
      else if (failures % 3 === 0) captureApi('/api/auth/session');
    }

    function retryNow() {
      if (!running || state === 'live') return;
      drop();
      connect();
    }

    function start() {
      if (running) return;
      running = true;
      startedAt = Date.now();
      connect();
    }

    function stop() {
      running = false;
      drop();
      setState('stopped');
    }

    window.addEventListener('online', retryNow);
    window.addEventListener('offline', () => {
      if (!running) return;
      drop();
      setState('offline');
    });
    document.addEventListener('visibilitychange', () => {
      if (document.visibilityState === 'visible') retryNow();
    });
    signedOutHandlers.add(stop);

    return {
      start,
      stop,
      retryNow,
      /** Subscribes to events; returns a function that ends it. */
      on(listener) { listeners.add(listener); return () => listeners.delete(listener); },
      onState(listener) { stateListeners.add(listener); return () => stateListeners.delete(listener); }
    };
  })();

