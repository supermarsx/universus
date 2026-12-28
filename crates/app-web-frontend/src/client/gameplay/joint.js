  // --- Joint attacks --------------------------------------------------------

  /** Under which names a mission of several players appears, and its picture. */
  const missionIcon = (name) => ({ acs_attack: 'm-attack', acs_join: 'm-attack', acs_defend: 'defences' }[name] || (MISSIONS[name] ? `m-${name}` : 'fleet'));

  // The gateway returns effective switches for this player's universe. Keep
  // ordinary missions and recalls available even if these rules cannot load.
  async function jointRules() {
    try {
      return await api('/api/acs/settings');
    } catch {
      return { acsAttackEnabled: false, acsDefendEnabled: false, unavailable: true };
    }
  }

  const jointCount = (group) => group.members.filter((member) => member.takingPart).length;
  function jointBlock(group, rules) {
    if (rules?.unavailable) return t('gameplay.joint.unavailable');
    if (rules?.acsAttackEnabled === false) return t('refusals.acs_attack_disabled');
    if (!group || group.expired || numeric(group.arrivesAt) <= Math.max(group.now, serverNow() / 1000)) return t('gameplay.joint.over');
    if (jointCount(group) >= group.maxParticipants) return t('refusals.joint_attack_full');
    return '';
  }

  function jointMember(member) {
    const notes = [member.leads && t('gameplay.joint.leads'), !member.takingPart && t('gameplay.joint.turned_back')].filter(Boolean);
    return `<li><span>${playerName(member.username)}</span>${notes.length ? ` <small>${escapeHtml(listFormat.format(notes))}</small>` : ''}</li>`;
  }

  function jointItem(group, rules) {
    const outOfInvites = group.role === 'leader' && group.invitations?.length >= rules?.acsMaxInvitations;
    const blocked = jointBlock(group, rules) || (outOfInvites ? t('refusals.joint_invitations_used') : '');
    const target = place(group.target);
    const button = (action, label, tone = 'secondary') => `<button type="button" class="${tone} compact-button" data-joint-${action}="${escapeHtml(group.groupId)}" aria-label="${escapeHtml(t('gameplay.joint.action_named', { action: label, place: target }))}">${escapeHtml(label)}</button>`;
    const actions = { leader: () => blocked ? '' : button('invite', t('gameplay.joint.invite')), invited: () => (blocked ? '' : button('join', t('gameplay.joint.join'), '')) + button('decline', t('gameplay.joint.decline')) }[group.role]?.() || '';
    const invited = (group.invitations || []).filter((invitation) => invitation.status === 'open').map((invitation) => invitation.username);
    return `<li class="joint-attack" data-joint="${escapeHtml(group.groupId)}"><span class="order-icon mission-attack">${icon('m-attack')}</span>
      <div class="movement-text"><strong>${escapeHtml(t('gameplay.joint.on', { place: target, kind: placeKind(group.target.kind) }))}</strong> <span class="status-chip${group.role === 'invited' ? ' warn' : ''}">${escapeHtml({ leader: () => t('gameplay.joint.role_leader'), member: () => t('gameplay.joint.role_member'), invited: () => t('gameplay.joint.role_invited') }[group.role]())}</span>
        <small>${escapeHtml(t('gameplay.joint.members', { amount: jointCount(group), total: numeric(group.maxParticipants) }))}</small>
        <ul class="joint-members">${group.members.map(jointMember).join('')}</ul>${invited.length ? `<small>${markBots(t('gameplay.joint.waiting_for', { names: listFormat.format(invited) }))}</small>` : ''}</div>
      <div class="movement-time"><time class="queue-time" data-ends="${numeric(group.arrivesAt) * 1000}">${escapeHtml(formatDuration(Math.max(0, group.arrivesAt - group.now)))}</time><small>${escapeHtml(t('gameplay.fleet.there_at', { time: shortMoment(group.arrivesAt) }))}</small></div>
      <div class="movement-actions">${blocked && group.role !== 'member' ? `<small>${escapeHtml(blocked)}</small>` : ''}${actions}</div></li>`;
  }

  const jointPanel = (groups, rules) => (groups.length ? `<section class="panel"><div class="panel-heading"><h2>${escapeHtml(t('gameplay.joint.title'))}</h2><span class="count-badge">${formatNumber(groups.length)}</span></div><ul class="movements">${groups.map((group) => jointItem(group, rules)).join('')}</ul></section>` : '');

  async function openJointAttack(fleet) {
    const root = page?.root;
    try {
      await send('/api/acs', { fleetId: String(fleet) });
      notify({ tone: 'good', id: 'joint', text: t('gameplay.joint.opened') });
    } catch (error) { notify({ tone: 'danger', id: 'joint', text: error.message }); }
    await afterFleetOrder(root);
  }

  /** Stays open, so that several allies can be asked one after the other. */
  function inviteToJointAttack(group) {
    const root = page?.root;
    const state = root?._fleet;
    const invited = state?.groups.find((item) => String(item.groupId) === String(group))?.invitations?.length || 0;
    let remaining = (state?.rules.acsMaxInvitations ?? Infinity) - invited;
    const dialog = document.createElement('dialog');
    dialog.setAttribute('aria-labelledby', 'invite-title');
    dialog.innerHTML = `<h2 id="invite-title">${escapeHtml(t('gameplay.joint.invite_title'))}</h2><p>${escapeHtml(t(page?.root._fleet?.rules.acsPactsEnabled === false ? 'gameplay.joint.alliance_only' : 'gameplay.joint.invite_text'))}</p>
      <form method="post" novalidate><div class="field"><label for="invite-name">${escapeHtml(t('gameplay.joint.player'))}</label><input id="invite-name" name="username" maxlength="50" autocomplete="off" autocapitalize="off" spellcheck="false" autofocus required></div><p class="form-feedback" role="status"></p>
      <div class="dialog-actions"><button type="button" class="secondary" data-close>${escapeHtml(t('shell.close'))}</button><button type="submit">${escapeHtml(t('gameplay.joint.invite'))}</button></div></form>`;
    document.body.append(dialog);
    const form = $('form', dialog);
    form.addEventListener('submit', (event) => {
      event.preventDefault();
      if (remaining <= 0) return feedback(form, t('refusals.joint_invitations_used'), true);
      const username = form.elements.username.value.trim();
      if (!username) return feedback(form, t('gameplay.joint.name_missing'), true);
      withButtonLock($('[type="submit"]', form), async () => {
        try {
          await send(`/api/acs/${id(group)}/invitations`, { username });
          form.elements.username.value = '';
          remaining -= 1;
          const sent = t('gameplay.joint.invited', { name: username });
          feedback(form, remaining === 0 ? sent + ' ' + t('refusals.joint_invitations_used') : sent);
        } catch (error) { feedback(form, error.message, true); }
        if (remaining <= 0) {
          form.elements.username.disabled = true;
          $('[type="submit"]', form).hidden = true;
          $('[data-close]', dialog).focus();
        } else form.elements.username.focus();
        await afterFleetOrder(root);
      });
    });
    dialog.addEventListener('close', () => dialog.remove(), { once: true });
    openDialog(dialog);
  }

  async function declineJointAttack(group) {
    const root = page?.root;
    try {
      await send(`/api/acs/${id(group)}/decline`);
      notify({ tone: 'good', id: 'joint', text: t('gameplay.joint.declined') });
    } catch (error) { notify({ tone: 'danger', id: 'joint', text: error.message }); }
    await afterFleetOrder(root);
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
    else openPage(`/fleet?join=${id(group)}`);
  }

  document.addEventListener('click', (event) => {
    const button = event.target.closest?.('[data-together], [data-joint-invite], [data-joint-join], [data-joint-decline]');
    if (!button) return;
    const { together, jointInvite, jointJoin, jointDecline } = button.dataset;
    if (jointInvite) return inviteToJointAttack(jointInvite);
    if (jointJoin) return joinJointAttack(jointJoin);
    withButtonLock(button, () => (together ? openJointAttack(together) : declineJointAttack(jointDecline)));
  });

