  // Plain text CMS blocks. Review, history and reset use the same versioned settings write.
  const contentPages = '* login register overview buildings research shipyard defences fleet galaxy moons missiles reports vacation simulator leaderboard player achievements messages chat marketplace shop matrix-shop notifications announcements support funding alliance alliance-find alliance-treasury alliance-depot alliance-wars alliance-diplomacy alliance-manage account channels appearance security two-step password email phone assistants privacy'.split(' ');
  const contentPositions = ['top','bottom','sidebar','banner'];
  const contentText = key => t('configuration.content.' + key);
  const blockList = value => JSON.parse(value || '[]');
  const contentSize = value => new TextEncoder().encode(value).length;
  function blockPage(key) {
    if (key === '*') return t('configuration.all');
    const mapped = { player:'players', account:'account.settings', channels:'account.notifications', 'two-step':'account.2fa' };
    const suffix = Object.hasOwn(mapped,key) ? mapped[key] : ['appearance','security','password','email','phone','privacy','assistants'].includes(key)
      ? 'account.' + key : key.replace(/^alliance-/, 'alliance.');
    return wordFor('page', suffix);
  }
  const blockTime = value => value ? new Date(value).toISOString().slice(0,-1) : '';
  const contentStatus = block => [block.enabled ? t('configuration.on') : t('configuration.off'), blockPage(block.page),
    contentText(block.position), block.locale || t('configuration.all'), block.universe ? '#' + block.universe : t('configuration.all')].join(' · ');
  function contentDescription(value) {
    return blockList(value).map((block, index) => [
      (index + 1) + '. ' + contentStatus(block), block.title, block.text, block.alt,
      block.image && brandLogoSummary(block.image), block.action, block.link,
      block.start && t('configuration.play_hours.start') + ' ' + block.start,
      block.end && t('configuration.play_hours.end') + ' ' + block.end
    ].filter(Boolean).join('\n')).join('\n\n') || t('configuration.none');
  }

  function contentProblem(block) {
    if (!block.title && !block.text) return contentText('empty');
    if (Boolean(block.action) !== Boolean(block.link) || (block.link &&
        !/^\/(?!\/)[A-Za-z0-9/_?&=.#-]*$/.test(block.link))) return contentText('link');
    if (block.image && !block.alt) return contentText('alt');
    if (block.start && block.end && Date.parse(block.start) >= Date.parse(block.end)) return contentText('time');
    if (block.universe && ['login', 'register'].includes(block.page)) return contentText('public');
    return '';
  }

  function contentRow(block, worlds) {
    const row = document.createElement('details');
    row.className = 'cms-row';
    row.dataset.block = block.id;
    row.dataset.image = block.image || '';
    const esc = escapeHtml;
    const label = key => esc(t('configuration.' + key));
    const input = (key, title, max) => '<label>' + label(title) + '<input data-key="' + key + '" maxlength="' + max + '" value="' + esc(block[key] || '') + '"></label>';
    const pick = (key, title, options) => '<label>' + label(title) + '<select data-key="' + key + '">' +
      options.map(([value, name]) => '<option value="' + esc(value) + '"' + (String(block[key]) === String(value) ? ' selected' : '') + '>' + esc(name) + '</option>').join('') + '</select></label>';
    const pages = contentPages.includes(block.page) ? contentPages : [...contentPages,block.page];
    const choices = [[0,t('configuration.all')], ...worlds.map(world => [world.id, world.name + ' · #' + world.id])];
    if (block.universe && !choices.some(([id]) => Number(id) === block.universe)) choices.push([block.universe, '#' + block.universe]);
    row.innerHTML = `<summary></summary>
      <div class="row-actions">
        <button type="button" class="secondary" data-cms="up">${label('mcp.up')}</button>
        <button type="button" class="secondary" data-cms="down">${label('content.down')}</button>
        <button type="button" class="danger" data-cms="delete">${label('delete')}</button>
      </div>
      <label class="field-check"><input type="checkbox" data-key="enabled" ${block.enabled ? 'checked' : ''}>${label('timed.enabled')}</label>
      ${input('title','ads.ad_title',120)}
      <label>${label('ads.ad_body')}<textarea rows="4" maxlength="4000" data-key="text">${esc(block.text || '')}</textarea></label>
      <div class="cms-grid">
        ${pick('page','content.page',pages.map(page=>[page,blockPage(page)]))}
        ${pick('position','content.position',contentPositions.map(pos=>[pos,contentText(pos)]))}
        ${pick('locale','content.language',[['',t('configuration.all')],...NOTICE_LOCALES.map(lang => [lang,languageName(lang)])])}
        ${pick('universe','bots.universe',choices)}
        ${['start','end'].map(key => '<label>' + label('play_hours.' + key) + ' (UTC)<input type="datetime-local" step="0.001" min="1970-01-01T00:00" max="9999-12-31T23:59:59" data-key="' + key + '" value="' + blockTime(block[key]) + '"></label>').join('')}
        ${input('action','ads.ad_action',60)}${input('link','ads.link',256)}
      </div>
      <p class="field-hint">${label('content.link')}</p>
      <label>${label('ads.upload')}<input type="file" accept="image/png,image/webp,image/jpeg,image/gif" data-picture></label>
      <button type="button" class="secondary" data-cms="remove">${label('content.remove')}</button>
      ${input('alt','ads.picture_text',160)}
      <div class="cms-preview">
        <small>${label('content.preview')}</small>
        <canvas width="640" height="240" hidden></canvas>
        <strong dir="auto"></strong><p dir="auto"></p><span></span>
      </div><p role="status" class="field-error" hidden></p>`;
    return row;
  }

  function blockFrom(row) {
    const block = {id:row.dataset.block, image:row.dataset.image};
    for (const element of $$('[data-key]',row)) {
      const key = element.dataset.key, value = element.value.trim();
      if (key === 'enabled') block.enabled = element.checked;
      else if (key === 'universe') block.universe = Number(value);
      else if ((key === 'start' || key === 'end') && value) {
        const date = new Date(value + 'Z');
        block[key] = Number.isFinite(date.getTime()) ? date.toISOString() : '';
      }
      else block[key] = value;
    }
    return block;
  }

  FIELD_TYPES.contentBlocks = {
    group:true,
    input: () => '<div data-blocks></div><button type="button" class="secondary" data-add-block>' + escapeHtml(contentText('add')) + '</button> <output></output>',
    read: (field,node) => {
      const blocks = $$('[data-block]',node).map(blockFrom);
      const original = blockList(field.original);
      const same = original.length === blocks.length && blocks.every((block,i)=>Object.entries(block).every(([key,v])=>original[i][key]===v));
      return same ? field.original : JSON.stringify(blocks);
    },
    problem: (field,node,value) => {
      for (const row of $$('[data-block]',node)) {
        const problem = contentProblem(blockFrom(row)) || ($('[data-key]:invalid',row) || row.hasAttribute('data-busy') ? t('shell.field.format') : '');
        const message = $('.field-error',row);
        message.textContent = problem;
        message.hidden = !problem;
        if (problem) { row.open = true; return $('summary',row).textContent + ' · ' + problem; }
      }
      return contentSize(value) > 131072 ? contentText('limit') : '';
    },
    show: (_,value) => contentDescription(value)
  };

  function wireContent(dialog, value, worlds) {
    dialog.classList.add('cms-editor');
    const list = $('[data-blocks]',dialog);
    const add = $('[data-add-block]',dialog);
    const rows = () => $$('[data-block]',list);
    const update = () => {
      const blocks = rows().map((row, i) => {
        const block = blockFrom(row);
        $('summary',row).textContent = (i+1) + '. ' + (block.title || block.text.slice(0,60)) + ' · ' + contentStatus(block);
        $('[data-cms="up"]',row).disabled = !row.previousElementSibling;
        $('[data-cms="down"]',row).disabled = !row.nextElementSibling;
        $('[data-cms="remove"]',row).hidden = !block.image;
        $('.cms-preview strong',row).textContent = block.title;
        $('.cms-preview p',row).textContent = block.text;
        $('.cms-preview span',row).textContent = [block.action,block.link].filter(Boolean).join(' → ');
        return block;
      });
      add.disabled = blocks.length >= 50;
      $('output',dialog).textContent = blocks.length + '/50 · ' + formatNumber(contentSize(JSON.stringify(blocks))) + '/131072 B';
    };
    const paint = row => {
      const data = brandRaster.exec(row.dataset.image);
      const canvas = $('canvas',row);
      canvas.hidden = true;
      if (data) drawBrandBitmap(canvas,data).catch(() => { canvas.hidden = true; });
    };
    for (const block of blockList(value)) {
      const row = contentRow(block,worlds);
      list.append(row);
      paint(row);
    }
    update();
    list.addEventListener('input',update);
    list.addEventListener('change',async event => {
      if (!event.target.matches('[data-picture]')) return;
      const field = event.target, row = field.closest('[data-block]');
      if (!field.files.length) return;
      field.disabled = true;
      row.dataset.busy = '1';
      const error = $('.field-error',row);
      try {
        row.dataset.image = await brandUpload(field.files[0]);
        paint(row);
        error.hidden = true;
        update();
      } catch { error.hidden = false; error.textContent = t('shell.field.format'); }
      finally { delete row.dataset.busy; field.disabled = false; field.value = ''; }
    });
    add.addEventListener('click',()=>{
      if (rows().length >= 50) return;
      const row = contentRow({id:crypto.randomUUID(),page:'*',position:'top',enabled:false,locale:'',universe:0},worlds);
      row.open = true;
      list.append(row);
      update();
      $('[data-key="title"]',row).focus();
    });
    list.addEventListener('click',event=>{
      const button = event.target.closest('[data-cms]');
      if (!button) return;
      const row = button.closest('[data-block]');
      const action = button.dataset.cms;
      if (action === 'delete') row.remove();
      if (action === 'up' && row.previousElementSibling) list.insertBefore(row,row.previousElementSibling);
      if (action === 'down' && row.nextElementSibling) list.insertBefore(row.nextElementSibling,row);
      if (action === 'remove') { row.dataset.image = ''; $('[data-key="alt"]',row).value = ''; paint(row); }
      update();
      (action === 'delete' ? add : $('summary',row)).focus();
    });
  }
