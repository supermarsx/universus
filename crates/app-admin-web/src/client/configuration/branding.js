  // Match the eight free themes in the player site. Only these trusted colours
  // and a validated hex accent may be painted in a staff preview.
  const brandThemes = {
    command: ['#101529','#f7f1e7','#f3a257'], 'command-light': ['#fffdf9','#1d2340','#85400f'],
    polar: ['#091c21','#e9f7f5','#bce4e5'], 'polar-light': ['#f9fdfc','#092e38','#005465'],
    ember: ['#20140e','#f9eede','#f68c50'], 'ember-light': ['#fffcf6','#382016','#882e18'],
    verdant: ['#0d1d19','#f1f4dd','#f58e84'], 'verdant-light': ['#fafbf3','#182e24','#004f46']
  };
  const brandHex = /^#[\da-f]{6}$/i;
  const brandRaster = /^data:image\/(png|jpeg|webp|gif);base64,([A-Za-z0-9+/]+=*)$/;
  const brandText = key => t('configuration.branding.' + key);
  function brandLabel(value) {
    const [theme, light] = value.split('-');
    return theme.charAt(0).toUpperCase() + theme.slice(1) + ' · ' + brandText(light ? 'light' : 'dark');
  }

  function brandField(setting, base, hint) {
    const key = setting.key.slice('branding.'.length);
    const field = { ...base, hint, type: 'text', optional: true };
    const invalid = t('shell.field.format');
    if (key === 'name') return { ...field, max: 64, check: value => /[<>\p{Cc}]/u.test(value) ? invalid : '' };
    if (key === 'accent') return { ...field, placeholder: '#f3a257', max: 7, check: value => !value || brandHex.test(value) ? '' : invalid };
    if (key === 'theme') return { ...field, type: 'choice', options: Object.keys(brandThemes).map(value => [value, brandLabel(value)]) };
    if (key === 'logo') return { ...field, type: 'brandLogo', max: 65536, check: value =>
      !value || (value.length <= 65536 && (brandRaster.test(value) ||
        (value.length <= 2049 && /^\/[\w./-]+\.(?:png|jpe?g|gif|webp)$/i.test(value)
          && value.slice(1).split('/').every(part => part && part !== '.' && part !== '..')))) ? '' : invalid };
    return { ...field, type: 'area', max: 16384, rows: 12, check: value => {
      if (value && key === 'js' && !setting.jsAllowed) return brandText('locked');
      if (new TextEncoder().encode(value).length > 16384) return setting.description;
      if (key === 'css' && /[<>@\\]|\/\*|(?:url|image|image-set|src|expression)\(|-moz-binding|behavior:/i.test(value.replace(/\s+/g,''))) return setting.description;
      if (key === 'js' && /<\/script/i.test(value)) return invalid;
      return '';
    } };
  }

  const brandLogoSummary = value => brandRaster.test(value)
    ? value.slice(11, value.indexOf(';')).toUpperCase() + ' · ' + formatNumber(value.length) + ' B' : value;
  FIELD_TYPES.brandLogo = { ...FIELD_TYPES.text, show: (_, value) => brandLogoSummary(value) };

  // No remote loads or CSP exemptions. Only raster bytes enter the decoder;
  // local paths remain text because the admin host may differ from the game.
  async function brandSample(root, settings, key, draft) {
    const value = part => ('branding.' + part === key ? draft : settings.find(row => row.key === 'branding.' + part)?.value) || '';
    const theme = value('theme') || 'command';
    const [background, ink, accent] = Object.hasOwn(brandThemes, theme) ? brandThemes[theme] : brandThemes.command;
    const logo = value('logo');
    const data = logo.length <= 65536 && brandRaster.exec(logo);
    root.innerHTML = '<div class="brand-sample"><canvas width="144" height="144" hidden></canvas><div><strong dir="auto"></strong><small></small></div></div>';
    const card = root.firstElementChild;
    card.style.backgroundColor = background;
    card.style.color = ink;
    card.style.borderInlineStartColor = brandHex.test(value('accent')) ? value('accent') : accent;
    $('strong', card).textContent = value('name') || 'Universus';
    $('small', card).textContent = brandLabel(theme) + (logo && !data && logo.startsWith('/') ? ' · ' + logo : '');
    if (!data) return;
    try { await drawBrandBitmap($('canvas', card), data); }
    catch { $('small', card).textContent = t('shell.field.format'); }
  }

  async function drawBrandBitmap(canvas, data) {
    const bytes = Uint8Array.from(atob(data[2]), char => char.charCodeAt(0));
    const bitmap = await createImageBitmap(new Blob([bytes], { type: 'image/' + data[1] }));
    try {
      const scale = Math.min(canvas.width / bitmap.width, canvas.height / bitmap.height);
      const width = bitmap.width * scale, height = bitmap.height * scale;
      canvas.getContext('2d').drawImage(bitmap, (canvas.width - width) / 2, (canvas.height - height) / 2, width, height);
      canvas.hidden = false;
    } finally { bitmap.close(); }
  }

  async function brandUpload(file) {
    if (!['image/png','image/jpeg','image/webp','image/gif'].includes(file.type) || file.size > 5242880) throw new Error();
    const bitmap = await createImageBitmap(file);
    try {
      const canvas = document.createElement('canvas');
      for (const size of [320, 192, 96]) {
        const scale = Math.min(1, size / Math.max(bitmap.width, bitmap.height));
        canvas.width = Math.max(1, Math.round(bitmap.width * scale));
        canvas.height = Math.max(1, Math.round(bitmap.height * scale));
        canvas.getContext('2d').drawImage(bitmap, 0, 0, canvas.width, canvas.height);
        const raster = canvas.toDataURL('image/webp', 0.9);
        if (raster.length <= 65536 && brandRaster.test(raster)) return raster;
      }
    } finally { bitmap.close(); }
    throw new Error();
  }

  function wireBrand(dialog, setting, settings) {
    const field = $('#edit-value', dialog);
    const editor = $('[data-edit]', dialog);
    if (['branding.js','branding.css'].includes(setting.key)) {
      field.spellcheck = false;
      field.dir = 'ltr';
      field.classList.add('brand-source');
      return;
    }
    const sample = document.createElement('div');
    editor.prepend(sample);
    const update = () => brandSample(sample, settings, setting.key, field.value.trim());
    field.addEventListener('input', update);
    update();
    if (setting.key === 'branding.accent') {
      const color = document.createElement('input');
      color.type = 'color';
      color.setAttribute('aria-label', setting.name);
      color.value = brandHex.test(field.value) ? field.value : '#f3a257';
      color.addEventListener('input', () => { field.value = color.value; update(); });
      field.addEventListener('input', () => { if (brandHex.test(field.value)) color.value = field.value; });
      field.before(color);
    }
    if (setting.key !== 'branding.logo') return;
    const select = document.createElement('input');
    select.type = 'file';
    select.accept = 'image/png,image/jpeg,image/webp,image/gif';
    select.setAttribute('aria-label', setting.name);
    field.before(select);
    select.addEventListener('change', async () => {
      const file = select.files[0];
      if (!file) return;
      const submit = $('[type="submit"]', editor);
      submit.disabled = select.disabled = field.disabled = true;
      try {
        field.value = await brandUpload(file);
        fieldError(field, '');
        update();
      } catch { fieldError(field, t('shell.field.format')); }
      finally { select.value = ''; submit.disabled = select.disabled = field.disabled = false; }
    });
  }

  function brandReview(script) {
    return script ? '<div class="field field-check"><input id="brand-reviewed" type="checkbox" required aria-describedby="brand-reviewed-error"><label for="brand-reviewed">'
      + escapeHtml(brandText('confirm')) + '</label><p class="field-error" id="brand-reviewed-error" hidden></p></div>' : '';
  }
