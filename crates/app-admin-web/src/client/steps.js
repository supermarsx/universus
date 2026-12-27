  // --- The way in ------------------------------------------------------------

  const openAdminSession = () => api('/api/admin/session', { method: 'POST' });

  /** "Firefox on Windows": how this device appears in the list of sessions. */
  function deviceLabel() {
    const agent = navigator.userAgent;
    const find = (names) => names.find(([mark]) => agent.includes(mark))?.[1];
    const browser = find([['Edg/', 'Edge'], ['OPR/', 'Opera'], ['Firefox/', 'Firefox'], ['Chrome/', 'Chrome'], ['Safari/', 'Safari']]);
    const system = find([['Windows', 'Windows'], ['Android', 'Android'], ['iPhone', 'iPhone'], ['iPad', 'iPad'], ['Mac OS X', 'macOS'], ['Linux', 'Linux']]);
    return [browser, system].filter(Boolean).join(', ') || undefined;
  }

  /** Signs in, with a challenge if the API asks for one after failures. */
  async function postSignIn(form, body) {
    let challenge;
    for (let round = 0; round < 3; round += 1) {
      try { return await api('/api/auth/login', { method: 'POST', body: jsonBody({ ...body, challenge }) }); }
      catch (error) {
        if (error.code !== 'challenge_required' || !error.challenge) throw error;
        feedback(form, t('admin.sign_in.challenge'));
        challenge = await solveChallenge(error.challenge);
      }
    }
    throw new Error(t('admin.sign_in.challenge_failed'));
  }

  function wireSignIn(form) {
    const { email, password, code } = form.elements;
    const steps = Object.fromEntries($$('[data-step]', form).map((node) => [node.dataset.step, node]));
    const askForCode = () => {
      steps.password.hidden = true;
      steps.code.hidden = false;
      code.disabled = false;
      feedback(form, '');
      code.focus();
    };
    form.addEventListener('submit', (event) => {
      event.preventDefault();
      if (!validateForm(form)) return;
      submitForm(form, t('admin.checking'), async () => {
        const body = { email: email.value, password: password.value, deviceLabel: deviceLabel() };
        if (!code.disabled) body.code = typedCode(code.value);
        try { await postSignIn(form, body); }
        catch (error) {
          if (error.code === 'second_factor_required') {
            askForCode();
            throw new Error('');
          }
          if (error.code === 'second_factor_invalid') {
            fieldError(code, error.message);
            code.select();
            throw new Error('');
          }
          throw error;
        }
        // Password and code were just given, so nothing else is missing for
        // those who are set up. For others the page shows the next step.
        if (!code.disabled) await captureApi('/api/admin/session', { method: 'POST' });
        window.location.reload();
      });
    });
    focusFirst(email);
  }

  /**
   * The QR picture of the key, drawn from the squares the server computed. The
   * key is in it, so it never goes to another service. The key as text stays.
   */
  function drawQr(slot, qr) {
    const { size, path } = qr || {};
    slot.hidden = true;
    if (!(Number.isInteger(size) && size > 0 && size < 400) || !/^[Mhvz0-9 -]+$/.test(path || '')) return;
    const make = (name, attributes) => {
      const node = document.createElementNS('http://www.w3.org/2000/svg', name);
      Object.entries(attributes).forEach(([key, value]) => node.setAttribute(key, value));
      return node;
    };
    const picture = make('svg', { viewBox: `0 0 ${size} ${size}`, role: 'img', 'aria-label': t('admin.enrol.qr'), 'shape-rendering': 'crispEdges' });
    picture.append(make('path', { d: path }));
    slot.replaceChildren(picture);
    slot.hidden = false;
  }

  function wireEnrolment(form) {
    const codeForm = $('[data-step-form="enrol-code"]');
    const recovery = $('[data-recovery]');
    form.addEventListener('submit', (event) => {
      event.preventDefault();
      if (!validateForm(form)) return;
      const { password } = form.elements;
      submitForm(form, t('admin.checking'), async () => {
        let factor;
        try { factor = await api('/api/auth/second-factor/enrolment', { method: 'POST', body: jsonBody({ password: password.value }) }); }
        catch (error) {
          if (error.code !== 'password_incorrect') throw error;
          fieldError(password, error.message);
          password.select();
          throw new Error('');
        }
        $('[data-secret]', codeForm).textContent = factor.secret.replace(/(.{4})(?=.)/g, '$1 ');
        drawQr($('[data-qr]', codeForm), factor.qr);
        // Only what an authenticator app understands, whatever the answer says.
        if (factor.uri.startsWith('otpauth://')) $('[data-secret-link]', codeForm).href = factor.uri;
        form.hidden = true;
        codeForm.hidden = false;
        codeForm.elements.code.focus();
      });
    });
    const copy = $('[data-copy]', codeForm);
    copy.addEventListener('click', async () => {
      try {
        await navigator.clipboard.writeText(typedCode($('[data-secret]', codeForm).textContent));
        feedback(codeForm, t('admin.copied'));
      } catch (_) { feedback(codeForm, t('admin.copy_failed'), true); }
    });
    codeForm.addEventListener('submit', (event) => {
      event.preventDefault();
      if (!validateForm(codeForm)) return;
      const { code } = codeForm.elements;
      submitForm(codeForm, t('admin.checking'), async () => {
        let answer;
        try { answer = await api('/api/auth/second-factor/confirmation', { method: 'POST', body: jsonBody({ code: typedCode(code.value) }) }); }
        catch (error) {
          if (error.code !== 'second_factor_invalid') throw error;
          fieldError(code, error.message);
          code.select();
          throw new Error('');
        }
        showRecoveryCodes($('[data-codes]', recovery), answer.recoveryCodes);
        codeForm.hidden = true;
        recovery.hidden = false;
        recovery.focus();
      });
    });
    $('[data-continue]', recovery).addEventListener('click', () => window.location.reload());
    focusFirst(form.elements.password);
  }

  const showRecoveryCodes = (list, codes) => {
    list.innerHTML = codes.map((code) => `<li><code>${escapeHtml(code)}</code></li>`).join('');
  };

  function wireApproval(form) {
    const { activation } = form.elements;
    form.addEventListener('submit', (event) => {
      event.preventDefault();
      if (!validateForm(form)) return;
      submitForm(form, t('admin.checking'), async () => {
        try { await api('/api/admin/session/activation', { method: 'POST', body: jsonBody({ code: activation.value.trim() }) }); }
        catch (error) {
          if (error.code !== 'activation_code_invalid') throw error;
          fieldError(activation, error.message);
          activation.select();
          throw new Error('');
        }
        // Works if the sign-in was minutes ago. Otherwise the page asks again.
        await captureApi('/api/admin/session', { method: 'POST' });
        window.location.reload();
      });
    });
    focusFirst(activation);
  }

  function wireConfirmation(form) {
    form.addEventListener('submit', (event) => {
      event.preventDefault();
      if (!validateForm(form)) return;
      submitForm(form, t('admin.checking'), async () => {
        await confirmIdentity(form);
        await openAdminSession();
        window.location.reload();
      });
    });
    focusFirst(form.elements.password);
  }

  function wireResume(form) {
    form.addEventListener('submit', event => {
      event.preventDefault();
      submitForm(form, t('admin.checking'), async () => {
        try { await openAdminSession(); }
        catch (error) {
          if (error.code !== 'step_up_required') throw error;
        }
        // If the proof expired while this page was open, show the full prompt.
        window.location.reload();
      });
    });
  }

  function wireSteps() {
    const wiring = { 'sign-in': wireSignIn, enrol: wireEnrolment, approve: wireApproval, confirm: wireConfirmation, resume: wireResume };
    const forms = $$('[data-step-form]');
    // The form for the key has no entry: the one before it wires both.
    forms.forEach((form) => wiring[form.dataset.stepForm]?.(form));
    forms.forEach(releaseForm);
    $$('[data-still-loading]').forEach((node) => node.remove());
  }

