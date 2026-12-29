// A receipt reflects what the server accepted, including its timestamp.
  function supportReceipt(item) {
    return [
      `Universus · ${t('page.support')} #${item.id}`,
      `${t('social.support.submitted')} ${new Date(item.submittedAt * 1000).toISOString()}`,
      '', supportSummary(item)
    ].join('\n');
  }

  const supportSalesActions = ['withdrawal', 'refund', 'nonconformity'];
  const supportSubjects = {
    sales: [...supportSalesActions, 'payment_error', 'duplicate_charge', 'missing_delivery', 'unauthorized_charge', 'other'],
    privacy: ['access', 'correction', 'erasure', 'portability', 'restriction', 'objection', 'consent', 'other'],
    abuse: ['harassment', 'cheating', 'impersonation', 'phishing', 'spam', 'inappropriate_content', 'other'],
    suggestion: ['suggestion'], moderator_report: ['moderator_report'],
    resolution_report: ['resolution_report'], appeal: ['appeal'],
    other: ['account', 'technical', 'gameplay', 'other']
  };

  function supportTypes() {
    return {
      sales: t('social.support.sales'), privacy: t('social.support.gdpr'),
      abuse: t('social.support.abuse'), suggestion: t('social.support.suggestion'),
      moderator_report: t('social.support.moderator_report'),
      resolution_report: t('social.support.resolution_report'), appeal: t('social.support.appeal'),
      other: t('social.support.miscellaneous')
    };
  }

  function supportSubjectLabels() {
    return {
      ...supportTypes(),
      withdrawal: t('social.support.withdraw'), refund: t('social.support.refund'),
      nonconformity: t('social.support.nonconformity'), other: t('social.support.other'),
      payment_error: t('social.support.payment_error'),
      duplicate_charge: t('social.support.duplicate_charge'),
      missing_delivery: t('social.support.missing_delivery'),
      unauthorized_charge: t('social.support.unauthorized_charge'),
      access: t('social.support.access'),
      correction: t('social.support.correction'),
      erasure: t('social.support.erasure'),
      portability: t('social.support.portability'),
      restriction: t('social.support.restriction'),
      objection: t('social.support.objection'),
      consent: t('social.support.consent'),
      harassment: t('social.support.harassment'),
      cheating: t('social.support.cheating'),
      impersonation: t('social.support.impersonation'),
      phishing: t('social.support.phishing'),
      spam: t('social.support.spam'),
      inappropriate_content: t('social.support.inappropriate_content'),
      account: t('social.support.account'),
      technical: t('social.support.technical'),
      gameplay: t('social.support.gameplay')
    };
  }

  // Older sales cases and links use the action itself as the category.
  function supportChoice(category, subject, fallback = 'other') {
    if (supportSalesActions.includes(category)) return { group: 'sales', subject: category };
    const group = Object.hasOwn(supportSubjects, category) ? category : fallback;
    if (supportSubjects[group].length === 1) return { group, subject: group };
    return { group, subject: supportSubjects[group].includes(subject) ? subject : 'other' };
  }

  function supportTitle(item) {
    const { group, subject } = supportChoice(item.category, item.subject);
    const label = supportTypes()[group];
    return group === subject && group !== 'other' || !item.subject && group === item.category ? label : `${label} · ${supportSubjectLabels()[subject]}`;
  }

  function supportSummary(item) {
    return [
      supportTitle(item),
      item.category === 'withdrawal' && t('social.support.statement'),
      item.moderatorName && `${t('social.support.moderator_name')} — ${item.moderatorName}`,
      item.relatedCaseId && `${t('social.support.related')} — #${item.relatedCaseId}`,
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
        <div class="button-row"><h2>${e(t('social.support.topic'))}</h2>
          <button type="button" data-withdrawal>${e(t('social.support.withdrawal'))}</button></div>
        <div class="support-types">
          <label>${e(t('social.support.category'))}<select name="category">${Object.entries(types).map(([key, label]) => `<option value="${key}">${e(label)}</option>`).join('')}</select></label>
          <label>${e(t('social.support.subject'))}<select name="subject"></select></label>
        </div>
        <label hidden>${e(t('social.support.moderator_name'))}<input name="moderatorName" maxlength="64" type="text"></label>
        <label hidden>${e(t('social.support.related'))}<select name="relatedCaseId"></select></label>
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
        <p id="case-review-warning" class="field-hint" hidden>${e(t('social.support.review_warning'))}</p>
        <div><button type="submit"></button></div>
        <p role="status" tabindex="-1"></p>
      </form>
      <nav class="button-row" aria-label="${e(t('social.support.privacy'))}"><a href="/account/privacy#privacy-export">${e(t('account.privacy.export'))}</a>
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
      const purchase = fields.category.value === 'sales';
      const withdrawal = purchase && fields.subject.value === 'withdrawal';
      const category = fields.category.value;
      const linked = ['resolution_report', 'appeal'].includes(category);
      const moderator = category === 'moderator_report';
      $('#case-review-warning', form).hidden = !(linked || moderator);
      fields.details.setAttribute('aria-describedby', linked || moderator ? 'case-tip case-review-warning' : 'case-tip');
      fields.subject.parentElement.hidden = supportSubjects[category].length === 1;
      for (const [field, needed] of [[fields.relatedCaseId, linked], [fields.moderatorName, moderator]]) {
        field.parentElement.hidden = field.disabled = !needed;
        field.required = needed;
      }
      fields.details.required = linked || moderator || category === 'suggestion';
      const hint = linked ? t('social.support.review_tip')
        : moderator ? t('social.support.moderator_tip')
        : category === 'suggestion' ? t('social.support.suggest_tip')
        : fields.category.value === 'abuse' ? t('social.support.abuse_tip')
        : fields.category.value === 'privacy' ? t('social.support.privacy_tip')
        : withdrawal ? t('social.support.withdraw_tip')
        : purchase && !order ? t('social.support.sales_tip') : '';
      $('#case-tip', form).textContent = [hint, t('social.support.tip')].filter(Boolean).join(' ');
      $('.support-commerce', form).hidden = !purchase;
      $('.support-contact', form).hidden = !withdrawal;
      fields.fullName.disabled = fields.confirmationEmail.disabled = !withdrawal;
      fields.fullName.required = fields.confirmationEmail.required = withdrawal;
      fields.contract.disabled = !purchase;
      fields.contract.required = withdrawal && !order;
      submit.textContent = withdrawal ? t('social.support.review') : t('social.messages.send');
    }
    function choose({ group, subject }) {
      fields.category.value = group;
      const labels = supportSubjectLabels();
      fields.subject.replaceChildren(...supportSubjects[group].map(key => new Option(labels[key], key)));
      fields.subject.value = subject;
      selectTopic();
    }
    choose(supportChoice(params.get('category'), params.get('subject'), order ? 'sales' : 'other'));
    fields.category.addEventListener('change', () => choose(supportChoice(fields.category.value)));
    fields.subject.addEventListener('change', selectTopic);
    $('[data-withdrawal]', form).addEventListener('click', () => {
      choose(supportChoice('withdrawal'));
      feedback.textContent = '';
      (order ? fields.fullName : fields.contract).focus();
    });
    form.addEventListener('input', ({ target }) => {
      target.setCustomValidity('');
      feedback.textContent = '';
    });
    function draw(recent = null) {
      const prior = fields.relatedCaseId.value;
      const closed = records.filter(row => ['resolved','declined'].includes(row.status));
      fields.relatedCaseId.replaceChildren(new Option(t('social.support.select_case'), ''),
        ...closed.map(row => new Option(`#${row.id} · ${supportTitle(row)}`, row.id)));
      if (closed.some(row => String(row.id) === prior)) fields.relatedCaseId.value = prior;
      list.innerHTML = records.map((item, index) => `<details${item.id === recent ? ' open' : ''}>
        <summary>#${e(item.id)} · ${e(supportTitle(item))} <span class="status-chip">${e(status[item.status])}</span> ${momentOf(item.submittedAt)}</summary>
        <p class="support-copy">${e(supportSummary(item))}</p>
        ${item.dueAt && ['open', 'reviewing'].includes(item.status) ? `<p>${e(t('social.support.due'))} ${momentOf(item.dueAt)}</p>` : ''}
        ${item.response ? `<h3>${e(t('social.support.response'))} · ${momentOf(item.updatedAt)}</h3><p class="support-copy">${e(item.response)}</p>` : ''}
        ${['resolved', 'declined'].includes(item.status) ? ['resolution_report', 'appeal'].map(kind =>
          `<button type="button" class="secondary" data-review="${kind}" data-case="${e(item.id)}">${e(types[kind])}</button>`).join('') : ''}
        <button type="button" class="secondary" data-receipt="${index}">${e(t('social.support.receipt'))}</button>
      </details>`).join('') || `<p>${e(t('social.support.empty'))}</p>`;
    }
    list.addEventListener('click', event => {
      const review = event.target.closest('[data-review]');
      if (review) {
        choose(supportChoice(review.dataset.review));
        fields.relatedCaseId.value = review.dataset.case;
        feedback.textContent = '';
        form.scrollIntoView({ block: 'start' });
        fields.details.focus({ preventScroll: true });
        return;
      }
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
        const choice = supportChoice(fields.category.value, fields.subject.value);
        const { group, subject } = choice;
        const category = group === 'sales' && supportSalesActions.includes(subject) ? subject : group;
        const body = { category, subject };
        for (const field of [fields.fullName, fields.confirmationEmail, fields.contract, fields.details, fields.moderatorName]) {
          if (field.disabled) continue;
          if (!field.value.trim() && field.required) {
            field.setCustomValidity(t('social.support.required'));
            field.reportValidity();
            return;
          }
          if (field.value.trim()) body[field.name] = field.value.trim();
        }
        if (!fields.relatedCaseId.disabled) body.relatedCaseId = Number(fields.relatedCaseId.value);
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
          choose(choice);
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
