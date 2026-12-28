
  // The text never supplies an href, a link label or markup. Keep unresolved
  // references literal, including deleted or out-of-universe identities.
  // Only matched pairs become elements. Input is already escaped and
  // contains only trusted reference placeholders. Never parse HTML attributes.
  function bioMarkup(body) {
    const tags = { b: 'strong', i: 'em', u: 'u', s: 's', h: 'span', center: 'span',
      quote: 'span', code: 'code', ul: 'span', ol: 'span', li: 'span' };
    const pieces = [], stack = [];
    let cursor = 0;
    for (const match of body.matchAll(/\[(\/?)(b|i|u|s|h|center|quote|code|ul|ol|li|hr)\]/g)) {
      const [raw, close, key] = match;
      pieces.push(body.slice(cursor, match.index));
      cursor = match.index + raw.length;
      const parent = stack.at(-1);
      if (parent?.key === 'code' && raw !== '[/code]') {
        pieces.push(raw);
      } else if (raw === '[hr]') {
        pieces.push('<span class="bio-hr" role="separator"></span>');
      } else if (close && parent?.key === key) {
        const { index } = stack.pop();
        pieces[index] = `<${tags[key]} class="bio-${key}">`;
        pieces.push(`</${tags[key]}>`);
      } else {
        if (!close && key !== 'hr') {
          if (stack.length === 16) return body;
          stack.push({ key, index: pieces.length });
        }
        pieces.push(raw);
      }
    }
    return pieces.join('') + body.slice(cursor);
  }

  function communityText(text, bio = false) {
    const seen = new Set();
    const body = escapeHtml(String(text ?? '').replace(/\r\n?/g, '\n'))
      .replace(/(?<!\[)\[\[(player|alliance):([1-9][0-9]{0,9})\]\](?!\])/g, (raw, kind, key) => {
        if (Number(key) > 2147483647 || (!seen.has(raw) && seen.size >= 8)) return raw;
        seen.add(raw);
        return `<span data-community-ref="${kind}:${key}">${raw}</span>`;
      });
    // The span also preserves the first newline that HTML strips after <pre>.
    return `<pre class="community-text" tabindex="0" dir="ltr"><span>${bio ? bioMarkup(body) : body}</span></pre>`;
  }

  async function wireCommunityText(root) {
    const targets = new Map();
    for (const node of root.querySelectorAll('.community-text [data-community-ref]')) {
      const key = node.dataset.communityRef;
      if (!targets.has(key)) targets.set(key, []);
      targets.get(key).push(node);
    }
    await Promise.all([...targets].map(async ([token, nodes]) => {
      const match = /^(player|alliance):([1-9][0-9]{0,9})$/.exec(token);
      if (!match || Number(match[2]) > 2147483647) return;
      const [, kind, key] = match;
      const player = kind === 'player';
      const answer = await captureApi(player ? `/api/users/${key}/profile` : `/api/alliances/${key}`);
      if (!answer.ok || String(answer.value?.id) !== key) return;
      const name = player ? answer.value.username : answer.value.tag;
      if (typeof name !== 'string' || !name.trim()) return;
      for (const node of nodes) {
        if (!root.contains(node)) continue;
        const link = document.createElement('a');
        link.href = player ? `/players?id=${key}` : `/alliance?id=${key}`;
        link.dir = 'auto';
        link.textContent = player ? '@' + name : '[' + name + ']';
        node.replaceWith(link);
      }
    }));
  }

  function wireReferencePicker(editor, field) {
    const buttons = $$('[data-insert-ref]', editor);
    const picker = $('[data-ref-picker]', editor);
    const input = $('input', picker);
    const list = $('[role="listbox"]', picker);
    const status = $('[role="status"]', picker);
    let kind, start, end, timer;
    let generation = 0;
    let selected = -1;
    let results = [];

    function clear() {
      clearTimeout(timer);
      generation++;
      results = [];
      selected = -1;
      input.removeAttribute('aria-activedescendant');
      input.setAttribute('aria-expanded', 'false');
      list.hidden = true;
      list.replaceChildren();
      status.textContent = '';
    }
    function close() {
      clear();
      picker.hidden = true;
      input.value = '';
      for (const button of buttons) button.setAttribute('aria-expanded', 'false');
    }
    function insert(index) {
      const match = results[index];
      if (!match || picker.hidden || field.disabled || field.readOnly) return;
      const ref = '[[' + kind + ':' + match.id + ']]';
      close();
      field.setRangeText(ref, start, end, 'end');
      field.focus();
      field.dispatchEvent(new Event('input', { bubbles: true }));
    }
    function move(index) {
      if (!results.length) return;
      list.children[selected]?.setAttribute('aria-selected', 'false');
      selected = (index + results.length) % results.length;
      const row = list.children[selected];
      row.setAttribute('aria-selected', 'true');
      input.setAttribute('aria-activedescendant', row.id);
      row.scrollIntoView({ block: 'nearest' });
    }
    function search() {
      clear();
      const query = input.value.trim();
      const player = kind === 'player';
      const key = /^#([1-9][0-9]{0,9})$/.exec(query)?.[1];
      if (!query) return;
      if (query.startsWith('#') ? !key || Number(key) > 2147483647
        : player ? !/^[a-z0-9_-]{2,32}$/i.test(query) : Array.from(query).length < 2) {
        status.textContent = t('social.community.minimum');
        return;
      }
      const version = generation;
      status.textContent = t('gameplay.loading');
      timer = setTimeout(async () => {
        if (!editor.isConnected || version !== generation) return;
        const path = key ? (player ? '/api/users/' + key + '/profile' : '/api/alliances/' + key)
          : player ? '/api/chat/mentions?prefix=' + encodeURIComponent(query)
          : '/api/alliances?search=' + encodeURIComponent(query) + '&page=1';
        const response = await captureApi(path);
        if (!editor.isConnected || version !== generation || picker.hidden) return;
        if (!response.ok) {
          status.textContent = key ? t('social.community.no_results') : response.error;
          return;
        }
        const rows = key ? [response.value] : player ? response.value : response.value?.alliances;
        for (const row of Array.isArray(rows) ? rows : []) {
          const name = player ? row?.username : row?.tag;
          if (!Number.isInteger(row?.id) || row.id < 1 || row.id > 2147483647 || (key && String(row.id) !== key)
              || typeof name !== 'string' || !name.trim()) continue;
          const label = player ? '@' + name : '[' + name + '] ' + (row.name || '');
          results.push({ id: row.id, label });
        }
        status.textContent = results.length ? t('social.community.matches', { count: results.length }) : t('social.community.no_results');
        if (!results.length) return;
        list.innerHTML = results.map((item, index) =>
          `<li role="option" aria-selected="false" id="${list.id}-${index}" data-ref-index="${index}"><bdi>${escapeHtml(item.label)}</bdi><small>#${item.id}</small></li>`).join('');
        list.hidden = false;
        input.setAttribute('aria-expanded', 'true');
      }, 200);
    }

    for (const button of buttons) {
      button.addEventListener('click', () => {
        const open = button.getAttribute('aria-expanded') === 'true';
        close();
        if (open) return field.focus();
        kind = button.dataset.insertRef;
        start = field.selectionStart;
        end = field.selectionEnd;
        const label = t(kind === 'player' ? 'social.community.find_player' : 'social.community.find_alliance');
        $('label', picker).textContent = label;
        list.setAttribute('aria-label', label);
        button.setAttribute('aria-expanded', 'true');
        picker.hidden = false;
        input.focus();
        // Keep the draft private. Only an explicitly selected numeric ID
        // is offered as a lookup. It still needs a matching server result.
        const selection = field.value.slice(start, end);
        if (/^[1-9][0-9]{0,9}$/.test(selection)) {
          input.value = '#' + selection;
          input.select();
          search();
        }
      });
    }
    field.addEventListener('input', close);
    field.addEventListener('focus', close);
    $('[data-ref-close]', picker).addEventListener('click', () => { close(); field.focus(); });
    input.addEventListener('input', search);
    input.addEventListener('keydown', event => {
      if (event.isComposing || !['Enter', 'Escape', 'ArrowDown', 'ArrowUp'].includes(event.key)) return;
      event.preventDefault();
      event.stopPropagation();
      if (event.key === 'Escape') { close(); field.focus(); }
      else if (event.key === 'Enter') insert(Math.max(0, selected));
      else if (event.key === 'ArrowDown') move(selected + 1);
      else move(selected < 0 ? results.length - 1 : selected - 1);
    });
    list.addEventListener('mousedown', event => event.preventDefault());
    list.addEventListener('click', event => {
      const option = event.target.closest('[data-ref-index]');
      if (option) insert(Number(option.dataset.refIndex));
    });
  }
