  // The account sheet decides which palette is available and handles fixed
  // schemes and the OS media query. This clock supplies only its light switch.
  (() => {
    let stop = null;
    let timer = null;
    const root = document.documentElement;
    const set = light => { root.dataset.themeClock = light ? 'light' : 'dark'; };

    function local() {
      const now = new Date();
      set(now.getHours() >= 7 && now.getHours() < 19);
      // Recheck manual clock and time zone changes at the next minute.
      timer = window.setTimeout(local, 60000 - now.getSeconds() * 1000 - now.getMilliseconds());
    }

    function sync() {
      stop?.();
      stop = null;
      window.clearTimeout(timer);
      timer = null;
      const mode = ofLook('--theme-mode');
      if (mode === 'local') return local();
      const planet = colony.current;
      if (mode !== 'planet' || !planet?.day) {
        delete root.dataset.themeClock;
        return;
      }
      const actual = { actual: true };
      const update = state => set(daytime.light(state) === 'day');
      update(daytime.at(planet, actual));
      stop = daytime.watch(planet, update, actual);
    }

    document.addEventListener('lookchange', sync);
    document.addEventListener('universus:colony', sync);
    document.addEventListener('visibilitychange', () => { if (!document.hidden) sync(); });
    window.addEventListener('pageshow', event => { if (event.persisted) sync(); });
    sync();
  })();
