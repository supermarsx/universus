  // --- Time of day on planets and moons ---------------------------------------

  /**
   * The one clock for day and night in all pictures (IMG-017). A planet or
   * moon of the API has `day: { lengthSeconds, offsetSeconds, tidallyLocked, moon }`; with the time
   * of the server everybody sees the same hour there, also after a reload. The
   * player can choose day or night for all pictures; the browser remembers it.
   *
   *   daytime.at(place)     { part, night, changesAt, byHand }
   *                         part: 'day', 'dusk', 'night', 'dawn' or fixed 'twilight'
   *                         night: 0 to 1, how much of a night picture shows
   *                         changesAt: ms of the next part, or null
   *   { actual: true } on at or watch follows the clock even during a preview.
   *   daytime.look(place)   'day' or 'night', for pictures that have only these
   *   daytime.events(place)  dawn and dusk windows with sunrise and sunset in ms
   *   daytime.watch(place, listener)  calls at phase and light changes; returns
   *                         a function that ends it
   *   daytime.choice(), daytime.choose('auto' | 'day' | 'night')
   *
   * Without a place, or one without a day, it is day.
   */
  const daytime = (() => {
    const secure = window.location?.protocol === 'https:';
    const KEY = `${secure ? '__Host-' : ''}universus_daytime`;
    const CHOICES = ['auto', 'day', 'night'];
    /** Where each part begins, in days. Dusk and dawn are short. */
    const TWILIGHT = 0.06;
    const PARTS = [['dawn', 0], ['day', TWILIGHT], ['dusk', 0.5], ['night', 0.5 + TWILIGHT]];
    const LONGEST_TIMER = 3600 * 1000;
    const watchers = new Set();
    let timer = null;
    let chosen = null;

    function choice() {
      if (chosen) return chosen;
      let kept = null;
      try { kept = document.cookie.split('; ').find(item => item.startsWith(KEY + '='))?.slice(KEY.length + 1); } catch (_) { /* private mode */ }
      chosen = CHOICES.includes(kept) ? kept : 'auto';
      return chosen;
    }

    function cycle(place) {
      if (place?.day?.tidallyLocked) return null;
      const length = numeric(place?.day?.lengthSeconds) * 1000;
      if (!(length > 0)) return null;
      const now = serverNow();
      const offset = numeric(place.day.offsetSeconds) * 1000;
      const start = Math.floor((now + offset) / length) * length - offset;
      return { now, start, length };
    }

    // Keep an ongoing twilight visible through its end. Each half of the
    // day has its own next window, independent of any preview chosen by hand.
    function events(place) {
      const local = cycle(place);
      if (!local) return null;
      const { now, start, length } = local;
      const span = TWILIGHT * length;
      const windowAt = (from) => {
        const begins = now >= from + span ? from + length : from;
        return { begins, middle: begins + span / 2, ends: begins + span };
      };
      return { dawn: windowAt(start), dusk: windowAt(start + length / 2) };
    }

    function at(place, { actual = false } = {}) {
      const byHand = !actual && choice() !== 'auto';
      if (!byHand && place?.day?.tidallyLocked) return { part: 'twilight', night: 0, changesAt: null, byHand };
      const local = !byHand && cycle(place);
      if (!local) {
        const part = byHand ? choice() : 'day';
        return { part, night: part === 'night' ? 1 : 0, changesAt: null, byHand };
      }
      const { now, start, length } = local;
      const share = (now - start) / length;
      const index = PARTS.findLastIndex(([, from]) => share >= from);
      const [part, from] = PARTS[index];
      const until = PARTS[index + 1]?.[1] ?? 1;
      const soft = (share - from) / (until - from);
      const eased = soft * soft * (3 - 2 * soft);
      const night = { dawn: 1 - eased, day: 0, dusk: eased, night: 1 }[part];
      return { part, night, changesAt: start + until * length, byHand };
    }

    // The parent is backlit at local noon and full at midnight. The local
    // horizon crossings coincide with the centres of dawn and dusk.
    function parentPhase(place, { actual = false } = {}) {
      const local = cycle(place);
      if (!local) return { lit: 1, right: false };
      if (!actual && choice() !== 'auto') return { lit: choice() === 'night' ? 1 : 0, right: false };
      const { now, start, length } = local;
      const angle = ((now - start) / length - 0.25 - TWILIGHT / 2) * 2 * Math.PI;
      return { lit: (1 - Math.cos(angle)) / 2, right: (Math.sin(angle) > 0) !== !!place.scenery?.sunRight };
    }

    const light = ({ part, night }) => (night > 0.5 || (night === 0.5 && part === 'dusk') ? 'night' : 'day');
    function look(place) { return light(at(place)); }
    const stamp = (state) => `${state.part} ${state.byHand} ${light(state)}`;
    function nextChange(place, state) {
      if (!state.changesAt) return Infinity;
      if (state.part === 'dawn' || state.part === 'dusk') {
        const middle = state.changesAt - numeric(place.day.lengthSeconds) * 500 * TWILIGHT;
        if (middle > serverNow()) return middle;
      }
      return state.changesAt;
    }

    // Tiny globes share the timer without keeping references to removed nodes.
    let queued = false;
    function globeClock(place) {
      if (!place?.day) return '';
      if (!queued) {
        queued = true;
        queueMicrotask(() => { queued = false; tell(); });
      }
      return ` data-cycle="${numeric(place.day.lengthSeconds)}:${numeric(place.day.offsetSeconds)}${place.day.tidallyLocked ? ":1" : ""}" data-light="${look(place)}"`;
    }

    function tell() {
      window.clearTimeout(timer);
      timer = null;
      let next = Infinity;
      for (const watcher of [...watchers]) {
        const state = at(watcher.place, watcher.options);
        next = Math.min(next, nextChange(watcher.place, state));
        const seen = stamp(state);
        if (seen === watcher.seen) continue;
        watcher.seen = seen;
        watcher.listener(state);
      }
      for (const globe of document.querySelectorAll?.('[data-globe][data-cycle]') || []) {
        const [lengthSeconds, offsetSeconds, locked] = globe.dataset.cycle.split(':').map(Number);
        const place = { day: { lengthSeconds, offsetSeconds, tidallyLocked: locked === 1 } };
        const state = at(place);
        next = Math.min(next, nextChange(place, state));
        if (globe.dataset.light !== light(state)) globe.dataset.light = light(state);
      }
      if (Number.isFinite(next)) timer = window.setTimeout(tell, Math.min(LONGEST_TIMER, Math.max(50, next - serverNow() + 20)));
    }

    function watch(place, listener, options) {
      const state = at(place, options);
      const watcher = { place, listener, options, seen: stamp(state) };
      watchers.add(watcher);
      tell();
      return () => { watchers.delete(watcher); if (!watchers.size) tell(); };
    }

    function choose(value) {
      if (!CHOICES.includes(value)) return;
      chosen = value;
      try { document.cookie = `${KEY}=${value}; Path=/; SameSite=Lax; Max-Age=31536000${secure ? '; Secure' : ''}`; } catch (_) { /* private mode */ }
      tell();
    }

    // A computer that slept has missed its timers.
    document.addEventListener('visibilitychange', () => { if (document.visibilityState === 'visible') tell(); });
    document.addEventListener('universus:clock', tell);
    return { at, events, parentPhase, light, look, watch, choice, choose, globeClock };
  })();
