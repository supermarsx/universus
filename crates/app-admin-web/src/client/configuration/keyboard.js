  // The defaults are one setting, so two keys can be swapped atomically.
  const KEYBOARD_PAGES = ['overview', 'buildings', 'research', 'shipyard', 'fleet', 'galaxy', 'messages', 'alliance', 'chat', 'leaderboard',
    'defences', 'missiles', 'moons', 'reports', 'simulator', 'notifications', 'marketplace', 'achievements', 'players', 'shop', 'matrix-shop', 'vacation'];
  const keyboardPage = page => t(`configuration.keyboard.${page}`);
  const navigationKeys = Array.from('abcdefghijklmnopqrstuvwxyz0123456789', key => [key, key.toUpperCase()]);

  function keyboardMap(value) {
    let keys;
    try { keys = JSON.parse(value); } catch { return null; }
    if (!keys || Object.keys(keys).length !== KEYBOARD_PAGES.length
        || !KEYBOARD_PAGES.every(page => typeof keys[page] === 'string' && /^[a-z0-9]?$/.test(keys[page]))) return null;
    return keys;
  }

  function keyboardSummary(value) {
    const keys = keyboardMap(value);
    return keys ? KEYBOARD_PAGES.map(page => `${keyboardPage(page)} (${keys[page].toUpperCase() || t('configuration.keyboard.unassigned')})`).join(', ') : t('configuration.settings.unavailable');
  }

  FIELD_TYPES.keyboard = {
    group: true,
    input: (field, value, attributes, id) => {
      const keys = keyboardMap(value);
      return `<div class="check-list">${KEYBOARD_PAGES.map(page => {
        const name = `${id}-${page}`;
        const select = FIELD_TYPES.choice.input({ options: [['', t('configuration.keyboard.unassigned')], ...navigationKeys] }, keys?.[page], `id="${name}" name="${page}"`);
        return `<div class="field"><label for="${name}">${escapeHtml(keyboardPage(page))}</label>${select}</div>`;
      }).join('')}</div>`;
    },
    read: (field, node) => {
      const keys = Object.fromEntries(KEYBOARD_PAGES.map(page => [page, $(`[name="${page}"]`, node).value]));
      const original = keyboardMap(field.original);
      // The server may serialize an unchanged object in a different order.
      return original && KEYBOARD_PAGES.every(page => original[page] === keys[page]) ? field.original : JSON.stringify(keys);
    },
    problem: (field, node, value) => {
      const keys = keyboardMap(value);
      if (!keys) return t('configuration.settings.keyboard_keys_hint');
      const taken = new Map();
      for (const page of KEYBOARD_PAGES) {
        const key = keys[page];
        if (!key) continue;
        if (taken.has(key)) return t('configuration.keyboard.duplicate', {
          key: key.toUpperCase(), first: keyboardPage(taken.get(key)), second: keyboardPage(page)
        });
        taken.set(key, page);
      }
      return '';
    },
    show: (field, value) => keyboardSummary(value)
  };
