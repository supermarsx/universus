  // --- Staff and roles ---------------------------------------------------------------

  const readRoles = async () => (await staffApi('/api/admin/roles')).roles;
  const roleName = (name) => pretty(name);

  const roleRights = (role) => {
    if (!role) return '';
    if (role.permissions.includes('*')) return statusChip(t('configuration.staff.every_right'), 'warn');
    const list = role.permissions.map(name => [name, wordFor('configuration.right', name)])
      .sort((a, b) => a[1].localeCompare(b[1], language));
    return `<details><summary>${escapeHtml(t('configuration.staff.rights_count', { count: list.length }))}</summary><ul class="rights">${list.map(([name, label]) => `<li>${escapeHtml(label)}<code>${escapeHtml(name)}</code></li>`).join('')}</ul></details>`;
  };

  function filterRights(dialog) {
    const list = $('#edit-permissions .check-list', dialog);
    list.insertAdjacentHTML('beforebegin', `<div class="toolbar"><label>${escapeHtml(t('access.find'))}<input type="search" data-find-right></label><span class="field-hint" role="status" data-right-total></span></div>`);
    const search = $('[data-find-right]', dialog);
    const update = () => {
      const term = search.value.trim().toLocaleLowerCase(language);
      let shown = 0;
      for (const row of $$('.field-check', list)) {
        row.hidden = !row.textContent.toLocaleLowerCase(language).includes(term);
        if (!row.hidden) shown++;
      }
      $('[data-right-total]', dialog).textContent = t('access.count', { shown, chosen: $$('input:checked', list).length });
    };
    search.addEventListener('input', update);
    search.addEventListener('keydown', event => { if (event.key === 'Enter') event.preventDefault(); });
    list.addEventListener('change', update);
    update();
  }

  registerView('staff', (root) => tabbedView(root, t('configuration.staff.title'), [
    { name: 'grants', title: t('configuration.staff.grants'), needs: ['admin:manage'], load: showGrants },
    { name: 'roles', title: t('configuration.staff.roles'), needs: ['admin:manage'], load: showRoles },
    { name: 'providers', title: t('configuration.staff.providers'), needs: ['admin:manage'], load: showProviders }
  ]));

  function showGrants(target) {
    return loadPanel(target, async () => ({ grants: (await staffApi('/api/admin/staff')).grants, roles: await readRoles(), places: await readPlaces() }), ({ grants, roles, places: { shards, universes } }, seen, reload) => {
      const several = shards.length > 1;
      // Two servers can have the same numbers.
      const key = (grant) => `${grant.shardId ?? ''}/${grant.id}`;
      const personKey = (grant) => `${grant.shardId ?? ''}/${grant.userId}`;
      const people = [...new Map(grants.map((grant) => [personKey(grant), grant])).values()];
      const scope = (id) => {
        if (!id) return t('configuration.staff.everywhere');
        const universe = universes.find(one => one.id === id);
        return universe ? `${universe.name} (#${id})` : t('configuration.staff.universe', { id });
      };
      const place = (grant) => [scope(grant.universeId), grant.shardId].filter(Boolean).join(' · ');
      const grantRole = (grant) => !several && roles.find(role => role.name === grant.role && role.id === grant.roleId);
      target.innerHTML = section(t('configuration.staff.grants'), `<div data-code aria-live="polite"></div>${dataTable({ caption: t('configuration.staff.grants_caption'), rows: grants, empty: t('configuration.staff.no_grants'), columns: [
        { label: t('configuration.staff.person'), html: (grant) => `<span class="row-title">${escapeHtml(grant.username)}</span><span class="row-note">#${escapeHtml(grant.userId)}</span>` },
        { label: t('configuration.staff.role'), html: (grant) => `<span class="row-title">${escapeHtml(roleName(grant.role))}</span>${roleRights(grantRole(grant))}` },
        { label: t('configuration.staff.where'), html: (grant) => statusChip(place(grant), grant.universeId ? 'info' : 'warn') },
        { label: t('configuration.staff.until'), html: (grant) => grant.expired ? statusChip(t('configuration.staff.expired'), 'warn') : escapeHtml(grant.expiresAtUnix ? when(grant.expiresAtUnix) : t('configuration.staff.no_end')) },
        { label: t('configuration.staff.given'), html: (grant) => `${escapeHtml(when(grant.grantedAtUnix))}<span class="row-note">${escapeHtml(grant.reason || '')}</span>` },
        { label: t('configuration.staff.factor'), html: (grant) => grant.secondFactorApproved ? statusChip(t('configuration.staff.factor_ok'), 'good') : statusChip(t('configuration.staff.factor_missing'), 'warn') },
        { label: t('configuration.actions'), html: (grant) => actions(
          !grant.secondFactorApproved && people.includes(grant) && actButton('code', personKey(grant), t('configuration.staff.code'), grant.username),
          actButton('revoke', key(grant),t('configuration.staff.revoke'), `${roleName(grant.role)}, ${grant.username}`, 'danger')
        ) }
      ] })}`, { text: t('configuration.staff.grants_text') + ' ' + t('access.scope'), action: newButton(true, 'grant', t('configuration.staff.give')) });
      wireActions(target, {
        grant: () => changeSomething({
          title: t('configuration.staff.give'), text: t('configuration.staff.give_text'), seen, reload, isNew: true, confirm: t('configuration.staff.give'), values: {},
          fields: [
            { name: 'userId', label: t('configuration.player_number'), type: 'whole', min: 1, max: 2147483647, hint: t('configuration.staff.user_hint') },
            ...(several ? [{ name: 'shardId', label: t('configuration.universes.database'), type: 'choice', optional: true, none: t('configuration.staff.any_database'), hint: t('configuration.staff.database_hint'), options: shards.map(({ shardId }) => [shardId, shardId]) }] : []),
            { name: 'roleId', label: t('configuration.staff.role'), type: 'choice', options: roles.map((role) => [role.id, roleName(role.name)]) },
            // The widest answers, everywhere and for ever, are given and not assumed.
            { name: 'where', label: t('configuration.staff.where'), type: 'choice', options: [['one', t('configuration.staff.one_universe')], ['everywhere', t('configuration.staff.everywhere')]] },
            { name: 'universeId', label: t('configuration.staff.universe_number'), type: 'choice', options: universes.filter(one => !one.mergedInto).map(one => [one.id, scope(one.id)]), onlyIf: ['where', 'one'] },
            { name: 'length', label: t('configuration.staff.length'), type: 'choice', options: [['limited', t('configuration.staff.limited')], ['no_end', t('configuration.staff.no_end')]] },
            { name: 'expiresAtUnix', label: t('configuration.staff.until'), type: 'time', onlyIf: ['length', 'limited'] }
          ],
          wire: (dialog) => {
            const select = $('#edit-roleId', dialog);
            select.insertAdjacentHTML('afterend', '<div data-rights-preview aria-live="polite"></div>');
            const update = () => {
              const role = roles.find(one => String(one.id) === select.value);
              $('[data-rights-preview]', dialog).innerHTML = roleRights(role);
            };
            select.addEventListener('change', update);
            update();
          },
          request: ({ userId, shardId, roleId, universeId, expiresAtUnix }) => ({ path: `/api/admin/staff/${userId}/roles`, body: { roleId, universeId, expiresAtUnix }, ...(several ? { on: shardOf({ shardId }) } : {}) }),
          wrong: (error) => ({ shard_required: 'shardId',superadmin_cannot_be_limited: 'universeId', expires_at: 'expiresAtUnix', universe_id: 'universeId', role_already_held: 'roleId', permission_not_held: 'roleId', not_found: 'userId', account_disabled: 'userId', account_is_a_bot: 'userId', own_account: 'userId' }[error.code])
        }),
        revoke: (id) => {
          const grant = grants.find((one) => key(one) === id);
          return changeSomething({
            shard: shardOf(grant), title: t('configuration.staff.revoke'), text: grant.username, seen, reload, danger: true, confirm: t('configuration.staff.revoke'),
            rows: [[`${roleName(grant.role)} (${place(grant)})`, t('configuration.staff.held'), t('configuration.staff.removed')]],
            request: () => ({ path: `/api/admin/staff/${grant.userId}/roles/${grant.id}`, method: 'DELETE' })
          });
        },
        code: async (id) => {
          const person = people.find((one) => personKey(one) === id);
          const answer = await changeSomething({
            shard: shardOf(person), title: t('configuration.staff.code'), text: t('configuration.staff.code_text', { name: person.username }), confirm: t('configuration.staff.code'),
            rows: [[person.username, t('configuration.staff.factor_missing'), t('configuration.staff.code_new')]], request: () => ({ path: `/api/admin/staff/${person.userId}/activation-code` })
          }, t('configuration.staff.code_done'));
          if (!answer) return;
          $('[data-code]', target).innerHTML = `<div class="callout" role="status"><strong>${escapeHtml(t('configuration.staff.code_for', { name: person.username }))}</strong><p>${escapeHtml(t('configuration.staff.code_once'))}</p><p><code class="secret" tabindex="0">${escapeHtml(answer.code)}</code></p></div>`;
          $('.secret', target).focus();
        }
      });
    });
  }

  function showRoles(target) {
    return loadPanel(target, async () => ({ roles: await readRoles(), permissions: (await staffApi('/api/admin/permissions')).permissions }), ({ roles, permissions }, seen, reload) => {
      const right = (name) => wordFor('configuration.right', name);
      target.innerHTML = section(t('configuration.staff.roles'), dataTable({ caption: t('configuration.staff.roles_caption'), rows: roles, empty: '', columns: [
        { label: t('configuration.staff.role'), html: (role) => `<span class="row-title">${escapeHtml(roleName(role.name))}</span><span class="row-note">${escapeHtml(role.description || '')}</span>${role.isDefault ? statusChip(t('configuration.staff.default_role'), 'info') : ''}` },
        { label: t('configuration.staff.holders'), number: true, value: (role) => formatNumber(role.holders) },
        { label: t('configuration.staff.rights'), html: roleRights },
        { label: t('configuration.actions'), html: (role) => actions(
          actButton('copy', role.id, t('configuration.staff.copy'), roleName(role.name)),
          !role.isDefault && actButton('edit', role.id, t('configuration.change'), roleName(role.name)),
          !role.isDefault && actButton('delete', role.id, t('configuration.delete'), roleName(role.name), 'danger')
        ) }
      ] }), { text: t('configuration.staff.roles_text') + ' ' + t('access.roles'), action: newButton(true, 'create', t('configuration.staff.new_role')) });
      // The server refuses what the person does not hold.
      const fields = (role) => [
        { name: 'name', label: t('configuration.name'), max: 50, hint: t('configuration.staff.role_name_hint') },
        { name: 'description', label: t('configuration.description'), max: 200, optional: true },
        { name: 'permissions', label: t('configuration.staff.rights'), type: 'several', options: permissions.filter((name) => can(name) || role?.permissions.includes(name)).map((name) => [name, `${right(name)} (${name})`]), hint: t('configuration.staff.rights_hint'), check: (chosen) => chosen.length ? '' : t('configuration.staff.rights_missing') }
      ];
      const sorted = (names) => permissions.filter((name) => names.includes(name));
      const pick = (role) => ({ name: role.name, description: role.description || null, permissions: sorted(role.permissions) });
      const wrong = (error) => ({ role_name: 'name', role_name_taken: 'name', role_description: 'description', permission_not_held: 'permissions', unknown_permission: 'permissions' }[error.code]);
      const create = (values, title) => changeSomething({ title, seen, reload, isNew: true, wire: filterRights, fields: fields(null), values, request: (body) => ({ path: '/api/admin/roles', body }), wrong });
      const find = (id) => roles.find((role) => String(role.id) === id);
      wireActions(target, {
        create: () => create({ permissions: [] }, t('configuration.staff.new_role')),
        copy: (id) => create({ name: '', description: find(id).description || null, permissions: sorted(find(id).permissions).filter(can) }, `${t('configuration.staff.copy')}: ${roleName(find(id).name)}`),
        edit: (id) => changeSomething({
          title: `${t('configuration.staff.role')}: ${find(id).name}`, seen, reload, wire: filterRights, fields: fields(find(id)), values: pick(find(id)), request: (body) => ({ path: `/api/admin/roles/${id}`, method: 'PUT', body }),
          current: async () => pick((await readRoles()).find((role) => String(role.id) === id)), wrong
        }),
        delete: (id) => changeSomething({
          title: t('configuration.staff.delete_role'), seen, reload, danger: true, confirm: t('configuration.delete'),
          rows: [[find(id).name, t('configuration.staff.exists'), t('configuration.staff.removed')]], request: () => ({ path: `/api/admin/roles/${id}`, method: 'DELETE' })
        })
      });
    });
  }

  function showProviders(target) {
    const read = async () => ({ ...await staffApi('/api/admin/sign-in-providers'), roles: await readRoles() });
    return loadPanel(target, read, ({ providers, roleHours, roles }, seen, reload) => {
      const rolesText = (map) => Object.entries(map).map(([group, role]) => `${group} → ${roleName(role)}`).join('\n') || t('configuration.staff.no_mapping');
      const inForce = (one) => one.chosen ?? one.configured;
      target.innerHTML = section(t('configuration.staff.providers'), dataTable({ caption: t('configuration.staff.providers_caption'), rows: providers, empty: t('configuration.staff.no_providers'), columns: [
        { label: t('configuration.delivery.provider'), html: (one) => `<span class="row-title">${escapeHtml(one.label)}</span>${one.offered ? '' : statusChip(t('configuration.staff.not_offered'), 'warn')}` },
        { label: t('configuration.staff.mapping'), html: (one) => one.hasGroups ? `<span class="long-text lines">${escapeHtml(rolesText(inForce(one)))}</span>` : escapeHtml(t('configuration.staff.no_groups')) },
        { label: t('configuration.staff.source'), html: (one) => one.hasGroups ? statusChip(t(one.chosen ? 'configuration.staff.set_here' : 'configuration.staff.from_server'), one.chosen ? 'info' : '') : '–' },
        { label: t('configuration.actions'), html: (one) => one.hasGroups ? actions(actButton('edit', one.id, t('configuration.change'), one.label), one.chosen && actButton('reset', one.id, t('configuration.settings.use_default'), one.label)) : '–' }
      ] }), { text: t('configuration.staff.providers_text', { count: roleHours }) });
      const rows = (map) => Object.entries(map).map(([group, role]) => ({ group, role }));
      const field = { name: 'roles', label: t('configuration.staff.mapping'), type: 'table', add: t('configuration.staff.add_mapping'), showRow: ({ group, role }) => `${group} → ${roleName(role)}`, columns: [{ name: 'group', label: t('configuration.staff.group'), max: 200 }, { name: 'role', label: t('configuration.staff.role'), type: 'choice', options: roles.filter(({ name }) => name !== 'superadmin').map(({ name }) => [name, roleName(name)]) }], check: (all) => new Set(all.map(({ group }) => group)).size === all.length ? '' : t('configuration.staff.group_twice') };
      const now = async (id) => (await staffApi('/api/admin/sign-in-providers')).providers.find((one) => one.id === id);
      wireActions(target, {
        edit: (id) => {
          const provider = providers.find((one) => one.id === id);
          return changeSomething({
            title: `${t('configuration.staff.mapping')}: ${provider.label}`, text: t('configuration.staff.mapping_text'), seen, reload, fields: [field], values: { roles: rows(inForce(provider)) },
            request: (values) => ({ path: `/api/admin/sign-in-providers/${encodeURIComponent(id)}/roles`, method: 'PUT', body: { roles: Object.fromEntries(values.roles.map(({ group, role }) => [group, role])) } }),
            current: async () => ({ roles: rows(inForce(await now(id))) }), wrong: () => 'roles'
          });
        },
        reset: (id) => {
          const provider = providers.find((one) => one.id === id);
          return changeSomething({
            title: t('configuration.settings.use_default'), text: provider.label, seen, reload, rows: [[t('configuration.staff.mapping'), rolesText(provider.chosen), rolesText(provider.configured)]],
            request: () => ({ path: `/api/admin/sign-in-providers/${encodeURIComponent(id)}/roles`, method: 'PUT', body: { roles: null } }),
            current: async () => ({ [t('configuration.staff.mapping')]: rolesText(inForce(await now(id))) })
          });
        }
      });
    });
  }

  // --- How long things are kept -------------------------------------------------------------

  const RETENTION_REASONS = ['policy_change', 'legal_requirement', 'data_protection_request', 'correction'];

  registerView('retention', (root) => {
    root.innerHTML = '<div data-place></div><div data-deletion></div><div data-evidence></div><div data-holds></div><div data-payments></div>';
    const payments = $('[data-payments]', root);
    if (can('privacy:read')) {
      const place = $('[data-place]', root);
      loadPanel(place, readPlaces, ({ shards, universes }) => {
        // The periods for requests belong to a universe; the deletion, with its
        // approval and daily runs, to the server that the universe is on.
        const show = (place) => {
          showDeletion($('[data-deletion]', root), place);
          showEvidenceRetention($('[data-evidence]', root), place);
        };
        const open = universes.filter(({ mergedInto }) => !mergedInto);
        const several = shards.length > 1 && open.length > 1;
        place.innerHTML = several ? `<div class="field"><label for="retention-universe">${escapeHtml(t('configuration.shards.universe'))}</label><select id="retention-universe" aria-describedby="retention-universe-hint">${open.map(({ id, name, shardId }) => `<option value="${id}">${escapeHtml(`${name} (${shardId})`)}</option>`).join('')}</select><p class="field-hint" id="retention-universe-hint">${escapeHtml(t('configuration.retention.per_database'))}</p></div>` : '';
        $('select', place)?.addEventListener('change', (event) => show(universeOf({ universeId: event.target.value })));
        show(shards.length > 1 ? universeOf({ universeId: open[0]?.id }) : {});
        showHolds($('[data-holds]', root), shards.length > 1 ? universes : []);
      });
    }
    if (can('payments:read')) {
      loadPanel(payments, readShop, (found, seen, reload) => {
        const months = found.settings.financialRetentionMonths;
        payments.innerHTML = section(t('configuration.retention.payments'), `${facts([[t('configuration.retention.kept'), escapeHtml(months ? t('configuration.months', { count: months }) : t('configuration.retention.not_set'))]])}${can('payments:retention') ? `<div class="button-row"><button type="button" class="secondary" data-act="edit">${escapeHtml(t('configuration.change'))}</button></div>` : ''}`, { text: t('configuration.payments.retention_hint') });
        wireActions(payments, { edit: () => editSeller(found, seen, reload, ['financialRetentionMonths']) });
      });
    }
    finish(root);
  });

  /** The daily deletion: its approval, the period of every category, what it did. */
  function showDeletion(target, shard) {
    // Counting can last some seconds, so it is asked for.
    let count = false;
    const readPeriods = () => staffApi(`/api/admin/privacy/retention/categories${count ? '?count=true' : ''}`, { headers: shard });
    const nameOf = (code) => wordFor('configuration.retention.category', code);
    const total = (counts) => Object.values(counts).reduce((sum, one) => sum + one, 0);
    const records = (number) => t('configuration.retention.records', { count: number });
    const byCategory = (counts) => Object.entries(counts).filter(([, number]) => number).map(([code, number]) => `${nameOf(code)}: ${formatNumber(number)}`).join('\n');
    return loadPanel(target, readPeriods, ({ categories, approval, runs, minimumMonths, maximumMonths, defaultMonths }, seen, reload) => {
      const allowed = can('privacy:retention');
      const kept = (one) => one.months ? t('configuration.months', { count: one.months })
        : t(one.category === 'financial' ? 'configuration.retention.never' : 'configuration.retention.elsewhere');
      const due = Object.fromEntries(categories.map((one) => [one.category, one.due]));
      const state = approval
        ? `<p>${statusChip(t('configuration.retention.approved'), 'good')} ${escapeHtml(t('configuration.retention.approved_when', { time: when(approval.approvedAtUnix), who: approval.approvedBy ? `#${approval.approvedBy}` : '–' }))}</p><p class="long-text">${escapeHtml(approval.reason)}</p>`
        : `<div class="callout"><strong>${escapeHtml(t('configuration.retention.waiting'))}</strong><p>${escapeHtml(t(count ? 'configuration.retention.waiting_counted' : 'configuration.retention.waiting_text'))}</p></div>`;
      target.innerHTML = `${section(t('configuration.retention.deletion'), `${state}
        <div class="button-row"><button type="button" class="secondary" data-act="count">${escapeHtml(t('configuration.retention.count'))}</button>${!approval && allowed && count ? `<button type="button" class="danger" data-act="approve">${escapeHtml(t('configuration.retention.approve'))}</button>` : ''}</div>
        ${count ? `<p role="status">${escapeHtml(t('configuration.retention.counted', { due: records(total(due)), held: records(categories.reduce((sum, one) => sum + one.held, 0)) }))}</p>` : ''}
        ${dataTable({ caption: t('configuration.retention.categories'), rows: categories, empty: '', columns: [
          { label: t('configuration.retention.category'), html: (one) => `<span class="row-title">${escapeHtml(nameOf(one.category))}</span><span class="row-note">${escapeHtml(wordFor('configuration.retention.contains', one.category))}</span>` },
          { label: t('configuration.retention.kept'), html: (one) => `${escapeHtml(kept(one))}${one.reason ? `<span class="row-note long-text">${escapeHtml(one.reason)}</span>` : ''}` },
          ...(count ? [
            { label: t('configuration.retention.due'), number: true, value: (one) => formatNumber(one.due) },
            { label: t('configuration.retention.held'), number: true, value: (one) => formatNumber(one.held) }
          ] : []),
          { label: t('configuration.actions'), html: (one) => one.changeable
            ? allowed ? actButton('change', one.category, t('configuration.change'), nameOf(one.category)) : '–'
            : `<span class="row-note">${escapeHtml(wordFor('configuration.retention.set_in', one.setting))}</span>` }
        ] })}`, { text: t('configuration.retention.deletion_text') })}
        ${approval ? section(t('configuration.retention.runs'), dataTable({ caption: t('configuration.retention.runs_caption'), rows: runs, empty: t('configuration.retention.no_runs'), columns: [
          { label: t('configuration.retention.day'), value: (run) => showDay(run.day) },
          { label: t('configuration.retention.finished'), value: (run) => run.finishedAtUnix ? when(run.finishedAtUnix) : t('configuration.retention.running') },
          { label: t('configuration.retention.removed'), html: (run) => `<span class="lines">${escapeHtml(byCategory(run.removed) || t('configuration.none'))}</span>` },
          { label: t('configuration.retention.failed'), html: (run) => run.failedTables.length ? `${statusChip(formatNumber(run.failedTables.length), 'danger')}<span class="row-note long-text">${escapeHtml(run.failedTables.join(', '))}</span>` : '–' }
        ] })) : ''}`;
      wireActions(target, {
        count: () => { count = true; return reload(); },
        approve: () => changeSomething({
          shard, title: t('configuration.retention.approve'), text: t('configuration.retention.approve_text'), confirm: t('configuration.retention.approve'), danger: true, seen, reload,
          rows: [
            [t('configuration.retention.deletion'), t('configuration.retention.waits'), t('configuration.retention.every_day')],
            ...categories.filter((one) => one.due).map((one) => [nameOf(one.category), records(one.due), t('configuration.retention.gone')])
          ],
          request: () => ({ path: '/api/admin/privacy/retention/approval' })
        }),
        change: (code) => {
          const one = categories.find(({ category }) => category === code);
          return changeSomething({
            shard, title: nameOf(code), text: t('configuration.retention.counts_from', { event: wordFor('configuration.retention.from', code) }), seen, reload, values: { months: one.months },
            fields: [{ name: 'months', label: t('configuration.retention.months'), type: 'whole', min: minimumMonths, max: maximumMonths, hint: t('configuration.retention.months_hint', { usual: defaultMonths }) }],
            reasonLength: ({ months }) => months > defaultMonths ? 20 : 3,
            request: ({ months }) => ({ path: `/api/admin/privacy/retention/categories/${code}`, method: 'PUT', body: { months } }),
            current: async () => ({ months: (await readPeriods()).categories.find(({ category }) => category === code).months })
          });
        }
      });
    });
  }

  /** Accounts of which nothing may be deleted. */
  function showHolds(target, universes) {
    return loadPanel(target, () => staffApi('/api/admin/privacy/holds'), ({ holds }, seen, reload) => {
      const allowed = can('privacy:manage');
      const dayFrom = (days) => new Date(Date.now() + days * 86_400_000).toISOString().slice(0, 10);
      const reviewField = { name: 'reviewOn', label: t('configuration.holds.review_on'), type: 'day', min: dayFrom(1), max: dayFrom(366), hint: t('configuration.holds.review_hint') };
      const key = (hold) => `${hold.shardId ?? ''}/${hold.source}-${hold.id}`;
      const find = (id) => holds.find((hold) => key(hold) === id);
      const wrong = (error) => ({ reviewOn: 'reviewOn', not_found: 'userId', own_account: 'userId', already_held: 'userId', erased: 'userId' }[error.code] || error.code);
      target.innerHTML = section(t('configuration.holds.title'), dataTable({ caption: t('configuration.holds.caption'), rows: holds, empty: t('configuration.holds.none'), columns: [
        { label: t('configuration.staff.person'), html: (hold) => `<span class="row-title">${escapeHtml(hold.username)}</span><span class="row-note">#${escapeHtml(hold.userId)}</span>` },
        { label: t('admin.field.reason'), html: (hold) => `<span class="long-text">${escapeHtml(hold.source === 'request' ? wordFor('configuration.holds.code', hold.reason || '') : hold.reason)}</span>` },
        { label: t('configuration.holds.review_on'), html: (hold) => `${escapeHtml(hold.reviewOn ? showDay(hold.reviewOn) : '–')}${hold.reviewDue ? ` ${statusChip(t('configuration.holds.due'), 'warn')}` : ''}` },
        { label: t('configuration.holds.placed'), html: (hold) => `${escapeHtml(hold.placedAtUnix ? when(hold.placedAtUnix) : '–')}<span class="row-note">${hold.placedBy ? `#${escapeHtml(hold.placedBy)}` : ''}</span>` },
        { label: t('configuration.actions'), html: (hold) => allowed ? actions(
          actButton('review', key(hold), t('configuration.holds.review'), hold.username),
          hold.source === 'account' && actButton('release', key(hold), t('configuration.holds.release'), hold.username, 'danger')
        ) + (hold.source === 'request' ? `<span class="row-note">${escapeHtml(t('configuration.holds.on_request', { id: hold.id }))}</span>` : '') : '–' }
      ] }), { text: t('configuration.holds.text'), action: newButton(allowed, 'place', t('configuration.holds.place')) });
      wireActions(target, {
        place: () => changeSomething({
          title: t('configuration.holds.place'), text: t('configuration.holds.text'), seen, reload, isNew: true, confirm: t('configuration.holds.place'), values: {}, reasonLength: () => 10, wrong,
          fields: [
            ...(universes.length ? [{ name: 'universeId', label: t('configuration.shards.universe'), type: 'choice', options: universes.filter(({ mergedInto }) => !mergedInto).map(({ id, name }) => [id, name]) }] : []),
            { name: 'userId', label: t('configuration.player_number'), type: 'whole', min: 1, max: 2147483647, hint: t('configuration.staff.user_hint') }, reviewField
          ],
          request: ({ universeId, ...body }) => ({ path: '/api/admin/privacy/holds', body, ...(universes.length ? { on: universeOf({ universeId }) } : {}) })
        }),
        review: (id) => {
          const hold = find(id);
          return changeSomething({
            shard: universeOf(hold), title: `${t('configuration.holds.review')}: ${hold.username}`, text: t('configuration.holds.review_text'), seen, reload, reasonLength: () => 10, wrong,
            values: { reviewOn: hold.reviewOn }, fields: [reviewField],
            request: ({ reviewOn }) => ({ path: `/api/admin/privacy/holds/${hold.id}/review`, body: { source: hold.source, reviewOn } })
          });
        },
        release: (id) => {
          const hold = find(id);
          return changeSomething({
            shard: universeOf(hold), title: t('configuration.holds.release'), text: t('configuration.holds.release_text'), confirm: t('configuration.holds.release'), danger: true, seen, reload, reasonLength: () => 10,
            rows: [[`${hold.username} (#${hold.userId})`, t('configuration.holds.held'), t('configuration.holds.free')]],
            request: () => ({ path: `/api/admin/privacy/holds/${hold.id}/release` })
          });
        }
      });
    });
  }

  function showEvidenceRetention(target, shard) {
    const read = () => staffApi('/api/admin/privacy/retention/settings', { headers: shard });
    return loadPanel(target, read, (settings, seen, reload) => {
      const allowed = can('privacy:retention');
      const reasonCodes = RETENTION_REASONS.map((code) => [code, t(`configuration.retention.reason.${code}`)]);
      target.innerHTML = section(t('configuration.retention.evidence'), `${facts([
        [t('configuration.retention.answer'), escapeHtml(t('configuration.months', { count: settings.requestDueMonths }))],
        [t('configuration.retention.kept'), escapeHtml(t('configuration.months', { count: settings.evidenceRetentionMonths }))],
        [t('configuration.retention.changed'), escapeHtml(when(settings.changedAtUnix))]
      ])}${allowed ? `<div class="button-row"><button type="button" class="secondary" data-act="edit">${escapeHtml(t('configuration.change'))}</button><button type="button" class="danger" data-act="run">${escapeHtml(t('configuration.retention.run'))}</button></div>` : ''}`, { text: t('configuration.retention.evidence_text') });
      wireActions(target, {
        edit: () => changeSomething({
          shard, title: t('configuration.retention.evidence'), text: t('configuration.retention.evidence_text'), seen, reload, reasonCodes, values: { requestDueMonths: settings.requestDueMonths, evidenceRetentionMonths: settings.evidenceRetentionMonths },
          fields: [{ name: 'requestDueMonths', label: t('configuration.retention.answer_months'), type: 'whole', min: 1, max: 3, hint: t('configuration.retention.answer_hint') },{ name: 'evidenceRetentionMonths', label: t('configuration.retention.months'), type: 'whole', min: 1, max: 6 }],
          request: (body) => ({ path: '/api/admin/privacy/retention/settings', method: 'PUT', body }), current: read
        }),
        run: async () => {
          const values = await askFields({
            title: t('configuration.retention.run'), text: t('configuration.retention.run_text'), confirm: t('configuration.retention.run'), values: {},
            fields: [{ name: 'outboxRetentionDays', label: t('configuration.retention.outbox'), type: 'whole', min: 1, max: 3650, hint: t('configuration.retention.outbox_hint') }]
          });
          if (!values) return;
          try {
            const done = await staffApi('/api/admin/privacy/retention/run', { method: 'POST', headers: shard, body: jsonBody(values) });
            notify({ tone: 'good', text: t('configuration.retention.done', { files: done.artifactsPurged, requests: done.requestPayloadsRedacted, messages: done.outboxRowsDeleted }) });
          } catch (error) { notify({ tone: 'danger', text: error.message }); }
        }
      });
    });
  }
