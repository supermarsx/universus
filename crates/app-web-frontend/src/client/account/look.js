  // --- Appearance (UIX-010 to UIX-012) --------------------------------------

  // Keep the downloadable example within the filtered game CSS subset.
  // Never apply editor contents directly to a page or to this static preview.
  const themeTemplate = `/* Universus | Deep harbour | Player theme
   Save a copy of your current CSS first. Start with one section.
   Change a colour, save, then visit Overview and Buildings to see it.
   Remove a whole rule to restore the normal styling for that component.

   Palette key
     #112439  panel surface       #1c3c55  highlighted row
     #e4f2ff  main text           #b7cde0  secondary text
     #83ebd9  headings and clocks #ffcd8b  links
     #416782  separators
   Use Find and Replace to change every use of a colour together.
   These values stay fixed when the planet enters night or day.
   For a light theme try #f6f9fc on panels, #172c41 for text,
   #124f54 for headings, #713600 for links and #ddebf4 on hover.

   Scope and limits
   The game adds the content boundary automatically. Menu, staff tools,
   account security, payment dialogs and notices keep their own styles.
   Keep the file under 32 KiB and at most 300 rules. Each rule accepts
   up to 20 selectors. Prefer short class names and descendant selectors.
   Use literal values. The filter removes external files, custom properties,
   at-rules, attribute selectors, scripts and changes to page geometry
   such as absolute positioning. Check the removal list after saving.
*/

/* 1. Surfaces. A comma applies the same declarations to several components.
   .panel wraps a section. .order-card wraps a build or research choice. */
.panel, .order-card {
  background-color: #112439; /* Colour behind the contents */
  color: #e4f2ff;            /* Text that inherits from this panel */
  border: 1px solid #416782; /* Thin edge between adjacent surfaces */
  border-radius: 6px;        /* Set to 0 for square corners */
}

/* 2. Headings. A space targets a heading inside a particular component. */
.panel h2, .order-card h3 {
  color: #83ebd9;            /* Give section names a distinct accent */
  font-weight: 700;          /* Use 600 for a quieter title */
}

/* 3. Links. Keep the underline so colour is never the only cue. */
.panel a {
  color: #ffcd8b;            /* Check contrast against both row colours */
  text-decoration: underline;
}

/* 4. Tables. Equal-width digits make resource and level comparisons easier. */
.panel td {
  font-variant-numeric: tabular-nums;
}
.panel th {
  color: #b7cde0;            /* Secondary colour for column labels */
  font-weight: 600;
}
.panel tbody tr:hover {
  background-color: #1c3c55; /* Highlight only the row under the pointer */
}

/* 5. Production. Style the countdown without changing the order buttons.
   .work-list belongs to Overview. .queue-item belongs to the order list. */
.work-list .queue-time, .queue-item .queue-time {
  font-variant-numeric: tabular-nums;
  color: #83ebd9;            /* Active clock */
}
.queue-item.is-waiting .queue-time {
  color: #b7cde0;            /* Queued clock. Both classes are on one item */
  border-style: dashed;      /* A second visual cue for waiting orders */
}

/* 6. Detail panels. The summary opens a collapsible set of details. */
.panel details summary {
  font-weight: 600;          /* Leave the native disclosure marker intact */
}

/* Before sharing, test on a narrow window and a wide one. Check empty
   queues, busy queues, unavailable buttons, resource warnings and long
   translated names. Export the saved CSS to keep your working version. */
`;

  function cssGuide() {
    const words = key => escapeHtml(t(`account.guide.${key}`));
    return `<details class="css-guide"><summary>${words('title')}</summary>
      <div class="guide-sample">
        <h3>${words('sample')}</h3>
        <p>${words('colors')}</p>
        <span aria-hidden="true">${['#112439', '#83EBD9', '#FFCD8B'].join(' · ')}</span>
      </div>
      <ol><li>${words('start')}</li><li>${words('edit')}</li><li>${words('check')}</li></ol>
      <details><summary>${words('source')}</summary><pre tabindex="0"><code>${escapeHtml(themeTemplate)}</code></pre></details>
      <dl>
        <div><dt><code>${escapeHtml('.panel')}</code> · <code>${escapeHtml('.order-card')}</code></dt><dd>${words('cards')}</dd></div>
        <div><dt><code>${escapeHtml('.panel h2')}</code> · <code>${escapeHtml('.panel a')}</code></dt><dd>${words('links')}</dd></div>
        <div><dt><code>${escapeHtml('.panel td')}</code> · <code>${escapeHtml('tr:hover')}</code></dt><dd>${words('tables')}</dd></div>
      </dl>
      <p class="field-hint">${words('limits')}</p><p class="field-hint">${words('reset')}</p>
    </details>
    <div class="button-row guide-actions">
      <button type="button" class="secondary compact-button" data-template-download>${words('download')}</button>
      <button type="button" class="secondary compact-button" data-template-add>${words('insert')}</button>
      <button type="button" class="secondary compact-button" data-css-export>${words('export')}</button>
    </div>`;
  }

  function wireCssGuide(root, field) {
    const download = (value, file) => saveFile(new Blob([value], { type: 'text/css;charset=utf-8' }), file);
    $('[data-template-download]', root).addEventListener('click', () => download(themeTemplate, 'universus-template.css'));
    $('[data-css-export]', root).addEventListener('click', () => download(field.value, 'universus-custom.css'));
    $('[data-template-add]', root).addEventListener('click', () => {
      if (!field.value.endsWith(themeTemplate)) {
        const offset = field.value.length;
        field.setRangeText((offset ? '\n\n' : '') + themeTemplate, offset, offset, 'end');
        field.dispatchEvent(new Event('input', { bubbles: true }));
      }
      field.focus();
      field.setSelectionRange(field.value.length - themeTemplate.length, field.value.length);
    });
  }

  /** Takes the new look at once. The browser loads the sheet again, as it may not keep it. */
  function refreshLook() {
    // That of the game too, which waits for its pages.
    $$('link[href^="/look/"]').forEach((sheet) => {
      const fresh = sheet.cloneNode();
      fresh.href = `${sheet.getAttribute('href').split('?')[0]}?${Date.now()}`;
      fresh.addEventListener('load', () => {
        fresh.media = sheet.media;
        sheet.remove();
        // What is drawn by a script reads its colours and choices again.
        document.dispatchEvent(new CustomEvent('lookchange'));
      }, { once: true });
      sheet.after(fresh);
    });
  }

  /** Choices of movement, pictures and background, each with what there is, the usual first (UIX-026 to UIX-028). */
  const LOOK_CHOICES = {
    motion: ['motion', ['auto', 'always', 'reduced']],
    daytime: ['daytime', ['auto', 'day', 'night']],
    pageHeader: ['header', ['large', 'small', 'off']],
    backdrop: ['backdrop', ['auto', 'normal', 'weak', 'off']]
  };

  /** A quiet question where a device has animations switched off, until it is answered. */
  const motionHint = () => (asksMotion() ? `<p class="motion-hint" data-motion-hint>${escapeHtml(t('account.look.motion_ask'))} <button type="button" class="link-button" data-motion-answer="always">${escapeHtml(t('account.look.motion_yes'))}</button> <button type="button" class="link-button" data-motion-answer="auto">${escapeHtml(t('account.look.motion_no'))}</button></p>` : '');

  /** `answered` gets the new choices. "No" leaves it to the device, and is kept so that nobody asks again. */
  function wireMotionHint(root, answered = () => {}) {
    $$('[data-motion-answer]', root).forEach((button) => button.addEventListener('click', () => withButtonLock(button, async () => {
      try {
        const look = await api('/api/themes/user/preferences', { method: 'PUT', body: jsonBody({ motion: button.dataset.motionAnswer }) });
        refreshLook();
        button.closest('[data-motion-hint]').remove();
        ($('#look-motion') || $('#content')).focus({ preventScroll: true });
        answered(look);
        notify({ tone: 'good', id: 'account', text: t('account.saved') });
      } catch (error) { notify({ tone: 'danger', id: 'account', text: error.message }); }
    })));
  }

  const THEME_FAMILIES = ['spring', 'summer', 'autumn', 'winter', 'oled', 'terminal', 'underground', 'heroes', 'pop'];

  /** A Matrix purchase unlocks two choices. Render only the variants the
   * preferences API returns as owned, even during a rolling update. */
  function themePicker({ themes, themeKey }) {
    const remaining = new Map(themes.map((theme) => [theme.key, theme]));
    let index = 0;
    const card = (theme, family, variant) => {
      const id = 'theme-' + index++;
      const style = /^[a-z0-9-]+$/.test(theme.style) ? theme.style : 'command';
      const name = family ? t(`account.look.variant.${variant}`) : texts[`account.look.theme.${style}`] || theme.name || theme.key;
      const labelled = family ? ` aria-labelledby="family-${family} ${id}"` : '';
      return `<label class="theme-card"><input type="radio" name="theme" value="${escapeHtml(theme.key)}"${labelled}${theme.key === themeKey ? ' checked' : ''}><span class="theme-picture swatch-${style}" aria-hidden="true"><i></i><i></i><b></b></span><span class="theme-name" id="${id}">${escapeHtml(name)}</span>${theme.owned && !family ? `<small>${escapeHtml(t('account.look.owned'))}</small>` : ''}</label>`;
    };
    const bases = ['command', 'polar', 'ember', 'verdant'];
    const families = [...bases, ...THEME_FAMILIES].map((family) => {
      const base = bases.includes(family);
      // A server from before the paired palettes still supplies just the dark card.
      if (base && !remaining.has(family + '-light')) return '';
      const choices = ['dark', 'light'].map((variant) => {
        const key = base && variant === 'dark' ? family : family + '-' + variant;
        const theme = remaining.get(key);
        remaining.delete(key);
        if (!theme || (!base && !theme.owned)) return '';
        return card(theme, family, variant);
      }).join('');
      return choices ? `<section class="theme-family"><h3 id="family-${family}">${escapeHtml(t(base ? `account.look.theme.${family}` : `account.look.family.${family}`))}</h3><div class="theme-pair">${choices}</div></section>` : '';
    }).join('');
    const grid = (entries) => entries.length ? `<div class="theme-grid">${entries.map((theme) => card(theme)).join('')}</div>` : '';
    return (families ? `<div class="theme-families">${families}</div>` : '') + grid([...remaining.values()]);
  }

  const paletteModes = ['dark', 'light', 'auto', 'planet', 'local'];
  const paletteMode = look => look.themeMode || (look.themeKey?.endsWith('-light') ? 'light' : 'dark');
  function modePicker(look) {
    return `<fieldset class="palette-modes" aria-describedby="palette-help"><legend>${escapeHtml(t('shell.mode.title'))}</legend>
      <div>${paletteModes.map(mode => `<label><input type="radio" name="paletteMode" value="${mode}"${mode === paletteMode(look) ? ' checked' : ''}><span>${escapeHtml(t(`shell.mode.${mode}`))}</span></label>`).join('')}</div>
      <p class="field-hint" id="palette-help">${escapeHtml(t('shell.mode.hint'))}</p></fieldset>`;
  }

  // Keep the selected family while switching modes. Synced modes follow
  // their clock across palette changes, including purchased pairs.
  function paletteChange(look, input) {
    const modeOnly = input.name === 'paletteMode';
    const key = modeOnly ? look.themeKey : input.value;
    let mode = modeOnly ? input.value : paletteMode(look);
    if (!modeOnly && !look.themeMode) return { themeKey: key };
    if (!modeOnly && ['dark', 'light'].includes(mode)) mode = key.endsWith('-light') ? 'light' : 'dark';
    const family = key.replace(/-(dark|light)$/, '');
    const paired = mode === 'light' ? family + '-light' : ['command', 'polar', 'ember', 'verdant'].includes(family) ? family : family + '-dark';
    const available = modeOnly && ['dark', 'light'].includes(mode) && look.themes.some(theme => theme.key === paired);
    return { themeMode: mode, themeKey: available ? paired : key };
  }

  function badgePreview(look, style) {
    const group = look.eligibleStaffBadge;
    if (!['admin', 'moderator', 'support'].includes(group)) return '';
    if (style === 'staff') return chatBadge('staff');
    if (style === 'group') return chatBadge(group);
    return chatBadge(look.eligibleStaffRole) || chatBadge(group);
  }

  function staffBadgeSettings(look) {
    const role = look.eligibleStaffBadge;
    if (!['admin', 'moderator', 'support'].includes(role)) return '';
    const chats = ['global', 'trade', 'help', 'alliance'];
    const selected = new Set(look.staffBadgePlaces ?? chats);
    const toggle = (place, key) => switchRow({
      label: t(key), checked: selected.has(place), data: { 'badge-place': place }
    });
    const label = role === 'support' ? t('account.look.badge_support') : role === 'admin' ? t('account.look.badge_admin') : t('account.look.badge_mod');
    const style = look.staffBadgeStyle || 'role';
    const options = ['role', 'group', 'staff'].map(key =>
      `<option value="${key}"${style === key ? ' selected' : ''}>${escapeHtml(t('account.look.badge_style.' + key))}</option>`);
    return `<fieldset data-staff-badge><legend>${escapeHtml(t('account.look.badge_places'))}</legend>
      <div class="badge-controls"><div class="field"><label for="look-badge-style">${escapeHtml(t('account.look.badge_style'))}</label>
        <select id="look-badge-style" aria-describedby="badge-preview">${options.join('')}</select>
        <span class="field-hint" id="badge-preview" aria-live="polite" aria-atomic="true">${escapeHtml(t('account.look.badge_preview'))} <span data-badge-preview>${badgePreview(look, style)}</span></span>
      </div>
      ${switchRow({ label, detail: t('account.look.badge_hint'), checked: look.showStaffBadge, data: { flag: 'showStaffBadge' } })}
      </div>
      <fieldset><legend>${escapeHtml(t('page.chat'))}</legend>
        <div class="badge-switches">${chats.map(place => toggle(place, 'social.chat.channel_' + place)).join('')}</div>
      </fieldset>
      <div class="badge-switches">${toggle('profile', 'page.players')}${toggle('leaderboard', 'page.leaderboard')}${toggle('messages', 'page.messages')}</div>
    </fieldset>`;
  }

  function wireBadgeStyle(select, preview, current, saveLook) {
    const paint = style => { preview.innerHTML = badgePreview(current(), style); };
    select.addEventListener('change', async () => {
      const previous = current().staffBadgeStyle || 'role';
      if (select.value === previous) return;
      select.disabled = true;
      paint(select.value);
      try {
        await saveLook({ staffBadgeStyle: select.value });
        select.value = current().staffBadgeStyle || 'role';
        notify({ tone: 'good', id: 'account', text: t('account.saved') });
      } catch (error) {
        select.value = previous;
        notify({ tone: 'danger', id: 'account', text: error.message });
      } finally {
        paint(select.value);
        select.disabled = false;
      }
    });
  }

  function wireStaffBadge(root, saveLook) {
    const group = $('[data-staff-badge]', root);
    if (!group) return;
    const toggles = $$('[data-badge-place]', group);
    // Places are saved together. Serialize edits so a late write cannot undo another switch.
    for (const toggle of toggles) onSwitch(toggle, async () => {
      group.disabled = true;
      try {
        await saveLook({ staffBadgePlaces: toggles.filter(input => input.checked).map(input => input.dataset.badgePlace) });
      } finally {
        group.disabled = false;
      }
    });
  }

  function messageSettings(look, choice) {
    if (meta('staff-view')) return '';
    const text = key => escapeHtml(t(key));
    return `<section class="panel" id="message-settings"><h2>${text('account.look.messages')}</h2>
      <div class="communication-options">
        <section class="message-options">
          <h3><a href="/messages">${text('page.messages')}</a></h3>
          ${choice('dmPrivacy')}
          <div class="account-links">
            <a href="/messages?tab=blocked">${text('social.block.list')}</a>
            <a href="/account/notifications">${text('page.notifications')}</a>
          </div>
        </section>
        ${chatSettings(look,choice)}
      </div>
      ${staffBadgeSettings(look)}</section>`;
  }

  function chatSettings(look, choice) {
    if ((!look.chatAllowed && !look.chatAutoScrollAllowed) || meta('staff-view')) return '';
    return `<section class="chat-options"${look.chatAllowed ? ' data-chat-settings' : ''}><h3><a href="/chat">${escapeHtml(t('account.look.chat'))}</a></h3>
      ${look.chatAutoScrollAllowed ? switchRow({ label: t('account.look.chat_scroll'), checked: look.chatAutoScroll, data: { flag: 'chatAutoScroll' } }) : ''}
      ${look.chatAllowed ? `
      ${switchRow({ label: t('account.look.chat_show'), checked: look.floatingChat, data: { flag: 'floatingChat' } })}
      ${choice('chatPosition')}
      ${switchRow({ label: t('account.look.chat_unread'), checked: look.chatUnread, data: { flag: 'chatUnread' } })}` : ''}</section>`;
  }

  async function loadAppearance(root) {
    loading(root, t('account.loading'));
    let look;
    let own;
    try { [look, own] = await Promise.all([api('/api/themes/user/preferences'), api('/api/themes/user/custom-css')]); }
    catch (error) { return failure(root, error, () => loadAppearance(root)); }
    const text = (key, values) => escapeHtml(t(key, values));
    const orderDisplay = () => look.orderTimeDisplay || (look.orderEndTime ? 'finish' : 'duration');
    const orderHint = () => look.orderEndTimeOverride == null
      ? t('account.look.order_time_effective', { display: t('account.look.order_time.' + orderDisplay()) })
      : '';
    /** What is said below a choice. */
    const under = {
      orderEndTime: () => `<p class="field-hint" id="look-order_time-text">${text('account.look.order_time_hint')} <span data-order-default aria-live="polite">${escapeHtml(orderHint())}</span></p>`,
      dmPrivacy: () => `<p class="field-hint" id="look-dm-text">${text('account.look.dm_hint')}</p>`,
      motion: () => `<p class="field-hint" id="look-motion-text">${text('account.look.motion_text')}</p>${motionHint()}`,
      daytime: () => `<p class="field-hint" id="look-daytime-text">${text('account.look.daytime_text')}</p>`,
      reviewMode: () => `<p class="field-hint" id="look-review-text">${text('account.look.review_hint')}</p>`,
      backdrop: () => `<p class="field-hint" id="look-backdrop-text" hidden>${text('account.look.backdrop_device')}</p>`
    };
    const selected = (name) => {
      if (name === 'orderEndTime') return look.orderEndTimeOverride == null ? 'inherit' : orderDisplay();
      return name === 'daytime' ? daytime.choice() : look[name];
    };
    const choice = (name) => {
      const [key, values] = name === 'dmPrivacy' ? ['dm', ['everyone', 'alliance', 'nobody']]
        : name === 'orderEndTime' ? ['order_time', ['inherit', 'duration', 'total', 'both', 'finish']]
        : name === 'reviewMode' ? ['review', ['normal', 'highlight', 'off']]
        : name === 'chatPosition' ? ['chat_side', ['right', 'left']] : LOOK_CHOICES[name];
      return `<div class="field"><label for="look-${key}">${text(`account.look.${key}`)}</label><select id="look-${key}" data-choice="${name}"${under[name] ? ` aria-describedby="look-${key}-text"` : ''}>${values.map((value) => `<option value="${value}"${value === selected(name) ? ' selected' : ''}>${text(`account.look.${key}.${value}`)}</option>`).join('')}</select>${under[name]?.() ?? ''}</div>`;
    };
    const lessTransparency = window.matchMedia('(prefers-reduced-transparency: reduce)');
    root.innerHTML = `<form method="post" class="panel" data-look novalidate>${modePicker(look)}<fieldset><legend><h2>${text('account.look.themes')}</h2></legend>${themePicker(look)}</fieldset><p class="field-hint">${text('account.look.more')} <a href="/matrix-shop?kind=theme">${text('page.matrix-shop')}</a></p></form>
      <section class="panel stacked-form" id="sidebar-settings" hidden></section>
      <section class="panel" id="sidebar-items" hidden></section>
      <section class="panel"><h2>${text('account.look.reading')}</h2>${switchRow({ label: t('account.look.contrast'), detail: t('account.look.contrast_text'), checked: look.highContrast, data: { flag: 'highContrast' } })}</section>
      <section class="panel stacked-form"><h2>${text('account.look.pictures')}</h2>${Object.keys(LOOK_CHOICES).map(choice).join('')}</section>
      <section id="building-forecasts" class="panel stacked-form"><h2>${text('account.look.building_forecasts')}</h2>
        ${choice('orderEndTime')}
        ${switchRow({ label: t('account.look.queue_forecasts'), detail: t('account.look.queue_forecasts_text'), checked: look.queueForecasts !== false, data: { flag: 'queueForecasts' } })}
        ${switchRow({ label: t('account.look.compare_forecasts'), checked: look.compareForecasts !== false, data: { flag: 'compareForecasts' } })}
        <button type="button" class="secondary compact-button" data-reset-forecasts>${text('account.look.reset_forecasts')}</button></section>
      <section id="dismissed-notices" class="panel stacked-form"><h2>${text('account.look.notices')}</h2>
        ${switchRow({ label: t('account.look.forecast_notice'), checked: look.showForecastNotice !== false, data: { flag: 'showForecastNotice' } })}
        ${switchRow({ label: t('account.look.confirm_queue_payment'), checked: look.confirmQueuePayment !== false, data: { flag: 'confirmQueuePayment' } })}
        ${switchRow({ label: t('account.look.silo_notice'), checked: look.showSiloNotice !== false, data: { flag: 'showSiloNotice' } })}
        ${switchRow({ label: t('commerce.shop_notice'), checked: look.showShopNotice !== false, data: { flag: 'showShopNotice' } })}
        <button type="button" class="secondary compact-button" data-reset-notices>${text('account.look.reset_notices')}</button>
        <p class="field-hint">${text('account.look.reset_notices_hint')}</p></section>
      ${look.reviewMode && staffReview.supported() ? `<section class="panel">${choice('reviewMode')}</section>` : ''}
      ${messageSettings(look, choice)}
      <section class="panel"><h2>${text('account.look.own')}</h2><p>${text('account.look.css_text')}</p><p class="callout" role="note">${text('account.look.css_warning')}</p>
        ${cssGuide()}
        <form method="post" class="stacked-form" data-css novalidate><div class="field"><label for="own-css">${text('account.look.css_label')}</label><textarea id="own-css" class="code-field" name="css" rows="12" spellcheck="false" autocapitalize="off" dir="ltr" aria-describedby="own-css-hint own-css-error"></textarea><p class="field-hint" id="own-css-hint">${text('account.look.css_hint', { max: Math.round(numeric(own.maxBytes) / 1024) })}</p><p class="field-error" id="own-css-error" hidden></p></div>
        ${switchRow({ label: t('account.look.css_on'), checked: own.enabled, data: { css: 'enabled' } })}
        <div class="button-row"><button type="submit">${text('account.save')}</button><button type="button" class="secondary" data-clear>${text('account.look.css_clear')}</button></div>${FORM_FEEDBACK}</form><div data-removed></div></section>`;
    const form = $('[data-css]', root);
    form.elements.css.value = own.customCss;
    wireCssGuide(root, form.elements.css);
    const enabled = $('[data-css="enabled"]', form);

    function showRemoved({ removed, applied, customCss }) {
      const target = $('[data-removed]', root);
      target.innerHTML = removed.length ? `<h3>${text('account.look.removed', { count: removed.length })}</h3><p>${text(applied ? 'account.look.removed_text' : 'account.look.removed_all')}</p><ul class="plain-list">${removed.map((item) => `<li><span><small>${text('account.look.line', { line: item.line })}</small> <code>${escapeHtml(item.what)}</code></span><span>${text(`account.look.reason.${item.reason}`)}</span></li>`).join('')}</ul>` : customCss.trim() && !applied ? `<p>${text('account.look.removed_all')}</p>` : '';
    }
    showRemoved(own);
    if (typeof desktopSidebar !== 'undefined') desktopSidebar.apply(look);
    floatingChat.apply(look);
    finish(root);

    const saveLook = async (change) => {
      look = await api('/api/themes/user/preferences', { method: 'PUT', body: jsonBody(change) });
      floatingChat.apply(look);
      if (change.reviewMode) staffReview.apply(look.reviewMode);
      if (!['reviewMode', 'dmPrivacy', 'showStaffBadge', 'staffBadgePlaces', 'staffBadgeStyle', 'floatingChat', 'chatPosition', 'chatUnread', 'chatAutoScroll', 'orderEndTime', 'orderDurationMode', 'resetOrderEndTime', 'queueForecasts', 'compareForecasts', 'resetBuildingForecasts', 'showForecastNotice', 'confirmQueuePayment', 'showSiloNotice', 'showShopNotice', 'resetDismissedNotices'].some((key) => key in change)) refreshLook();
      showDevice();
      if (look.motionAsked) $('[data-motion-hint]', root)?.remove();
    };
    /** Said where the device is the reason for the plain background. High contrast is the player's own wish. */
    const showDevice = () => { $('#look-backdrop-text', root).hidden = look.highContrast || look.backdrop !== 'auto' || !lessTransparency.matches; };
    showDevice();
    lessTransparency.addEventListener('change', showDevice);
    wireMotionHint(root, (answer) => { look = answer; $('#look-motion', root).value = look.motion; });
    $$('[data-flag]', root).forEach((input) => onSwitch(input, (on) => saveLook({ [input.dataset.flag]: on })));
    wireStaffBadge(root, saveLook);
    const badgeStyle = $('#look-badge-style', root);
    if (badgeStyle) wireBadgeStyle(badgeStyle, $('[data-badge-preview]', root), () => look, saveLook);
    const resetFlags = (selector, group, change) => {
      const reset = $(selector, root);
      reset.addEventListener('click', () => withButtonLock(reset, async () => {
        const flags = $$('[data-flag]', $(group, root));
        if (flags.some(input => input.dataset.pending === 'true')) return;
        for (const input of flags) input.disabled = true;
        try {
          await saveLook(change);
          for (const input of flags) input.checked = look[input.dataset.flag] !== false;
          notify({ tone: 'good', id: 'account', text: t('account.saved') });
        } catch (error) {
          notify({ tone: 'danger', id: 'account', text: error.message });
        } finally {
          for (const input of flags) input.disabled = false;
        }
      }));
    };
    resetFlags('[data-reset-forecasts]', '#building-forecasts', { resetBuildingForecasts: true });
    resetFlags('[data-reset-notices]', '#dismissed-notices', { resetDismissedNotices: true });
    $$('[data-choice]', root).forEach((select) => select.addEventListener('change', async () => {
      const name = select.dataset.choice;
      if (select.value === selected(name)) return;
      select.disabled = true;
      try {
        // Lighting belongs to this browser. All other choices follow the account.
        if (name === 'daytime') daytime.choose(select.value);
        else if (name === 'orderEndTime') {
          await saveLook(select.value === 'inherit' ? { resetOrderEndTime: true }
            : ['total', 'both'].includes(select.value) ? { orderDurationMode: select.value } : { orderEndTime: select.value === 'finish' });
          answers.drop('/api/themes/current');
          answers.drop('/api/themes/user/preferences');
          select.value = selected(name);
          $('[data-order-default]', root).textContent = orderHint();
        } else await saveLook({ [name]: select.value });
        notify({ tone: 'good', id: 'account', text: t('account.saved') });
      } catch (error) {
        select.value = selected(name);
        notify({ tone: 'danger', id: 'account', text: error.message });
      } finally {
        select.disabled = false;
      }
    }));
    $('[data-look]', root).addEventListener('change', async (event) => {
      const fields = $$('[data-look] fieldset', root);
      fields.forEach(field => { field.disabled = true; });
      try {
        await saveLook(paletteChange(look, event.target));
        notify({ tone: 'good', id: 'account', text: t('account.saved') });
      } catch (error) {
        notify({ tone: 'danger', id: 'account', text: error.message });
      } finally {
        fields.forEach(field => { field.disabled = false; });
        $$('input[name="theme"]', root).forEach((input) => { input.checked = input.value === look.themeKey; });
        $$('input[name="paletteMode"]', root).forEach((input) => { input.checked = input.value === paletteMode(look); });
      }
    });
    onSubmit(form, t('public.reset.progress'), async () => {
      own = await api('/api/themes/user/custom-css', { method: 'PUT', body: jsonBody({ css: form.elements.css.value, enabled: enabled.checked }) });
      enabled.checked = own.enabled;
      showRemoved(own);
      feedback(form, t(own.enabled ? 'account.look.css_saved' : 'account.look.css_saved_off'));
    });
    $('[data-clear]', form).addEventListener('click', async () => {
      if (!await confirmAction({ title: t('account.look.css_clear'), text: t('account.look.css_clear_text'), confirm: t('account.look.css_clear'), danger: true })) return;
      form.elements.css.value = '';
      enabled.checked = false;
      form.requestSubmit();
    });
  }
  registerView('appearance', loadAppearance);

