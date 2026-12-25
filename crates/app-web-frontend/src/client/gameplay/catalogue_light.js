  // Cards and detail dialogs share one clock. Changing the light never replaces
  // an image, loses focus or starts another request.
  const catalogueLight = (() => {
    let moonPage = null;
    let stop = null;
    const paint = ({ part }) => { document.documentElement.dataset.catalogueLight = part; };
    function follow(place) {
      stop?.();
      paint(daytime.at(place));
      stop = daytime.watch(place, paint);
    }

    document.addEventListener('universus:colony', ({ detail }) => {
      if (!moonPage) follow(detail);
    });

    // On the moons page a different moon can be selected independently of the
    // colony in the top bar. Repeated refreshes still have only one listener.
    return (root, moon) => {
      if (!root.isConnected) return;
      if (moonPage !== root) {
        moonPage = root;
        whenLeft(root, () => {
          if (moonPage !== root) return;
          moonPage = null;
          follow(colony.current);
        });
      }
      follow(moon || colony.current);
    };
  })();
