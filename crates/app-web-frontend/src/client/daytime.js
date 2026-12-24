  // --- Time of day on planets and moons ---------------------------------------

  /**
   * The one clock for day and night in all pictures (IMG-017). A planet or
   * moon of the API has `day: { lengthSeconds, offsetSeconds }`; with the time
   * of the server everybody sees the same hour there, also after a reload. The
   * player can choose day or night for all pictures; a tab remembers it.
   *
   *   daytime.at(place)     { part, night, changesAt, byHand }
   *                         part: 'day', 'dusk', 'night' or 'dawn'
   *                         night: 0 to 1, how much of a night picture shows
   *                         changesAt: ms of the next part, or null
   *   daytime.look(place)   'day' or 'night', for pictures that have only these
   *   daytime.watch(place, listener)  calls when `at` has a new part; returns
   *                         a function that ends it
   *   daytime.choice(), daytime.choose('auto' | 'day' | 'night')
   *
   * Without a place, or one without a day, it is day.
   */
  const daytime = (() => {
    const KEY = 'universus.daytime';
    const CHOICES = ['auto', 'day', 'night'];
    /** Where each part begins, in days. Dusk and dawn are short. */
    const PARTS = [['dawn', 0], ['day', 0.06], ['dusk', 0.5], ['night', 0.56]];
    const LONGEST_TIMER = 3600 * 1000;
    const watchers = new Set();
    let timer = null;
    let chosen = null;

    function choice() {
      if (chosen) return chosen;
      let kept = null;
      try { kept = window.sessionStorage.getItem(KEY); } catch (_) { /* private mode */ }
      chosen = CHOICES.includes(kept) ? kept : 'auto';
      return chosen;
    }

    function at(place) {
      const byHand = choice() !== 'auto';
      const length = numeric(place?.day?.lengthSeconds) * 1000;
      if (byHand || !(length > 0)) {
        const part = byHand ? choice() : 'day';
        return { part, night: part === 'night' ? 1 : 0, changesAt: null, byHand };
      }
      const now = serverNow();
      const passed = (((now + numeric(place.day.offsetSeconds) * 1000) % length) + length) % length;
      const share = passed / length;
      const index = PARTS.findLastIndex(([, from]) => share >= from);
      const [part, from] = PARTS[index];
      const until = PARTS[index + 1]?.[1] ?? 1;
      const soft = (share - from) / (until - from);
      const eased = soft * soft * (3 - 2 * soft);
      const night = { dawn: 1 - eased, day: 0, dusk: eased, night: 1 }[part];
      return { part, night, changesAt: now + (until - share) * length, byHand };
    }

    function look(place) { return at(place).night >= 0.5 ? 'night' : 'day'; }

    function tell() {
      window.clearTimeout(timer);
      timer = null;
      let next = Infinity;
      for (const watcher of [...watchers]) {
        const state = at(watcher.place);
        if (state.changesAt) next = Math.min(next, state.changesAt);
        const seen = `${state.part} ${state.byHand}`;
        if (seen === watcher.seen) continue;
        watcher.seen = seen;
        watcher.listener(state);
      }
      if (Number.isFinite(next)) timer = window.setTimeout(tell, Math.min(LONGEST_TIMER, Math.max(50, next - serverNow() + 20)));
    }

    function watch(place, listener) {
      const state = at(place);
      const watcher = { place, listener, seen: `${state.part} ${state.byHand}` };
      watchers.add(watcher);
      tell();
      return () => { watchers.delete(watcher); if (!watchers.size) { window.clearTimeout(timer); timer = null; } };
    }

    function choose(value) {
      if (!CHOICES.includes(value)) return;
      chosen = value;
      try { window.sessionStorage.setItem(KEY, value); } catch (_) { /* private mode */ }
      tell();
    }

    // A computer that slept has missed its timers.
    document.addEventListener('visibilitychange', () => { if (document.visibilityState === 'visible' && watchers.size) tell(); });
    return { at, look, watch, choice, choose };
  })();
