  // --- Joint attacks --------------------------------------------------------

  /** Under which names a mission of several players appears, and its picture. */
  const missionIcon = (name) => ({ acs_attack: 'm-attack', acs_join: 'm-attack', acs_defend: 'defences' }[name] || (MISSIONS[name] ? `m-${name}` : 'fleet'));

  function jointMember(member) {
    const notes = [member.leads && t('gameplay.joint.leads'), !member.takingPart && t('gameplay.joint.turned_back')].filter(Boolean);
    return `<li><span>${playerName(member.username)}</span>${notes.length ? ` <small>${escapeHtml(listFormat.format(notes))}</small>` : ''}</li>`;
  }

  function jointItem(group) {
    const target = place(group.target);
    const button = (action, label, tone = 'secondary') => `<button type="button" class="${tone} compact-button" data-joint-${action}="${escapeHtml(group.groupId)}" aria-label="${escapeHtml(t('gameplay.joint.action_named', { action: label, place: target }))}">${escapeHtml(label)}</button>`;
    const actions = { leader: () => button('invite', t('gameplay.joint.invite')), invited: () => button('join', t('gameplay.joint.join'), '') + button('decline', t('gameplay.joint.decline')) }[group.role]?.() || '';
    const invited = (group.invitations || []).filter((invitation) => invitation.status === 'open').map((invitation) => invitation.username);
    return `<li class="joint-attack" data-joint="${escapeHtml(group.groupId)}"><span class="order-icon mission-attack">${icon('m-attack')}</span>
      <div class="movement-text"><strong>${escapeHtml(t('gameplay.joint.on', { place: target, kind: placeKind(group.target.kind) }))}</strong> <span class="status-chip${group.role === 'invited' ? ' warn' : ''}">${escapeHtml({ leader: () => t('gameplay.joint.role_leader'), member: () => t('gameplay.joint.role_member'), invited: () => t('gameplay.joint.role_invited') }[group.role]())}</span>
        <ul class="joint-members" aria-label="${escapeHtml(t('gameplay.joint.members', { amount: group.members.filter((member) => member.takingPart).length, total: numeric(group.maxParticipants) }))}">${group.members.map(jointMember).join('')}</ul>${invited.length ? `<small>${markBots(t('gameplay.joint.waiting_for', { names: listFormat.format(invited) }))}</small>` : ''}</div>
      <div class="movement-time"><time class="queue-time" data-ends="${numeric(group.arrivesAt) * 1000}">${escapeHtml(formatDuration(Math.max(0, group.arrivesAt - group.now)))}</time><small>${escapeHtml(t('gameplay.fleet.there_at', { time: shortMoment(group.arrivesAt) }))}</small></div>
      <div class="movement-actions">${actions}</div></li>`;
  }

  const jointPanel = (groups) => (groups.length ? `<section class="panel"><div class="panel-heading"><h2>${escapeHtml(t('gameplay.joint.title'))}</h2><span class="count-badge">${formatNumber(groups.length)}</span></div><ul class="movements">${groups.map(jointItem).join('')}</ul></section>` : '');

  async function openJointAttack(fleet) {
    try {
      await send('/api/acs', { fleetId: String(fleet) });
      notify({ tone: 'good', id: 'joint', text: t('gameplay.joint.opened') });
    } catch (error) { notify({ tone: 'danger', id: 'joint', text: error.message }); }
    refreshPage();
  }

  /** Stays open, so that several allies can be asked one after the other. */
  function inviteToJointAttack(group) {
    const dialog = document.createElement('dialog');
    dialog.setAttribute('aria-labelledby', 'invite-title');
    dialog.innerHTML = `<h2 id="invite-title">${escapeHtml(t('gameplay.joint.invite_title'))}</h2><p>${escapeHtml(t('gameplay.joint.invite_text'))}</p>
      <form method="post" novalidate><div class="field"><label for="invite-name">${escapeHtml(t('gameplay.joint.player'))}</label><input id="invite-name" name="username" autocomplete="off" autocapitalize="off" spellcheck="false" autofocus required></div><p class="form-feedback" role="status"></p>
      <div class="dialog-actions"><button type="button" class="secondary" data-close>${escapeHtml(t('shell.close'))}</button><button type="submit">${escapeHtml(t('gameplay.joint.invite'))}</button></div></form>`;
    document.body.append(dialog);
    const form = $('form', dialog);
    form.addEventListener('submit', (event) => {
      event.preventDefault();
      const username = form.elements.username.value.trim();
      if (!username) return feedback(form, t('gameplay.joint.name_missing'), true);
      withButtonLock($('[type="submit"]', form), async () => {
        try {
          await send(`/api/acs/${id(group)}/invitations`, { username });
          form.elements.username.value = '';
          feedback(form, t('gameplay.joint.invited', { name: username }));
        } catch (error) { feedback(form, error.message, true); }
        form.elements.username.focus();
        refreshPage();
      });
    });
    dialog.addEventListener('close', () => dialog.remove(), { once: true });
    openDialog(dialog);
  }

  async function declineJointAttack(group) {
    try {
      await send(`/api/acs/${id(group)}/decline`);
      notify({ tone: 'good', id: 'joint', text: t('gameplay.joint.declined') });
    } catch (error) { notify({ tone: 'danger', id: 'joint', text: error.message }); }
    refreshPage();
  }

  /** When a planned flight arrives and is back if it leaves at `now`. The clock
   * runs on, but a fleet that joins waits for the group. */
  function flightTimes(trip, now) {
    const flown = now + trip.durationSeconds;
    const arrival = trip.latestDepartureAt ? Math.max(trip.arrivesAt, flown) : flown;
    return { arrival, back: arrival + numeric(trip.returnsAt) - trip.arrivesAt };
  }

  // On the fleet page the form takes over; from other pages the way leads there.
  function joinJointAttack(group) {
    const joinIn = page?.root._fleet?.joinIn;
    if (joinIn) joinIn(group);
    else window.location.assign(`/fleet?join=${id(group)}`);
  }

  document.addEventListener('click', (event) => {
    const button = event.target.closest?.('[data-together], [data-joint-invite], [data-joint-join], [data-joint-decline]');
    if (!button) return;
    const { together, jointInvite, jointJoin, jointDecline } = button.dataset;
    if (jointInvite) return inviteToJointAttack(jointInvite);
    if (jointJoin) return joinJointAttack(jointJoin);
    withButtonLock(button, () => (together ? openJointAttack(together) : declineJointAttack(jointDecline)));
  });

