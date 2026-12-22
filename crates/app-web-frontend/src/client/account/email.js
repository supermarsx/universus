  /** Whether the address is confirmed, until when it has to be, and a new link. */
  async function loadEmail(root) {
    try {
      const { verificationDueAtUnix: due } = await api('/api/auth/conditions');
      root.innerHTML = due === null
        ? `<article class="panel"><p>${escapeHtml(t('account.email.confirmed'))}</p></article>`
        : `<article class="panel"><p>${escapeHtml(t('account.email.due', { date: formatDateTime(due * 1000) }))}</p>
          <form class="stacked-form" novalidate><p class="form-feedback" role="status" aria-live="polite"></p><button type="submit">${escapeHtml(t('public.email.resend'))}</button></form></article>`;
      const form = $('form', root);
      form?.addEventListener('submit', (event) => {
        event.preventDefault();
        submitForm(form, t('public.email.progress'), async () => {
          await api('/api/auth/email/verification', { method: 'POST' });
          feedback(form, t('public.email.resent'));
        });
      });
      finish(root);
    } catch (error) { failure(root, error, () => loadEmail(root)); }
  }
  registerView('email', loadEmail);

