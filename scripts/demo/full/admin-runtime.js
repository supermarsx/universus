  // Embedded inside the exported staff script. Only fixture reads reach the
  // shared demo transport. Nothing below is included in a production build.
  const practiceOnly = 'This action needs a live server and is unavailable in the demo.';
  const practiceUnavailable = () => notify({ text: practiceOnly, tone: 'warn' });
  const signOut = practiceUnavailable;
  const stepUp = async () => { practiceUnavailable(); return false; };
  const checkAddress = async () => true;
  const practiceNow = () => Math.floor(Date.now() / 1000);
  const practiceStart = practiceNow();
  let practiceActor = 0;
  const practiceChanges = [];
  const practiceMessages = new Map();
  const practiceDefaults = new Map();
  const practiceReplies = new Map();

  function practiceStaffShell() {
    // Keep platform controls visible without letting the demo ask for
    // credentials, uploads or an administrative address rotation.
    const unavailable = [
      '[data-sign-out]', '[data-renew]', '[data-rotate]', '[data-end]', '[data-end-others]',
      'input[type="file"]', 'input[type="password"]', '[data-act="password-recovery"]',
      '[data-act="verify-email"]', '[data-view="players"] [data-act="view"]',
      '[data-view="players"] [data-act="gift"]', '[data-view="players"] [data-act="shop-grant"]',
      '[data-view="players"] [data-act="queue-building"]', '[data-view="players"] [data-act="cancel-building"]',
      '[data-view="players"] [data-act="move"]', '[data-view="players"] [data-act="recall"]',
      '[data-view="audit"] [data-act="export"]'
    ].join(',');
    const disable = root => {
      for (const control of [root, ...root.querySelectorAll(unavailable)]) {
        if (!control.matches(unavailable)) continue;
        control.disabled = true;
        control.title = practiceOnly;
      }
    };
    disable(document.body);
    new MutationObserver(records => {
      for (const record of records) for (const node of record.addedNodes) if (node.nodeType === 1) disable(node);
    }).observe(document.body,{childList:true,subtree:true});
    const bottom = $('.admin-bottom');
    if (bottom) new ResizeObserver(() => {
      document.documentElement.style.setProperty('--admin-bottom', bottom.offsetHeight + 'px');
    }).observe(bottom);
    // Keep the installed language visible. The snapshot contains one locale.
    for (const choice of $$('[data-language]')) {
      choice.disabled = true;
      choice.title = 'Only the recorded language is available in this demo.';
    }
  }

  function practiceProfile(row, change) {
    const {action, id, fields, reason, occurredAtUnix} = change;
    if (String(row.id) !== id) return;
    if (action === 'block' || action === 'unblock') row.banned = action === 'block';
    if (action === 'leaderboard') row.leaderboardHidden = fields.hidden;
    const record = {reason,by:practiceActor,startedAtUnix:occurredAtUnix,endsAtUnix:fields.endsAtUnix,caseId:fields.caseId};
    if (action === 'warn') row.warningList?.unshift({ reason, atUnix: occurredAtUnix, by: practiceActor });
    if (action === 'block') row.bans?.unshift(record);
    if (action === 'unblock') {
      const current = row.bans?.find(item=>!item.endedAtUnix);
      if (current) Object.assign(current,{endedAtUnix:occurredAtUnix,liftReason:reason,liftedBy:practiceActor});
    }
    if (action === 'mute') row.mutes?.unshift({...record,channelId:fields.channelId});
    if (action === 'unmute' && row.mutes) row.mutes = row.mutes.filter(item=>item.channelId !== fields.channelId);
    if (action === 'dark-matter' && row.darkMatter != null) row.darkMatter = Math.max(0, Number(row.darkMatter) + fields.amount);
    if (action === 'research') (row.research ||= {})[fields.technology] = fields.level;
    const site = fields.moonId ? row.moons?.find(site=>site.id === fields.moonId)
      : row.planets?.find(site=>site.id === fields.planetId);
    if (!site) return;
    if (action === 'buildings') site[fields.building] = fields.level;
    if (action === 'resources' || action === 'units') {
      const deltas = action === 'units' ? fields.units : fields;
      const keys = action === 'units' ? Object.keys(fields.units) : ['metal','crystal','deuterium'];
      for (const key of keys) {
        if (Object.hasOwn(site,key) && Number.isFinite(deltas[key])) site[key] = Math.max(0, Number(site[key]) + deltas[key]);
      }
    }
  }

  function practiceCase(row, {action,fields,id,reason,occurredAtUnix}) {
    if (String(row.id) !== id) return;
    if (action === 'assign') row.assignedTo = fields.staffId;
    if (action === 'notes') row.notes?.push({authorId:practiceActor,note:fields.note,writtenAtUnix:occurredAtUnix});
    if (action === 'decision') Object.assign(row,{status:'closed',decision:fields.decision,
      decisionReason:reason,decidedBy:practiceActor,decidedAtUnix:occurredAtUnix});
  }

  function practiceWorld(row, {action,fields,id,occurredAtUnix,noticeId}) {
    if (String(row.id) !== id) return;
    const keys = {
      state:['state'], speed:['speed','fleetSpeedMultiplierMilli'], rename:['name'],
      description:['description'], access:['launchAt','preregistrationOpen','invitationOnly','showSelectorWhenSingle'],
      seed:['seed']
    }[action] || [];
    for (const key of keys) if (Object.hasOwn(fields,key)) row[key] = fields[key];
    if (action === 'registration') row.registrationOpen = fields.open;
    if (action === 'announcement') row.announcement = fields.text;
    if (action === 'state') row.maintenanceNotice = fields.text;
    if (action === 'publish') (row.notices ||= []).push({id:noticeId,createdAt:occurredAtUnix,
      text:fields.text,playerIds:fields.playerIds,mode:fields.mode});
    if (action === 'withdraw') row.notices = row.notices?.filter(item=>item.id !== fields.noticeId);
  }

  function practiceSetting(row, {action,fields}) {
    if (row.secret || (fields.key ? fields.key !== row.key : fields.category !== row.category)) return;
    if (!fields.universeId && row.universeId) {
      row.defaultValue = action === 'reset' ? practiceDefaults.get(row.key) : fields.value;
      if (row.inherited) row.value = row.defaultValue;
    } else if (Number(fields.universeId || 0) === Number(row.universeId || 0)) {
      row.value = action === 'reset' ? row.defaultValue : fields.value;
      row.modified = action !== 'reset';
      if (row.universeId) row.inherited = !row.modified;
    }
  }

  function practiceSave(route, options) {
    if (typeof options.body !== 'string') throw Error(practiceOnly);
    const {reason,commandId,...fields} = JSON.parse(options.body);
    if (commandId && practiceReplies.has(commandId)) return practiceReplies.get(commandId);
    const [kind,id,operation] = route.split('/');
    const action = operation || fields.change || id || 'update';
    const now = practiceNow();
    const result = {};
    let change = {kind,id,action,fields,reason,occurredAtUnix:now};
    if (/^chat\/channels\/\d+\/lines$/.test(route)) {
      const messages = practiceMessages.get(operation) || [];
      messages.push({id:now * 1000 + messages.length, name:'Demo staff', mine:true, sentAt:now, text:fields.text});
      practiceMessages.set(operation,messages);
      return result;
    } else if (/^support\/cases\/\d+$/.test(route)) {
      change = {...change,id:operation,action:'answer'};
    } else if (/^cases\/\d+\/(assign|notes|decision)$/.test(route)) {
      result.id = Number(id);
    } else if (/^universes\/\d+$/.test(route) &&
      ['state','rename','description','speed','registration','access','seed','announcement','publish','withdraw'].includes(action)) {
      if (action === 'publish') change.noticeId = now * 1000 + practiceChanges.length;
      result.id = Number(id);
    } else if (/^users\/\d+\/(warn|block|unblock|mute|unmute|leaderboard|resources|units|buildings|research|dark-matter)$/.test(route)) {
      result.userId = Number(id);
    } else if (/^bots\/\d+\/(pause|resume)$/.test(route)) {
      result.id = Number(id);
    } else if (route === 'settings' || route === 'settings/reset') {
      if (fields.key && !practiceDefaults.has(fields.key)) throw Error(practiceOnly);
      change = {...change,id:fields.key || fields.category,action:id || 'update'};
    } else throw Error(practiceOnly);
    practiceChanges.push(change);
    if (commandId) practiceReplies.set(commandId,result);
    return result;
  }

  // The server normally paginates a snapshot per shard. The demo has one
  // small recorded directory, so let the real player table consume it in pages.
  function practicePlayers(data, query) {
    const matches = (key, value) => !query.get(key) || String(value) === query.get(key);
    const contains = (key, value) => (value || '').toLowerCase().includes((query.get(key) || '').toLowerCase());
    const rows = data.players.filter(row => matches('universeId',row.universeId) &&
      matches('bot',Boolean(row.isBot)) && matches('banned',Boolean(row.banned)) &&
      matches('inactivity',row.inactivity) && contains('search',row.username) && contains('email',row.email));
    const key = query.get('sort');
    const order = query.get('direction') === 'desc' ? -1 : 1;
    const field = {score:'totalScore',registered:'registeredAtUnix',state:'banned',vacation:'onVacation',
      universe:'universeId',leaderboard:'leaderboardRank',alliance:'allianceTag',username:'username'}[key];
    for (const row of rows) {
      if (key === 'username' || key === 'alliance') row.sortKey = String(row[field] || '').toLowerCase();
      else if (key === 'inactivity') row.sortKey = ['', 'warning', 'inactive', 'long'].indexOf(row.inactivity);
      else if (key === 'leaderboard') row.sortKey = row.leaderboardHidden ? Number.MAX_SAFE_INTEGER : row[field] || Number.MAX_SAFE_INTEGER;
      else row.sortKey = Number(row[field] ?? row.id);
    }
    rows.sort((a,b) => order * (a.sortKey === b.sortKey ? a.id - b.id : a.sortKey < b.sortKey ? -1 : 1));
    data.total = rows.length;
    const offset = query.has('afterId') ? rows.findIndex(row=>matches('afterId',row.id)) + 1 : 0;
    data.players = rows.slice(offset,offset + (Number(query.get('limit')) || rows.length));
  }

  // Empty tables for optional areas that weren't visited on the fixture run.
  // Never invent a completed payment, credential, policy or moderation action.
  const practiceEmpty = {
    'settings/history':{changes:[]}, 'settings/old-secrets':{settings:[]},
    events:{events:[]}, grants:{grants:[]}, 'anticheat/trials':{trials:[]},
    'mcp/policy/versions':{versions:[]}, 'mcp/calls':{calls:[]},
    'payments/reconciliation':{differences:[],runs:[],reports:[],unavailableShards:[]},
    'sign-in-providers':{providers:[]}, permissions:{permissions:[]},
    'ads/counts':[], promotions:{matrix:{sources:[],levels:[]},cosmetics:[],sales:[],codes:[],attemptsPerHour:0}
  };

  async function staffApi(path, options = {}) {
    const [endpoint,search] = path.split('?');
    const query = new URLSearchParams(search);
    const route = endpoint.slice('/api/admin/'.length);
    if ((options.method || 'GET') !== 'GET') {
      if (!endpoint.startsWith('/api/admin/')) throw Error(practiceOnly);
      return practiceSave(route,options);
    }
    if (/^\/api\/universe\/\d+\/merge$/.test(endpoint)) return null;
    if (route === 'mcp/tokens') return {tokens:[],scopes:[],serverUrl:null};
    if (endpoint === '/api/auth/sessions') return [{
      sessionId:'demo',staffSite:true,current:true,deviceLabel:'Practice session',
      createdAtUnix:practiceStart,lastUsedAtUnix:practiceNow(),expiresAtUnix:practiceNow()+3600
    }];
    if (endpoint === '/api/auth/passkeys') return {available:false,keys:[]};
    if (endpoint === '/api/auth/second-factor') return {recoveryCodesLeft:0};
    if (/^mcp\/users\/\d+\/tokens$/.test(route)) return {tokens:[]};
    if (endpoint === '/api/admin/session') return {open:true,stepUpNeeded:false};
    const channel = /^chat\/channels\/(\d+)\/lines$/.exec(route);
    if (channel && practiceMessages.has(channel[1])) {
      const after = Number(query.get('after'));
      const sent = practiceMessages.get(channel[1]);
      const earlier = after >= sent[0].id ? [] : (await api(path,options)).lines;
      return {lines:[...earlier,...sent].filter(line=>line.id > after),hasMore:false};
    }
    // Return a fresh copy so a second read never increments balances twice.
    const fixtures = globalThis.practice?.fixtures;
    const captured = !fixtures || Object.keys(fixtures).some(key=>key.split('?')[0] === endpoint);
    if (!captured && !Object.hasOwn(practiceEmpty,route)) throw Error('This detail is unavailable in this practice snapshot.');
    const data = structuredClone(!captured && Object.hasOwn(practiceEmpty,route)
      ? practiceEmpty[route] : await api(path,options));
    if (route === 'waiting') practiceActor = data.userId;
    if (route === 'settings') {
      for (const row of data.settings) {
        if (!row.secret && (!row.universeId || !practiceDefaults.has(row.key))) practiceDefaults.set(row.key,row.defaultValue);
      }
    }
    for (const change of practiceChanges) {
      const {kind,id,action,reason,occurredAtUnix,fields} = change;
      if (kind === 'users') {
        if (route === 'users') data.players.forEach(row=>practiceProfile(row,change));
        if (route === 'users/' + id) practiceProfile(data,change);
      }
      if (kind === 'cases') {
        if (route === 'cases') data.cases.forEach(row=>practiceCase(row,change));
        if (route === 'cases/' + id) practiceCase(data,change);
        if (route === 'waiting' && action === 'decision' && data.cases) data.cases--;
      }
      if (kind === 'universes' && ['universes','places'].includes(route)) {
        data.universes?.forEach(row=>practiceWorld(row,change));
      }
      if (kind === 'settings' && route === 'settings') data.settings.forEach(row=>practiceSetting(row,change));
      if (kind === 'support' && route === 'support/cases') {
        const row = data.cases.find(item=>String(item.id) === id && item.universeId === fields.universeId);
        if (row) Object.assign(row,{status:fields.status,response:fields.response,updatedAt:occurredAtUnix});
      }
      if (kind === 'bots' && route === 'bots') {
        const row = data.bots.find(item=>String(item.id) === id);
        if (row) row.state = action === 'pause' ? 'paused' : 'active';
      }
      if (route === 'audit' && !query.has('beforeId')) {
        const entry = {id:practiceStart * 1000 + practiceChanges.indexOf(change),
          actorName:'Demo staff',source:'admin',result:'done',targetType:kind === 'users' ? 'player' : kind,
          targetId:id,action:kind + '.' + action,reason,occurredAtUnix,universeId:fields.universeId};
        if (['targetType','targetId','actorUserId','action','result'].every(key=>!query.get(key) || query.get(key) === entry[key])
          && (!query.get('fromUnix') || occurredAtUnix >= Number(query.get('fromUnix')))
          && (!query.get('untilUnix') || occurredAtUnix <= Number(query.get('untilUnix')))) data.entries.unshift(entry);
      }
    }
    if (route === 'users') practicePlayers(data,query);
    if (route === 'cases') {
      data.cases = data.cases.filter(row=>['status','assignedTo','accusedId'].every(key=>!query.get(key) || String(row[key]) === query.get(key)));
    }
    if (route === 'support/cases' && query.get('status')) data.cases = data.cases.filter(row=>row.status === query.get('status'));
    return data;
  }
