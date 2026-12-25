  // --- The header of a page (UIX-024 to UIX-026) ------------------------------
  // The server writes it with the title and its height, so nothing jumps when
  // the picture and the figures arrive. The picture is the chosen planet of the
  // player. A view adds what it has loaded anyway; the header asks nothing.
  //
  //   pageHead.show(head)       another page: `head` as in `data-head`, 'quiet' has no picture
  //   pageHead.fill({ place, facts: [[symbol, label, value]], running, action })
  //                             may come again and again; `running` is
  //                             { symbol, text, endsIn }, `action` { path, label }
  //   pageHead.picturesFor(head)  { src, srcset, sizes } to fetch early, or null

  const pageHead = (() => {
    /** Pages that show the planet from the ground. All others show it from orbit. */
    const GROUND = ['buildings', 'research', 'shipyard', 'defences', 'missiles'];
    /** Wider than the header: most pages look at a part of the picture (`--view-zoom`). */
    const SIZES = '(min-width: 900px) calc(170vw - 30rem), 100vw';
    let filled = null;
    let drawn = '';
    let stopClock;

    const head = () => $('.page-head');
    const isQuiet = (node) => !node || node.dataset.head === 'quiet';

    /** The sheets decide it, by the choice of the player and what the device asks for. */
    const hasPicture = () => getComputedStyle(document.documentElement).getPropertyValue('--head-picture').trim() !== 'none';

    /** A scene of its own, which the sheet names (`--scene` in page_head.css), stands in the place of the planet. */
    const scenes = new Map();
    const hasScene = (page) => {
      if (!scenes.has(page)) scenes.set(page, findScene(page));
      return scenes.get(page);
    };
    const findScene = (page) => {
      const probe = document.createElement('div');
      probe.className = 'page-head';
      probe.dataset.head = page;
      probe.hidden = true;
      document.body.append(probe);
      const scene = getComputedStyle(probe).getPropertyValue('--scene').trim();
      probe.remove();
      return Boolean(scene) && scene !== 'none';
    };

    function pictureHtml(page, place) {
      if (!place || !hasPicture() || hasScene(page)) return '';
      const fields = GROUND.includes(page) && place.surfaceUrl ? ['surfaceUrl', 'surfaceLargeUrl'] : ['bannerUrl', 'bannerLargeUrl'];
      return pictures.html(place, fields[0], { width: 1280, height: 480, wide: fields[1], sizes: SIZES });
    }

    /** What is true of the planet on every page, until a view tells more. */
    function usualFacts(place) {
      if (place?.fieldsMax === undefined) return [];
      return [
        // The page of the buildings has a card for them.
        ...(head().dataset.head === 'buildings' ? [] : [['fields', t('gameplay.overview.fields'), t('gameplay.of', { amount: numeric(place.fieldsUsed), total: numeric(place.fieldsMax) })]]),
        ['temperature', t('gameplay.overview.temperature'), t('gameplay.overview.temperature_range', { min: numeric(place.temperatureMin), max: numeric(place.temperatureMax) })]
      ];
    }

    function draw() {
      const node = head();
      stopClock?.();
      stopClock = null;
      if (isQuiet(node)) return;
      const place = filled?.place || colony.current;
      if (place && hasScene(node.dataset.head) && hasPicture()) {
        const refresh = () => { node.dataset.light = daytime.look(place); };
        refresh();
        stopClock = daytime.watch(place, refresh);
      } else {
        delete node.dataset.light;
      }
      const picture = pictureHtml(node.dataset.head, place);
      if (picture !== drawn) {
        drawn = picture;
        $('.page-picture', node).innerHTML = picture;
      }
      $('.page-place', node).innerHTML = place ? `<span dir="auto">${escapeHtml(place.name)}</span> ${galaxyLink(place)}` : '';
      const { facts = usualFacts(place), running = null, action = null } = filled || {};
      const work = running ? `<div class="is-running">${icon(running.symbol)}<dt>${escapeHtml(running.text)}</dt><dd><time class="queue-time" data-ends="${serverNow() + numeric(running.endsIn) * 1000}">${escapeHtml(formatDuration(running.endsIn))}</time></dd></div>` : '';
      $('.page-facts', node).innerHTML = `${work}${facts.slice(0, running ? 3 : 4).map(([symbol, label, value]) => `<div>${icon(symbol)}<dt>${escapeHtml(label)}</dt><dd>${escapeHtml(value)}</dd></div>`).join('')}`;
      $('.page-action', node).innerHTML = action ? `<a class="button secondary compact-button" href="${escapeHtml(action.path)}">${escapeHtml(action.label)}</a>` : '';
      // The view beside it loads again when its own countdown ends.
      if (running) startCountdowns(node, () => {});
    }

    function show(page) {
      const node = head();
      if (!node) return;
      filled = null;
      drawn = '';
      node.dataset.head = page;
      ['.page-picture', '.page-place', '.page-facts', '.page-action'].forEach((part) => { $(part, node).replaceChildren(); });
      draw();
    }

    function fill(contents) {
      filled = contents;
      draw();
    }

    function start() {
      if (!head()) return;
      draw();
      // The first time the list of planets has arrived. Later the player has
      // chosen another one: the view loads again, and until then no figures
      // stand beside the name of another planet.
      let isFirst = !colony.current;
      document.addEventListener('universus:colony', ({ detail }) => {
        const place = filled?.place;
        if (!isFirst && place && String(place.planetId ?? place.id) !== String(detail.id)) filled = null;
        isFirst = false;
        draw();
      });
      document.addEventListener('lookchange', draw);
    }

    function picturesFor(page) {
      if (page === 'quiet') return null;
      const holder = document.createElement('template');
      holder.innerHTML = pictureHtml(page, colony.current);
      const image = holder.content.firstElementChild;
      return image ? { src: image.getAttribute('src'), srcset: image.getAttribute('srcset') || '', sizes: SIZES } : null;
    }

    return { show, fill, start, picturesFor };
  })();

