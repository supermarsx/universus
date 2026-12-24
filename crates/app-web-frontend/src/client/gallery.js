  // --- Component gallery, development only ------------------------------------

  // Nothing on this page reaches the API: these samples answer instead.
  const GALLERY_ANSWERS = {
    '/api/planets': [
      { id: 1, name: 'New Terra', galaxy: 1, system: 240, position: 8, metal: 184320, crystal: 92110, deuterium: 41200, iconUrl: '/assets/planet-rust-prototype/new-terra-rust-480p-icon.png' },
      { id: 2, name: 'Halcyon Reach', galaxy: 1, system: 241, position: 5, metal: 12400, crystal: 8100, deuterium: 950 },
      { id: 3, name: 'Kestrel', galaxy: 3, system: 17, position: 12, metal: 540, crystal: 310, deuterium: 0 }
    ],
    '/api/account/resources': { darkMatter: 8250 },
    '/api/notifications/unread-count': { count: 3 }
  };
  // eslint-disable-next-line no-func-assign
  api = async (path) => {
    if (path.endsWith('/resources') && path.startsWith('/api/planets/')) {
      return {
        productionPerHour: { metal: 6120, crystal: 3480, deuterium: 1210 },
        storageCap: { metal: 255000, crystal: 90000, deuterium: 140000 },
        energy: { supply: 2140, demand: 2260, net: -120 }
      };
    }
    if (GALLERY_ANSWERS[path]) return GALLERY_ANSWERS[path];
    throw requestError(404, 'not_found', '');
  };
  let galleryLink = () => {};
  realtime.onState = (listener) => { galleryLink = listener; };
  realtime.start = () => galleryLink({ state: 'live', failures: 0 });

  function fillGallery() {
    const gallery = $('.gallery');
    if (!gallery) return;
    const put = (name, html) => { $(`[data-sample="${name}"]`, gallery).innerHTML = html; };
    put('chips', `<div class="button-row">${statusChip('Peaceful')}${statusChip('Finished', 'good')}${statusChip('Storage nearly full', 'warn')}${statusChip('Under attack', 'danger')}${statusChip('Needs Robotics 4', 'locked')}</div>`);
    put('tooltips', `<div class="button-row">${tipWord('987.7B', tipText('987,654,321,012'))}${tipSign('About metal', tipCard({ icon: 'metal', title: 'Metal', rows: [['Mine', '+4,200', 'good'], ['Per hour', '+4,200', 'total'], ['Full', 'in 3h 20m', 'warn']], note: 'Other buildings use none of it.' }))}<button type="button"${refusal('The research laboratory is busy.')}>Research</button></div>`);
    put('cost', costList({ metal: 48000, crystal: 24000, deuterium: 9600, energy: 120 }, { metal: 184320, crystal: 9210, deuterium: 41200, energy: 400 }));
    put('queue', queueList([
      { title: 'Metal mine', detail: 'Level 14', remaining: 2580, total: 7200, action: `<button type="button" class="secondary compact-button">Cancel<span class="sr-only"> Metal mine</span></button>` },
      { title: 'Solar plant', detail: 'Level 15' }
    ]));
    startCountdowns(gallery);
    const rows = [
      { rank: 1, name: 'Ísis Vale', alliance: 'DAWN', points: 1204450, own: false },
      { rank: 2, name: 'Commander', alliance: 'KORE', points: 998120, own: true },
      { rank: 3, name: 'orbital_drift', alliance: '', points: 730015, own: false }
    ];
    const columns = [
      { label: 'Player', value: (row) => row.name },
      { label: 'Rank', value: (row) => formatNumber(row.rank), number: true },
      { label: 'Alliance', value: (row) => row.alliance || '–' },
      { label: 'Points', value: (row) => formatNumber(row.points), number: true }
    ];
    put('table', dataTable({ caption: 'Highest scores', columns, rows, empty: '', isOwn: (row) => row.own }));
    put('wide-table', dataTable({ caption: 'Fleet by ship', scroll: true, empty: '', rows: rows.slice(0, 2), columns: columns.concat(['Attack', 'Shield', 'Hull', 'Speed', 'Cargo', 'Fuel'].map((label, index) => ({ label, number: true, value: () => formatNumber(1250 * (index + 1)) }))) }));
    loading($('[data-sample="loading"]', gallery), 'Loading fleet');
    failure($('[data-sample="failure"]', gallery), requestError(504, 'gateway_timeout'), () => {});
    put('empty', emptyState('No fleets are under way.'));
    wireTabs($('[data-sample-tabs]', gallery));

    const form = $('[data-sample-form]', gallery);
    form.addEventListener('submit', (event) => {
      event.preventDefault();
      if (validateForm(form)) withButtonLock($('button', form), async () => feedback(form, 'Renamed.'));
    });
    releaseForm(form);
    const NOTICES = {
      info: { title: '', text: 'Your colony was renamed.' },
      good: { title: 'Metal mine finished', text: 'New Terra now has level 14.' },
      warn: { title: 'Storage nearly full', text: 'Crystal on New Terra is full in 20 minutes.', action: { label: 'Open buildings', run: () => {} } },
      danger: { title: 'Attack on New Terra', text: '12 cruisers arrive in 14 minutes.', action: { label: 'Open fleet', run: () => {} } }
    };
    gallery.addEventListener('click', async (event) => {
      const { notify: tone, link } = event.target.dataset;
      if (tone) notify({ tone, ...NOTICES[tone] });
      if (link) galleryLink({ state: link, failures: 3 });
      if (event.target.matches('[data-maintenance]')) showUniverseShut({ code: 'universe_maintenance', notice: { 'en-US': 'We are moving to faster machines. Back at 14:00 UTC.' } });
      if (event.target.matches('[data-confirm-sample]')) {
        const yes = await confirmAction({ title: 'Recall this fleet?', text: 'It turns around now and brings its cargo home. The fuel is lost.', confirm: 'Recall fleet' });
        $('[data-confirm-result]', gallery).textContent = yes ? 'Recalled.' : 'Still flying.';
      }
    });
  }
  fillGallery();

