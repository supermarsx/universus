// The page that the service worker shows without a connection. Its address is
// that of the page that was wanted.
(() => {
  'use strict';
  const again = () => window.location.reload();
  document.querySelector('[data-retry]').addEventListener('click', again);
  window.addEventListener('online', again);
})();
