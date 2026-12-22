  // --- Staff and roles ---------------------------------------------------------------

  const readRoles = async () => (await staffApi('/api/admin/roles')).roles;
  const roleName = (name) => pretty(name);

  registerView('staff', (root) => tabbedView(root, t('configuration.staff.title'), [
    { name: 'grants', title: t('configuration.staff.grants'), needs: ['admin:manage'], load: showGrants },
    { name: 'roles', title: t('configuration.staff.roles'), needs: ['admin:manage'], load: showRoles },
    { name: 'providers', title: t('configuration.staff.providers'), needs: ['admin:manage'], load: showProviders }
  ]));

  function showGrants(target) {
    return loadPanel(target, async () => ({ grants: (await staffApi('/api/admin/staff')).grants, roles: await readRoles() }), ({ grants, roles }, seen, reload) => {
      const people = [...new Map(grants.map((grant) => [grant.userId, grant])).values()];
      const place = (grant) => grant.universeId ? t('configuration.staff.universe', { id: grant.universeId }) : t('configuration.staff.everywhere');
      target.innerHTML = section(t('configuration.staff.grants'), `<div data-code aria-live="polite"></div>${dataTable({ caption: t('configuration.staff.grants_caption'), rows: grants, empty: t('configuration.staff.no_grants'), columns: [
        { label: t('configuration.staff.person'), html: (grant) => `<span class="row-title">${escapeHtml(grant.username)}</span><span class="row-note">#${escapeHtml(grant.userId)}</span>` },
        { label: t('configuration.staff.role'), value: (grant) => roleName(grant.role) },
        { label: t('configuration.staff.where'), value: place },
        { label: t('configuration.staff.until'), html: (grant) => grant.expired ? statusChip(t('configuration.staff.expired'), 'warn') : escapeHtml(grant.expiresAtUnix ? when(grant.expiresAtUnix) : t('configuration.staff.no_end')) },
        { label: t('configuration.staff.given'), html: (grant) => `${escapeHtml(when(grant.grantedAtUnix))}<span class="row-note">${escapeHtml(grant.reason || '')}</span>` },
        { label: t('configuration.staff.factor'), html: (grant) => grant.secondFactorApproved ? statusChip(t('configuration.staff.factor_ok'), 'good') : statusChip(t('configuration.staff.factor_missing'), 'warn') },
        { label: t('configuration.actions'), html: (grant) => actions(
          !grant.secondFactorApproved && people.includes(grant) && actButton('code', grant.userId, t('configuration.staff.code'), grant.username),
          actButton('revoke', grant.id, t('configuration.staff.revoke'), `${roleName(grant.role)}, ${grant.username}`, 'danger')
        ) }
      ] })}`, { text: t('configuration.staff.grants_text'), action: newButton(true, 'grant', t('configuration.staff.give')) });
      wireActions(target, {
        grant: () => changeSomething({
          title: t('configuration.staff.give'), text: t('configuration.staff.give_text'), seen, reload, isNew: true, confirm: t('configuration.staff.give'), values: {},
          fields: [
            { name: 'userId', label: t('configuration.player_number'), type: 'whole', min: 1, max: 2147483647, hint: t('configuration.staff.user_hint') },
            { name: 'roleId', label: t('configuration.staff.role'), type: 'choice', options: roles.map((role) => [role.id, roleName(role.name)]) },
            // The widest answers, everywhere and for ever, are given and not assumed.
            { name: 'where', label: t('configuration.staff.where'), type: 'choice', options: [['one', t('configuration.staff.one_universe')], ['everywhere', t('configuration.staff.everywhere')]] },
            { name: 'universeId', label: t('configuration.staff.universe_number'), type: 'whole', min: 1, onlyIf: ['where', 'one'] },
            { name: 'length', label: t('configuration.staff.length'), type: 'choice', options: [['limited', t('configuration.staff.limited')], ['no_end', t('configuration.staff.no_end')]] },
            { name: 'expiresAtUnix', label: t('configuration.staff.until'), type: 'time', onlyIf: ['length', 'limited'] }
          ],
          request: ({ userId, roleId, universeId, expiresAtUnix }) => ({ path: `/api/admin/staff/${userId}/roles`, body: { roleId, universeId, expiresAtUnix } }),
          wrong: (error) => ({ superadmin_cannot_be_limited: 'universeId', expires_at: 'expiresAtUnix', universe_id: 'universeId', role_already_held: 'roleId', permission_not_held: 'roleId', not_found: 'userId', account_disabled: 'userId', account_is_a_bot: 'userId', own_account: 'userId' }[error.code])
        }),
        revoke: (id) => {
          const grant = grants.find((one) => String(one.id) === id);
          return changeSomething({
            title: t('configuration.staff.revoke'), text: grant.username, seen, reload, danger: true, confirm: t('configuration.staff.revoke'),
            rows: [[`${roleName(grant.role)} (${place(grant)})`, t('configuration.staff.held'), t('configuration.staff.removed')]],
            request: () => ({ path: `/api/admin/staff/${grant.userId}/roles/${grant.id}`, method: 'DELETE' })
          });
        },
        code: async (id) => {
          const person = people.find((one) => String(one.userId) === id);
          const answer = await changeSomething({
            title: t('configuration.staff.code'), text: t('configuration.staff.code_text', { name: person.username }), confirm: t('configuration.staff.code'),
            rows: [[person.username, t('configuration.staff.factor_missing'), t('configuration.staff.code_new')]], request: () => ({ path: `/api/admin/staff/${id}/activation-code` })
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
        { label: t('configuration.staff.rights'), html: (role) => `<details><summary>${escapeHtml(role.permissions.includes('*') ? t('configuration.staff.every_right') : t('configuration.staff.rights_count', { count: role.permissions.length }))}</summary><ul class="rights">${role.permissions.map((name) => `<li>${escapeHtml(right(name))}<code>${escapeHtml(name)}</code></li>`).join('')}</ul></details>` },
        { label: t('configuration.actions'), html: (role) => actions(
          actButton('copy', role.id, t('configuration.staff.copy'), roleName(role.name)),
          !role.isDefault && actButton('edit', role.id, t('configuration.change'), roleName(role.name)),
          !role.isDefault && actButton('delete', role.id, t('configuration.delete'), roleName(role.name), 'danger')
        ) }
      ] }), { text: t('configuration.staff.roles_text'), action: newButton(true, 'create', t('configuration.staff.new_role')) });
      // The server refuses what the person does not hold.
      const fields = (role) => [
        { name: 'name', label: t('configuration.name'), max: 50, hint: t('configuration.staff.role_name_hint') },
        { name: 'description', label: t('configuration.description'), max: 200, optional: true },
        { name: 'permissions', label: t('configuration.staff.rights'), type: 'several', options: permissions.filter((name) => can(name) || role?.permissions.includes(name)).map((name) => [name, `${right(name)} (${name})`]), hint: t('configuration.staff.rights_hint'), check: (chosen) => chosen.length ? '' : t('configuration.staff.rights_missing') }
      ];
      const sorted = (names) => permissions.filter((name) => names.includes(name));
      const pick = (role) => ({ name: role.name, description: role.description || null, permissions: sorted(role.permissions) });
      const wrong = (error) => ({ role_name: 'name', role_name_taken: 'name', role_description: 'description', permission_not_held: 'permissions', unknown_permission: 'permissions' }[error.code]);
      const create = (values, title) => changeSomething({ title, seen, reload, isNew: true, fields: fields(null), values, request: (body) => ({ path: '/api/admin/roles', body }), wrong });
      const find = (id) => roles.find((role) => String(role.id) === id);
      wireActions(target, {
        create: () => create({ permissions: [] }, t('configuration.staff.new_role')),
        copy: (id) => create({ name: '', description: find(id).description || null, permissions: sorted(find(id).permissions).filter(can) }, `${t('configuration.staff.copy')}: ${roleName(find(id).name)}`),
        edit: (id) => changeSomething({
          title: `${t('configuration.staff.role')}: ${find(id).name}`, seen, reload, fields: fields(find(id)), values: pick(find(id)), request: (body) => ({ path: `/api/admin/roles/${id}`, method: 'PUT', body }),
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
    root.innerHTML = '<div data-evidence></div><div data-payments></div>';
    const evidence = $('[data-evidence]', root);
    const payments = $('[data-payments]', root);
    if (can('privacy:read')) showEvidenceRetention(evidence);
    if (can('payments:read')) {
      loadPanel(payments, readShop, (found, seen, reload) => {
        const months = found.settings.financialRetentionMonths;
        payments.innerHTML = section(t('configuration.retention.payments'), `${facts([[t('configuration.retention.kept'), escapeHtml(months ? t('configuration.months', { count: months }) : t('configuration.retention.not_set'))]])}${can('payments:retention') ? `<div class="button-row"><button type="button" class="secondary" data-act="edit">${escapeHtml(t('configuration.change'))}</button></div>` : ''}`, { text: t('configuration.payments.retention_hint') });
        wireActions(payments, { edit: () => editSeller(found, seen, reload, ['financialRetentionMonths']) });
      });
    }
    finish(root);
  });

  function showEvidenceRetention(target) {
    const read = () => staffApi('/api/admin/privacy/retention/settings');
    return loadPanel(target, read, (settings, seen, reload) => {
      const allowed = can('privacy:retention');
      const reasonCodes = RETENTION_REASONS.map((code) => [code, t(`configuration.retention.reason.${code}`)]);
      target.innerHTML = section(t('configuration.retention.evidence'), `${facts([
        [t('configuration.retention.kept'), escapeHtml(t('configuration.months', { count: settings.evidenceRetentionMonths }))],
        [t('configuration.retention.changed'), escapeHtml(when(settings.changedAtUnix))]
      ])}${allowed ? `<div class="button-row"><button type="button" class="secondary" data-act="edit">${escapeHtml(t('configuration.change'))}</button><button type="button" class="danger" data-act="run">${escapeHtml(t('configuration.retention.run'))}</button></div>` : ''}`, { text: t('configuration.retention.evidence_text') });
      wireActions(target, {
        edit: () => changeSomething({
          title: t('configuration.retention.evidence'), text: t('configuration.retention.evidence_text'), seen, reload, reasonCodes, values: { evidenceRetentionMonths: settings.evidenceRetentionMonths },
          fields: [{ name: 'evidenceRetentionMonths', label: t('configuration.retention.months'), type: 'whole', min: 1, max: 6 }],
          request: (body) => ({ path: '/api/admin/privacy/retention/settings', method: 'PUT', body }), current: read
        }),
        run: async () => {
          const values = await askFields({
            title: t('configuration.retention.run'), text: t('configuration.retention.run_text'), confirm: t('configuration.retention.run'), values: {},
            fields: [{ name: 'outboxRetentionDays', label: t('configuration.retention.outbox'), type: 'whole', min: 1, max: 3650, hint: t('configuration.retention.outbox_hint') }]
          });
          if (!values) return;
          try {
            const done = await staffApi('/api/admin/privacy/retention/run', { method: 'POST', body: jsonBody(values) });
            notify({ tone: 'good', text: t('configuration.retention.done', { files: done.artifactsPurged, requests: done.requestPayloadsRedacted, messages: done.outboxRowsDeleted }) });
          } catch (error) { notify({ tone: 'danger', text: error.message }); }
        }
      });
    });
  }
