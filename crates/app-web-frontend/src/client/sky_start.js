
  // --- The living sky behind the pages for signing in -------------------------
  // The still picture of the page is always there first. `sky.js` is loaded when
  // the page is done and idle, and what it draws fades in over that picture.
  // Whatever is missing, refused or too slow leaves the still picture.

  const LOW_BATTERY = .2;

  function startSky() {
    const address = meta('sky');
    const landing = !address && document.body.classList?.contains('landing-page');
    if (!address && !landing) return;
    const plain = ['(prefers-contrast: more)', '(forced-colors: active)'].map((wish) => window.matchMedia(wish));
    const refused = () => plain.some(({ matches }) => matches) || navigator.connection?.saveData === true;
    let choice = motionChoice.get();
    /** With less motion it stands still until the button is pressed: many computers ask for that by themselves. */
    const still = () => choice ? choice === 'still' : lessMotion.matches;
    let battery = null;
    let scene = null;
    let canvas = null;
    let button = null;
    let asked = false;
    let over = false;

    const empty = () => Boolean(battery && !battery.charging && battery.level <= LOW_BATTERY);
    /** Lets the sky move or stand still, as everything together wants it. */
    function follow() {
      if (over) return;
      const moves = !refused() && !empty() && document.visibilityState === 'visible' && !still();
      offerPause();
      button.textContent = still() ? t('public.sky.play') : t('public.sky.pause');
      button.dataset.playing = String(!still());
      button.hidden = refused() || empty();
      if (landing) {
        if (moves && !canvas) {
          canvas = document.createElement('div');
          canvas.className = 'landing-light';
          canvas.setAttribute('aria-hidden', 'true');
          document.body.prepend(canvas);
        }
        if (canvas) canvas.hidden = !moves;
        return;
      }
      if (moves && !asked) void load();
      if (!scene) return;
      // More contrast is wanted: back to the still picture. Otherwise it stops where it is.
      canvas?.classList.toggle('is-live', !refused());
      if (moves) scene.play(); else scene.pause();
    }
    function end() {
      over = true;
      button?.remove();
      canvas?.classList.remove('is-live');
      window.setTimeout(() => canvas?.remove(), 2000);
    }
    function offerPause() {
      if (button) return;
      button = document.createElement('button');
      button.type = 'button';
      button.className = 'link-button sky-pause';
      button.addEventListener('click', () => {
        // Kept here as well: a browser may refuse the cookie.
        choice = still() ? 'always' : 'still';
        motionChoice.set(choice);
        applyMotion();
        follow();
      });
      $('.footer-links .languages')?.after(button);
    }
    const script = (src) => new Promise((done, failed) => {
      const node = document.createElement('script');
      node.src = src;
      node.addEventListener('load', done);
      node.addEventListener('error', failed);
      document.head.append(node);
    });
    async function picture(src) {
      const image = new Image();
      image.src = src;
      await image.decode();
      return image;
    }
    async function load() {
      asked = true;
      try {
        const { surface, band, moon } = $('meta[name="sky"]').dataset;
        const [first, second, third] = await Promise.all([picture(surface), picture(band), picture(moon), script(address)]);
        scene = window.universusSky.open({
          pictures: { surface: first, band: second, moon: third },
          weak: (navigator.hardwareConcurrency || 4) <= 2 || (navigator.deviceMemory || 4) <= 2,
          place(next) {
            next.className = 'sky';
            next.setAttribute('aria-hidden', 'true');
            document.body.prepend(next);
          },
          begin(next) { canvas = next; follow(); },
          ended: end
        });
        if (!scene) return end();
        follow();
      } catch (_) { end(); }
    }

    [lessMotion, ...plain].forEach((wish) => wish.addEventListener('change', follow));
    document.addEventListener('visibilitychange', follow);
    const begin = () => {
      const idle = window.requestIdleCallback || ((run) => window.setTimeout(run, 30));
      idle(async () => {
        try {
          battery = await navigator.getBattery?.() ?? null;
          ['levelchange', 'chargingchange'].forEach((name) => battery?.addEventListener(name, follow));
        } catch (_) { /* not told */ }
        follow();
      }, { timeout: 180 });
    };
    if (document.readyState === 'complete') begin(); else window.addEventListener('load', begin, { once: true });
  }
