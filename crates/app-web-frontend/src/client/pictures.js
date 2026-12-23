  // --- Pictures of planets and moons ----------------------------------------

  /**
   * A place's picture may still be in the making. Its address then gives a
   * typical planet of the same kind, and `picturesPending` of the API names it.
   * The page asks about all such pictures at once and swaps those that are
   * ready, without a reload.
   */
  const pictures = (() => {
    const FIRST_WAIT = 2000;
    const LONGEST_WAIT = 30000;
    const MOST_AT_ONCE = 40;
    /** Ready since this page was loaded. The browser may still hold the stand-in under the plain address. */
    const ready = new Set();
    let timer = null;
    let wait = FIRST_WAIT;

    const nameOf = (address) => String(address || '').split('?')[0].split('/').pop();
    const addressOf = (path) => (ready.has(nameOf(path)) ? `${path}?drawn` : path);

    function schedule(soon) {
      if (soon) { wait = FIRST_WAIT; window.clearTimeout(timer); timer = null; }
      timer ??= window.setTimeout(check, wait);
    }

    /** Only what the browser really shows: `currentSrc` is empty until a lazy picture is near. */
    const shownWaiting = () => $$('img[data-waiting]')
      .map((image) => ({ image, name: nameOf(image.currentSrc) }))
      .filter(({ image, name }) => name && image.dataset.waiting.split(' ').includes(name));

    async function check() {
      timer = null;
      if (signedOut || !$('img[data-waiting]')) return;
      const waiting = shownWaiting();
      const names = [...new Set(waiting.map(({ name }) => name))].slice(0, MOST_AT_ONCE);
      if (names.length && document.visibilityState === 'visible') {
        const answer = await captureApi(`/api/planet-images?names=${names.join(',')}`);
        const drawn = answer.ok ? answer.value.drawn : [];
        drawn.forEach((name) => ready.add(name));
        await Promise.all(waiting.filter(({ name }) => ready.has(name)).map(swap));
        wait = drawn.length ? FIRST_WAIT : Math.min(LONGEST_WAIT, wait * 1.5);
      }
      schedule(false);
    }

    /** The new picture is loaded first, so that nothing flickers. */
    async function swap({ image, name }) {
      const next = new Image();
      next.src = `${image.currentSrc.split('?')[0]}?drawn`;
      try { await next.decode(); } catch (_) { return; }
      const left = image.dataset.waiting.split(' ').filter((other) => other !== name);
      if (left.length) image.dataset.waiting = left.join(' '); else delete image.dataset.waiting;
      ['src', 'srcset'].filter((attribute) => image.hasAttribute(attribute)).forEach((attribute) => {
        image.setAttribute(attribute, image.getAttribute(attribute).replace(new RegExp(`${name}(?!\\?)`, 'g'), `${name}?drawn`));
      });
      image.classList.remove('asset-missing');
    }

    /**
     * The `<img>` for a field of a planet or moon, or nothing without an
     * address. `wide` is the field with the 1920 pixel version. `small` is the
     * globe of 64 pixels, enough for an icon on most screens; only a sharper
     * one loads that of 128. Planets of others have no small one.
     */
    function html(place, field, { alt = '', width, height, className = '', wide = '', small = '', sizes = '100vw', lazy = false }) {
      const fields = [field, wide || small].filter((name) => name && safeAssetPath(place?.[name]));
      if (!fields.includes(field)) return '';
      const waiting = fields.filter((name) => (place.picturesPending || []).includes(name)).map((name) => nameOf(place[name])).filter((name) => !ready.has(name));
      if (waiting.length) schedule(true);
      const [path, other] = fields.map((name) => escapeHtml(addressOf(place[name])));
      const choice = wide ? `${path} ${width}w, ${other} 1920w` : `${other} 64w, ${path} 128w`;
      return `<img src="${path}"${other ? ` srcset="${choice}" sizes="${wide ? sizes : `${width}px`}"` : ''} alt="${escapeHtml(alt)}" width="${width}" height="${height}"${className ? ` class="${className}"` : ''}${lazy ? ' loading="lazy"' : ''} decoding="async" data-picture${waiting.length ? ` data-waiting="${escapeHtml(waiting.join(' '))}"` : ''}>`;
    }

    return { html };
  })();

  // `error` events of images do not bubble, but they can be captured.
  document.addEventListener('error', (event) => {
    if (event.target.matches?.('img[data-picture]')) event.target.classList.add('asset-missing');
  }, true);

