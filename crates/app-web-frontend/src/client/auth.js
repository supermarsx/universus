  function wireAuthentication() {
    $$('[data-auth-form]').forEach((form) => {
      form.addEventListener('submit', async (event) => {
        event.preventDefault();
        const submit = $('button[type="submit"]', form);
        const data = Object.fromEntries(new FormData(form).entries());
        if (form.dataset.authForm === 'register') {
          if (data.password !== data.password_confirm) {
            feedback(form, 'Passwords do not match.', true);
            return;
          }
          delete data.password_confirm;
        }
        submit.disabled = true;
        feedback(form, 'Contacting the universe gateway…');
        try {
          const payload = await api(`/api/auth/${form.dataset.authForm}`, {
            method: 'POST', body: jsonBody(data)
          });
          if (!payload?.sessionId) throw new Error('The gateway did not return a session id.');
          feedback(form, 'Session established. Opening command center…');
          window.location.assign('/overview');
        } catch (error) {
          feedback(form, error.message, true);
          submit.disabled = false;
        }
      });
    });

    $('#logout-link')?.addEventListener('click', async (event) => {
      event.preventDefault();
      try {
        await api('/api/auth/logout', { method: 'POST', body: jsonBody({}) });
      } catch (_) {
        // Local session removal must still succeed when the gateway is offline.
      }
      window.location.assign('/login');
    });
  }

