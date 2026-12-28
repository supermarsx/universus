// A receipt reflects what the server accepted, including its timestamp.
  function supportReceipt(item) {
    return [
      `Universus · ${t('page.support')} #${item.id}`,
      `${t('social.support.submitted')} ${new Date(item.submittedAt * 1000).toISOString()}`,
      '', supportSummary(item)
    ].join('\n');
  }

  function supportTypes() {
    return {
      withdrawal: t('social.support.withdrawal'), refund: t('social.support.refund'),
      nonconformity: t('social.support.nonconformity'), privacy: t('social.support.privacy'),
      other: t('social.support.other')
    };
  }

  function supportSummary(item) {
    return [
      item.category === 'withdrawal' ? t('social.support.statement') : supportTypes()[item.category],
      item.fullName && `${t('social.support.name')} — ${item.fullName}`,
      item.confirmationEmail && `${t('social.support.email')} — ${item.confirmationEmail}`,
      item.orderId && `${t('commerce.order.number')} — #${item.orderId}`,
      item.contract && `${t('social.support.contract')} — ${item.contract}`,
      item.details && `${t('gameplay.details')} — ${item.details}`
    ].filter(Boolean).join('\n');
  }

  async function loadSupport(root) {
    if (meta('staff-view')) {
      root.textContent = t('shell.staff_view.text');
      return;
    }
    const types = supportTypes();
    const status = {
      open: t('social.support.open'), reviewing: t('social.support.reviewing'),
      declined: t('social.support.declined'), resolved: t('social.support.resolved')
    };
    const params = query();
    const orderId = Number(params.get('order'));
    const order = Number.isSafeInteger(orderId) && orderId > 0 ? orderId : null;
    const e = escapeHtml;
    root.innerHTML = `<section class="panel support-panel">
      <form method="post" class="stacked-form" autocomplete="off">
        <fieldset class="support-types"><legend>${e(t('social.support.topic'))}</legend>
        ${Object.entries(types).map(([key, label]) => `<label><input type="radio" name="category" value="${key}"><span>${e(label)}</span></label>`).join('')}</fieldset>
        <div class="support-commerce">
          ${order ? `<p><a href="/shop?order=${order}">${e(t('commerce.order.number'))} #${order}</a></p>` : ''}
          <label>${e(t('social.support.contract'))}<input name="contract" maxlength="240" type="text"></label>
          <div class="support-contact">
            <label>${e(t('social.support.name'))}<input type="text" name="fullName" autocomplete="name" maxlength="150"></label>
            <label>${e(t('social.support.email'))}<input type="email" name="confirmationEmail" autocomplete="email" maxlength="254" pattern=".+@.+[.].+" aria-describedby="case-mail"></label>
            <small id="case-mail">${e(t('social.support.mail'))}</small>
          </div>
          <p><a href="/shop?tab=history">${e(t('commerce.order.back'))}</a> · <a href="/returns">${e(t('page.returns'))}</a></p>
        </div>
        <label>${e(t('gameplay.details'))}<textarea name="details" maxlength="2000" rows="4" aria-describedby="case-tip"></textarea></label>
        <small id="case-tip">${e(t('social.support.tip'))}</small>
        <div><button type="submit"></button></div>
        <p role="status" tabindex="-1"></p>
      </form>
      <nav class="button-row" aria-label="${e(types.privacy)}"><a href="/account/privacy#privacy-export">${e(t('account.privacy.export'))}</a>
        <a href="/account/privacy#privacy-erasure">${e(t('account.privacy.erase'))}</a></nav>
    </section>
    <section class="panel support-history">
      <div class="button-row"><h2>${e(t('social.support.history'))}</h2><button class="secondary" type="button" data-refresh-cases>${e(t('shell.view.refresh'))}</button></div>
      <div data-cases></div>
    </section>`;
    const form = $('form', root);
    const fields = form.elements;
    const submit = $('[type="submit"]', form);
    const feedback = $('[role="status"]', form);
    const list = $('[data-cases]', root);
    const refresh = $('[data-refresh-cases]', root);
    let records = [], revision = 0;
    function selectTopic() {
      const kind = fields.category.value;
      const withdrawal = kind === 'withdrawal';
      const purchase = withdrawal || kind === 'refund' || kind === 'nonconformity';
      $('.support-commerce', form).hidden = !purchase;
      $('.support-contact', form).hidden = !withdrawal;
      fields.fullName.disabled = fields.confirmationEmail.disabled = !withdrawal;
      fields.fullName.required = fields.confirmationEmail.required = withdrawal;
      fields.contract.disabled = !purchase;
      fields.contract.required = withdrawal && !order;
      submit.textContent = withdrawal ? t('social.support.review') : t('social.messages.send');
    }
    fields.category.value = Object.hasOwn(types, params.get('category')) ? params.get('category') : order ? 'refund' : 'other';
    selectTopic();
    form.addEventListener('change', selectTopic);
    form.addEventListener('input', ({ target }) => {
      target.setCustomValidity('');
      feedback.textContent = '';
    });
    function draw(recent = null) {
      list.innerHTML = records.map((item, index) => `<details${item.id === recent ? ' open' : ''}>
        <summary>#${e(item.id)} · ${e(types[item.category])} <span class="status-chip">${e(status[item.status])}</span> ${momentOf(item.submittedAt)}</summary>
        <p class="support-copy">${e(supportSummary(item))}</p>
        ${item.dueAt && ['open', 'reviewing'].includes(item.status) ? `<p>${e(t('social.support.due'))} ${momentOf(item.dueAt)}</p>` : ''}
        ${item.response ? `<h3>${e(t('social.support.response'))} · ${momentOf(item.updatedAt)}</h3><p class="support-copy">${e(item.response)}</p>` : ''}
        <button type="button" class="secondary" data-receipt="${index}">${e(t('social.support.receipt'))}</button>
      </details>`).join('') || `<p>${e(t('social.support.empty'))}</p>`;
    }
    list.addEventListener('click', event => {
      const button = event.target.closest('[data-receipt]');
      if (!button) return;
      const item = records[Number(button.dataset.receipt)];
      saveFile(new Blob([supportReceipt(item)], { type: 'text/plain;charset=utf-8' }), `universus-${item.id}.txt`);
    });
    async function read() {
      const requested = ++revision;
      try {
        const data = await api('/api/support/cases', { fresh: true });
        if (requested !== revision || !root.isConnected) return;
        records = data.cases;
        draw();
      } catch (error) {
        if (requested !== revision || !root.isConnected) return;
        if (!records.length) list.textContent = t('shell.view.failed');
        tellRefusal(error, 'support');
      }
    }
    refresh.addEventListener('click', () => withButtonLock(refresh, read));
    form.addEventListener('submit', event => {
      event.preventDefault();
      withButtonLock(submit, async () => {
        const body = { category: fields.category.value };
        for (const field of [fields.fullName, fields.confirmationEmail, fields.contract, fields.details]) {
          if (field.disabled) continue;
          if (!field.value.trim() && field.required) {
            field.setCustomValidity(t('social.support.required'));
            field.reportValidity();
            return;
          }
          if (field.value.trim()) body[field.name] = field.value.trim();
        }
        if (order && !fields.contract.disabled) body.orderId = order;
        if (body.category === 'withdrawal' && !await confirmAction({
          title: t('social.support.review'), text: supportSummary(body), confirm: t('social.support.confirm')
        })) return;
        if (!root.isConnected) return;
        form.inert = true;
        try {
          const result = await send('/api/support/cases', body);
          if (!root.isConnected) return;
          revision++;
          records = [result.case, ...records.filter(item => item.id !== result.case.id)];
          draw(result.case.id);
          form.reset();
          fields.category.value = body.category;
          selectTopic();
          feedback.textContent = t('social.support.received', { id: result.case.id });
          if (body.category === 'withdrawal') {
            feedback.textContent += ' ' + (result.case.emailQueued ? t('social.support.queued') : t('social.support.not_queued'));
          }
        } catch (error) {
          feedback.textContent = reasonOf(error);
          tellRefusal(error, 'support');
        } finally {
          form.inert = false;
          feedback.focus();
        }
      });
    });
    await read();
  }
