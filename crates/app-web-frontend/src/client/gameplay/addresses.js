  // A coordinate stays useful when its owner changes. Keep the last observation
  // separate from the player's note and refresh it only on an explicit save.
  function galaxyAddresses(panel, userId, universeId, visit) {
    const key = 'universus.addresses.' + universeId + '.' + userId;
    const label = name => t('gameplay.galaxy.' + name);
    const title = label('addresses');
    const read = () => {
      const entries = JSON.parse(window.localStorage.getItem(key) || '[]');
      if (!Array.isArray(entries)) throw new Error();
      return entries.filter(row => row && parsePlace(row.at) && placeKey(parsePlace(row.at)) === row.at);
    };
    const write = rows => {
      if (rows.length) window.localStorage.setItem(key, JSON.stringify(rows));
      else window.localStorage.removeItem(key);
    };
    const failed = () => notify({ tone: 'danger', id: 'addresses', text: label('address_error') });
    panel.innerHTML = `<section class="panel"><div class="panel-heading"><h2>${escapeHtml(title)}</h2>
      <label>${escapeHtml(t('social.alliance.search_go'))}<input type="search" maxlength="160" autocomplete="off"></label></div>
      <p class="field-hint">${escapeHtml(label('address_hint'))}</p><div data-address-list></div></section>`;
    const search = $('input', panel);
    const list = $('[data-address-list]', panel);
    function actions(at) {
      const tool = text => `class="tool"${tipText(text)} aria-label="${escapeHtml(t('gameplay.galaxy.action_at', { action: text, place: '[' + at + ']' }))}"`;
      const glyph = path => `<svg class="icon" aria-hidden="true" focusable="false" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round"><path d="${path}"/></svg>`;
      return `<div class="slot-actions">
        <button type="button" data-edit="${at}" ${tool(label('address_edit'))}>${glyph('M4 16 16 4a2.83 2.83 0 0 1 4 4L8 20l-5 1z M14 6l4 4')}</button>
        <a href="/messages?coordinates=${at}" ${tool(label('address_share'))}>${icon('messages')}</a>
        <button type="button" data-remove="${at}" ${tool(t('gameplay.simulator.remove'))}>${glyph('M3 6h18 M9 6V3h6v3 M5 6l1 15h12l1-15 M10 10v7 M14 10v7')}</button>
      </div>`;
    }
    function draw() {
      const query = search.value.trim().toLowerCase();
      let rows;
      try { rows = read(); }
      catch { list.textContent = label('address_error'); return; }
      rows = rows.filter(row => [row.at, row.name, row.player, row.tag, row.moon, row.world, row.note]
        .join(' ').toLowerCase().includes(query));
      list.innerHTML = dataTable({
        caption: title, rows, empty: label('address_empty'), columns: [
          { label: label('place'), html: row => `<button type="button" class="link-button" data-visit="${row.at}">[${row.at}]</button>
            <small>${escapeHtml(formatDateTime(numeric(row.seen)))}</small>` },
          { label: t('gameplay.kind.planet'), html: row => `<bdi>${escapeHtml(row.name || label('free'))}</bdi>
            <small>${escapeHtml(row.world || '')}</small>${row.moon ? icon('moons') + escapeHtml(row.moon) : ''}
            ${sum(row.debris || {}) ? costList(row.debris) : ''}` },
          { label: label('player'), value: row => [row.tag && '[' + row.tag + ']', row.player].filter(Boolean).join(' ') || '—' },
          { label: label('note'), html: row => `<button type="button" class="link-button" data-note="${row.at}">${escapeHtml(row.note || label('note'))}</button>` },
          { label: label('actions'), html: row => actions(row.at) }
        ]
      });
    }
    function edit(entry) {
      let prior;
      try { prior = read().find(row => row.at === entry.at); } catch { failed(); return; }
      formDialog({
        title: title + ' [' + entry.at + ']', text: label('address_hint'), submit: t('social.save'),
        fields: `<label>${escapeHtml(label('note'))}<textarea name="note" rows="3" maxlength="500">${escapeHtml(prior?.note || '')}</textarea></label>`,
        task(fields) {
          try {
            write([{ ...entry, note: fields.note.value.trim().slice(0, 500) }, ...read().filter(row => row.at !== entry.at)]);
          } catch { throw new Error(label('address_error')); }
          if (!panel.hidden) draw();
          return label('address_saved');
        }
      });
    }
    search.addEventListener('input', draw);
    list.addEventListener('click', async event => {
      const action = event.target.closest('button')?.dataset;
      if (!action) return;
      if (action.visit) return visit(parsePlace(action.visit));
      try {
        if (action.note || action.edit) {
          const row = read().find(item => item.at === (action.note || action.edit));
          if (row) edit(row);
          else draw();
        } else if (action.remove && await confirmAction({ title, text: '[' + action.remove + ']', confirm: t('gameplay.simulator.remove'), danger: true })) {
          write(read().filter(row => row.at !== action.remove));
          draw();
        }
      } catch { failed(); }
    });
    return { draw, edit };
  }
