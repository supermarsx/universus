  // Start photographic effects only after the browser has decoded every visible
  // layer. Unmarked frames are inert from their very first style calculation.
  (() => {
    const selector = '.art, .resource-picture, .picture-list li, .page-picture';
    const attempts = new WeakMap();
    const sheets = new Map();

    function background(frame) {
      const hero = frame.matches('.page-picture');
      if (hero && getComputedStyle(frame).display === 'none') return null;
      const style = getComputedStyle(frame, hero ? '::before' : null);
      const url = style.backgroundImage.match(/^url\("([^"]+)"\)$/)?.[1];
      if (!url || new URL(url, location.href).origin !== location.origin) return null;
      // Shop cards share a few sprite sheets. Keep only pending decodes.
      let pending = sheets.get(url);
      if (!pending) {
        const image = new Image();
        image.src = url;
        pending = image.decode().finally(() => sheets.delete(url));
        sheets.set(url, pending);
      }
      return pending;
    }

    async function check(frame) {
      if (!frame.isConnected) return;
      const attempt = {};
      attempts.set(frame, attempt);
      delete frame.dataset.effectsReady;
      const images = [...frame.querySelectorAll('img')];
      const sources = images.map(image => image.currentSrc);
      try {
        if (images.length) {
          // Calling decode too early can fetch lazy images well outside the viewport.
          if (images.some(image => !image.complete || !image.naturalWidth || !image.currentSrc)) return;
          await Promise.all(images.map(image => image.decode()));
          if (images.some((image, i) => !image.complete || !image.naturalWidth ||
            image.currentSrc !== sources[i] || !frame.contains(image))) return;
        } else if (frame.matches('.shop-art, .page-picture')) {
          const loaded = background(frame);
          if (!loaded) return;
          await loaded;
        } else return;
      } catch (_) { return; } // A failed layer or interrupted decode stays still.
      if (attempts.get(frame) !== attempt || !frame.isConnected) return;
      for (const image of images) image.classList.remove('asset-missing');
      frame.dataset.effectsReady = '';
    }

    function onImage(event) {
      if (event.target.tagName !== 'IMG') return;
      const frame = event.target.closest(selector);
      if (!frame) return;
      if (event.type === 'error') {
        attempts.delete(frame);
        delete frame.dataset.effectsReady;
      } else check(frame);
    }
    document.addEventListener('load', onImage, true);
    document.addEventListener('error', onImage, true);

    // Recheck cached images inserted by fragments, even when load fired off-DOM.
    // Attribute changes also invalidate a decode still in flight for an old URL.
    new MutationObserver(records => {
      const changed = new Set();
      for (const { target, type, addedNodes, removedNodes } of records) {
        if (type === 'attributes') {
          const frame = target.closest(selector) || (target.matches('.page-head') && target.querySelector('.page-picture'));
          if (frame) changed.add(frame);
          continue;
        }
        for (const node of addedNodes) {
          if (node.nodeType !== 1) continue;
          if (node.matches(selector)) changed.add(node);
          node.querySelectorAll(selector).forEach(frame => changed.add(frame));
          if (node.matches('img, source') || node.querySelector('img, source')) {
            const frame = target.closest?.(selector);
            if (frame) changed.add(frame);
          }
        }
        for (const node of removedNodes) {
          if (node.matches?.('img, source') || node.querySelector?.('img, source')) {
            const frame = target.closest?.(selector);
            if (frame) changed.add(frame);
          }
        }
      }
      changed.forEach(check);
    }).observe(document.documentElement, {
      subtree: true, childList: true, attributes: true,
      attributeFilter: ['src', 'srcset', 'sizes', 'media', 'data-head', 'data-light']
    });
    document.querySelectorAll(selector).forEach(check);
    window.matchMedia('(min-width: 60rem), (min-resolution: 1.5dppx)').addEventListener('change', () => {
      document.querySelectorAll('.page-picture').forEach(check);
    });
  })();
