  // Artwork lighting is a browser preference. Only the footer follows UTC.
  const daytime = (() => {
    const KEY = 'universus.daytime';
    const DAY = 86400000;
    const HALF = DAY / 2;
    const TWILIGHT = 30 * 60000;
    const watchers = new Set();
    let chosen = null;

    function choice() {
      if (!chosen) {
        try { chosen = window.localStorage.getItem(KEY); } catch (_) { /* private mode */ }
        if (chosen !== 'night') chosen = 'day';
      }
      return chosen;
    }

    function at() {
      const part = choice();
      return { part, night: part === 'night' ? 1 : 0, changesAt: null, byHand: true };
    }

    function globeClock(place) {
      return place?.day ? ` data-light="${choice()}"` : '';
    }

    function watch(_place, listener) {
      const entry = { listener };
      watchers.add(entry);
      return () => watchers.delete(entry);
    }

    function choose(value) {
      if (value !== 'day' && value !== 'night') return;
      if (value === choice()) return;
      chosen = value;
      try { window.localStorage.setItem(KEY, value); } catch (_) { /* private mode */ }
      for (const globe of document.querySelectorAll?.('[data-globe][data-light]') || []) {
        globe.dataset.light = value;
      }
      for (const entry of [...watchers]) entry.listener(at());
    }

    // Sunrise and sunset are centred at 06:00 and 18:00 server time.
    function events() {
      const now = serverNow();
      const midnight = Math.floor(now / DAY) * DAY;
      const windowAt = (time) => {
        const middle = now >= time + TWILIGHT / 2 ? time + DAY : time;
        return { begins: middle - TWILIGHT / 2, middle, ends: middle + TWILIGHT / 2 };
      };
      return { dawn: windowAt(midnight + HALF / 2), dusk: windowAt(midnight + HALF * 1.5) };
    }

    function phase() {
      const { dawn, dusk } = events();
      const now = serverNow();
      if (now >= dawn.begins) return 'dawn';
      if (now >= dusk.begins) return 'dusk';
      return dusk.begins < dawn.begins ? 'day' : 'night';
    }

    return { at, events, phase, look: choice, watch, choice, choose, globeClock };
  })();
