  // --- Account pages: shared pieces -----------------------------------------

  /** A labelled input with room for a hint and an error, like `field()` in pages/public.rs. `attributes` is HTML. */
  function accountField({ id, label, attributes, hint = '' }) {
    const described = `${hint ? `${id}-hint ` : ''}${id}-error`;
    return `<div class="field"><label for="${id}">${escapeHtml(label)}</label><input id="${id}" ${attributes} aria-describedby="${described}">${hint ? `<p class="field-hint" id="${id}-hint">${escapeHtml(hint)}</p>` : ''}<p class="field-error" id="${id}-error" hidden></p></div>`;
  }
  const FORM_FEEDBACK = '<p class="form-feedback" role="status" aria-live="polite"></p>';
  const newPasswordFields = () => [
    accountField({ id: 'password', label: t('public.field.new_password'), hint: t('public.field.password_hint'), attributes: 'type="password" name="password" required minlength="8" maxlength="1024" autocomplete="new-password"' }),
    accountField({ id: 'password-confirm', label: t('public.field.password_confirm'), attributes: 'type="password" name="password_confirm" required autocomplete="new-password"' })
  ].join('');
  const currentPasswordField = (id = 'current-password') => accountField({ id, label: t('account.current_password'), attributes: 'type="password" name="current" required maxlength="1024" autocomplete="current-password"' });

  /** A switch with its text. `data` becomes `data-…` attributes. */
  function switchRow({ label, detail = '', checked, disabled = false, data = {} }) {
    const attributes = Object.entries(data).map(([name, value]) => `data-${name}="${escapeHtml(value)}"`).join(' ');
    return `<label class="switch-row"><input type="checkbox" role="switch" ${attributes}${checked ? ' checked' : ''}${disabled ? ' disabled' : ''}><span><strong>${escapeHtml(label)}</strong>${detail ? `<small>${escapeHtml(detail)}</small>` : ''}</span></label>`;
  }

  /** Checks a form and sends it with `task(form)`. Errors appear in the form. */
  function onSubmit(form, progress, task, check = () => true) {
    form.addEventListener('input', (event) => { if (event.target.id) fieldError(event.target, ''); });
    form.addEventListener('submit', (event) => {
      event.preventDefault();
      if (validateForm(form) && check(form)) submitForm(form, progress, () => task(form));
    });
  }

  /** Shows a view of the account from its start. Handlers of the old one are gone. */
  function reopenView(root, load, message = '') {
    if (message) notify({ tone: 'good', id: 'account', text: message });
    restartView(root) || load(root);
  }

  /** Saves a switch at once. Puts it back if that did not work. */
  function onSwitch(input, save) {
    input.addEventListener('change', () => withButtonLock(input, async () => {
      try {
        await save(input.checked);
        notify({ tone: 'good', id: 'account', text: t('account.saved') });
      } catch (error) {
        input.checked = !input.checked;
        notify({ tone: 'danger', id: 'account', text: error.message });
      }
    }));
  }

  /** What an assistant may do with `empire:read`, in the language of the player. */
  const assistantScope = (scope, description) => named(`assistant.scope.${scope.replace(':', '_')}`, description || scope);

  /** Puts a text on the clipboard, or says that the browser did not allow it. */
  async function copyText(text) {
    try {
      await navigator.clipboard.writeText(text);
      notify({ tone: 'good', id: 'copied', text: t('account.copied') });
    } catch (_) { notify({ tone: 'warn', id: 'copied', text: t('account.copy_failed') }); }
  }

  /** Lets the browser save a text or blob as a file. */
  function saveFile(contents, name) {
    const address = URL.createObjectURL(contents);
    const link = document.createElement('a');
    link.href = address;
    link.download = name;
    document.body.append(link);
    link.click();
    link.remove();
    // Not at once: the browser may not have opened it yet.
    window.setTimeout(() => URL.revokeObjectURL(address), 60000);
  }

