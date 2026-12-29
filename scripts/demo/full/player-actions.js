// In-memory only. All prices, prerequisites and balances come from this tour's
// fictional fixtures. Keep the captured GET objects in sync with command results.
(() => {
  const keys = ['metal','crystal','deuterium'];
  const queues = new Map(), commands = new Map();
  const exhausted = new WeakMap();
  let nextId = 9000000;
  const ok = data => ({data});
  const refuse = (message,code='practice_unavailable') => ({error:{code,message}});
  const shortage = () => refuse('Not enough resources on the paying planet.','insufficient_resources');
  const same = (a,b) => String(a) === String(b);
  const findPlanet = (get,id) => get('/api/planets')?.find(row=>same(row.id,id));
  const planetPath = p => '/api/planets/'+p.id;
  const builds = (get,p) => get(planetPath(p)+'/build-queue');
  const yard = (get,p) => get('/api/shipyard/'+p.id+'/queue');
  const cost = (source,count=1) => Object.fromEntries(keys.map(k=>[k,(source[k]??0)*count]));
  const valid = value => Number.isSafeInteger(value) && value>=0;
  const enough = (planet,price) => keys.every(k=>valid(price[k]) && planet[k]>=price[k]);
  const camel = id => id.replace(/_([a-z])/g,(_,letter)=>letter.toUpperCase());
  const entry = (rows,level) => rows?.find(row=>row.level===level);
  const bags = {ship:'ships',defence:'defences',missile:'missiles'};
  // Compress only the practice clock. Preserve ordering, delivery fractions
  // and a long enough window to inspect or recall even the shortest orders.
  const seconds = duration => Math.min(30,8+Math.floor(Math.log2(Math.max(1,duration))));
  const left = ms => Math.max(0,Math.ceil(ms/1000));

  function pay(get,p,price,sign=-1) {
    const projections = new Set([p.resources?.forecast?.stock,get(planetPath(p)+'/resources')?.forecast?.stock]);
    for(const k of keys) {
      p[k]+=sign*price[k];
      for(const stock of projections) if(stock && stock!==p) stock[k]=p[k];
    }
  }

  function updateTree(get,p,key,level,research) {
    const trees = new Set([get('/api/research/tech-tree')]);
    for(const planet of research?get('/api/planets'):[p]) trees.add(get('/api/research/tech-tree?planetId='+planet.id));
    for(const tree of trees) {
      if(!tree || (!research && !same(tree.planetId,p.id))) continue;
      for(const node of tree.nodes) {
        if(camel(node.id)===key) node.level=level;
        for(const need of node.requirements) if(camel(need.id)===key) {
          need.currentLevel=level;
          need.met=level>=need.level;
        }
      }
    }
  }

  function quoteLevel(quote,level,row) {
    Object.assign(quote,cost(row.cost),{nextLevel:level,timeSeconds:row.seconds,energyRequired:row.cost.energy||0});
  }

  function refreshCatalog(get,p) {
    const queue=builds(get,p)||[];
    const lab = (get('/api/research/queue')||[]).some(row=>same(row.planetId,p.id));
    const ships=!!yard(get,p)?.length;
    for(const item of get(planetPath(p)+'/buildings')||[]) {
      const key=camel(item.buildingType);
      item.upgradeBusy=(key==='researchLab' && lab)||(key==='shipyard' && ships);
      item.demolitionBusy=!!queue.length || lab || ships;
      const count=queue.filter(row=>row.buildingType===item.buildingType).length;
      item.nextLevel=item.currentLevel+1+count;
      const row=entry(item.levels,item.nextLevel);
      if(row && exhausted.has(item)) {
        // Cancelling a waiting order can bring a captured level back into range.
        item.quote=exhausted.get(item);
        item.available=true;
        delete item.unavailableReason;
        exhausted.delete(item);
      }
      if(!item.quote) continue;
      item.quote.currentLevel=item.currentLevel;
      if(row) quoteLevel(item.quote,item.nextLevel,row);
      else if(item.quote.nextLevel!==item.nextLevel) {
        exhausted.set(item,item.quote);
        delete item.quote;
        item.available=false;
        item.unavailableReason='End of the practice level table.';
      }
    }
  }

  function completeLevel(job) {
    const {get,p,item,row}=job;
    const target=row.levelTarget;
    if(row.techId) {
      const tech=get('/api/research').find(t=>t.techId===row.techId);
      tech.level=target;
      updateTree(get,p,camel(row.techId),target,true);
      const next=entry(item.levels,target+1);
      if(next) quoteLevel(item,target+1,next);
      else Object.assign(item,{code:'practice_limit',error:'End of the practice level table.'});
      return;
    }
    const key=camel(row.buildingType);
    const before=entry(item.levels,item.currentLevel)?.effects || {};
    const after=entry(item.levels,target)?.effects || {};
    p.fieldsUsed+=target-item.currentLevel;
    p.buildings[key]=item.currentLevel=target;
    updateTree(get,p,key,target,false);
    if(after.fields!=null) p.fieldsMax=after.fields;
    for(const projection of new Set([p.resources,get(planetPath(p)+'/resources')])) {
      if(!projection) continue;
      const storage={metalStorage:'metal',crystalStorage:'crystal',deuteriumTank:'deuterium'}[key];
      if(storage && after.storage!=null) projection.storageCap[storage]=after.storage;
      for(const name of keys) {
        const rate=name+'PerHour';
        if(after[rate]==null) continue;
        const delta=after[rate]-(before[rate]||0);
        const perHour=projection.forecast?.perHour;
        if(perHour) perHour[name]+=delta;
        projection.productionPerHour[name]=Math.floor(perHour?.[name]??(projection.productionPerHour[name]+delta));
      }
    }
    for(const energy of new Set([p.resources?.energy,get(planetPath(p)+'/resources')?.energy,get(planetPath(p)+'/energy')])) {
      if(!energy) continue;
      const demand=(after.energyDemand||0)-(before.energyDemand||0);
      const supply=(after.energySupply||0)-(before.energySupply||0);
      if(energy.demand!=null) energy.demand+=demand;
      if(energy.supply!=null) energy.supply+=supply;
      if(energy.net!=null) energy.net+=supply-demand;
    }
  }

  function activate(job,at) {
    job.start=at;
    job.due=at+job.ms;
    job.row.status='queued';
  }

  function progress(list,now) {
    let end=now;
    for(const job of list) {
      const row=job.row;
      end=job.due??end+job.ms;
      if(row.shipType) row.completesInSeconds=left(end-now);
      else {
        row.finishesInSeconds=left(end-now);
        if(row.buildingType && job.paid) row.resourceEstimate={
          status:'active',paid:true,startsInSeconds:0,finishesInSeconds:row.finishesInSeconds,
          before:null,after:null,completion:cost(job.p),cost:job.price,shortfall:null
        };
      }
    }
  }

  function settle(queue,now) {
    const list=queues.get(queue);
    if(!list) return;
    let at=now;
    while(list.length) {
      const job=list[0], {p,row,get}=job;
      if(!job.due) {
        // Waiting construction is paid when its turn arrives. An unpaid level
        // also invalidates the dependent levels of that same building.
        if(!job.paid) {
          if(!enough(p,job.price)) {
            for(let i=list.length-1;i>=0;i--) if(list[i].row.buildingType===row.buildingType) {
              list.splice(i,1);queue.splice(i,1);
            }
            refreshCatalog(get,p);
            continue;
          }
          pay(get,p,job.price);job.paid=true;
        }
        activate(job,at);
      }
      if(row.shipType) {
        const done=Math.floor(row.count*Math.min(1,Math.max(0,(now-job.start)/job.ms)));
        const bag=p[bags[job.item.class]], key=camel(row.shipType);
        if(done>row.delivered) {
          bag[key]=(bag[key]||0)+done-row.delivered;
          row.delivered=done;
        }
      }
      if(job.due>now) break;
      if(!row.shipType) completeLevel(job);
      at=job.due;
      list.shift();queue.shift();
      refreshCatalog(get,p);
    }
    if(!list.length) queues.delete(queue);
    else progress(list,now);
  }
  window.practiceSettle = () => {
    const now=Date.now();
    for(const queue of queues.keys()) settle(queue,now);
  };

  function append(queue,job) {
    const list=queues.get(queue)||[];
    queues.set(queue,list);
    list.push(job);queue.push(job.row);
    settle(queue,Date.now());
    refreshCatalog(job.get,job.p);
  }
  function cancel(path,id) {
    for(const [queue,list] of queues) {
      const i=list.findIndex(({row,base})=>base===path && same(row.queueId??row.orderId,id));
      if(i<0) continue;
      const {get,p,row,item,price,paid}=list[i];
      const refund=row.shipType?cost(item,row.count-row.delivered):paid?price:cost({});
      pay(get,p,refund,1);
      for(let j=list.length-1;j>=i;j--) {
        if(j!==i && (!row.buildingType||row.buildingType!==list[j].row.buildingType)) continue;
        list.splice(j,1);queue.splice(j,1);
      }
      settle(queue,Date.now());
      refreshCatalog(get,p);
      return ok({orderId:id,planetId:p.id,cancelled:true,refundedMetal:refund.metal,
        refundedCrystal:refund.crystal,refundedDeuterium:refund.deuterium,
        ...(row.shipType?{delivered:row.delivered}:{})});
    }
    return refuse('That order has already finished.','order_not_found');
  }

  function levelOrder(get,body,id) {
    const research=id==null;
    const type=research?body.technologyType:body.buildingType;
    const item=research?get('/api/research/costs')?.find(c=>c.techId===type):
      get('/api/planets/'+id+'/buildings')?.find(c=>c.buildingType===type);
    const quote=research?item:item?.quote;
    if(!quote || quote.code || item.available===false || item.upgradeBusy) return refuse('This upgrade is not available.');
    const p=findPlanet(get,research?quote.planetId:id);
    if(!p) return refuse('Select a planet with a laboratory.');
    if(p.resources?.onVacation) return refuse('Construction is paused during vacation.');
    const base=research?'/api/research/queue':planetPath(p)+'/build-queue';
    const queue=get(base);
    if(!Array.isArray(queue)||(queue.length&&!queues.has(queue))) return refuse('The queue is busy.');
    if(research) {
      if(queue.length || !get('/api/research')?.some(tech=>tech.techId===type)) return refuse('Research is already under way.');
      if(builds(get,p)?.some(order=>camel(order.buildingType)==='researchLab')) return refuse('The laboratory is being upgraded.');
    } else {
      if(item.queueLimit>0 && queue.length>=item.queueLimit) return refuse('The building queue is full.');
      if(p.fieldsUsed+queue.length>=p.fieldsMax) return refuse('No free fields remain.');
    }
    const price=cost(quote), paid=!queue.length;
    if(paid && !enough(p,price)) return shortage();
    if(quote.energyRequired>0 && quote.energyRequired>(p.resources?.energy?.net??0)) return refuse('More energy is needed.');
    const common={queueId:String(nextId++),planetId:p.id,levelTarget:quote.nextLevel,finishesInSeconds:seconds(quote.timeSeconds)};
    const row={...common,status:paid?'queued':'waiting',...(research?{techId:type}:
      {buildingType:type,name:item.name,isDemolition:false,resourceEstimate:null})};
    if(paid) pay(get,p,price);
    append(queue,{base,row,item,p,price,paid,get,ms:common.finishesInSeconds*1000});
    return ok({...common,queued:true,...(research?{technologyType:type}:
      {buildingType:type,status:row.status,finishesInSeconds:row.finishesInSeconds,isDemolition:false})});
  }

  function buildUnits(get,body) {
    const p=findPlanet(get,body.planetId);
    if(!p) return refuse('Unknown shipyard.');
    const base='/api/shipyard/'+p.id;
    const options=get(base+'/build-options?locked=true')??get(base+'/build-options');
    const queue=yard(get,p);
    if(!Array.isArray(queue)||!Array.isArray(options)||(queue.length&&!queues.has(queue))) return refuse('This shipyard is unavailable.');
    if(builds(get,p)?.some(row=>camel(row.buildingType)==='shipyard')) return refuse('The shipyard is being upgraded.');
    const requests=body.items??[body], ordered=new Map(), batch=[], total=cost({});
    if(!Array.isArray(requests)||!requests.length) return refuse('Select at least one unit.');
    for(const row of queue) ordered.set(row.shipType,(ordered.get(row.shipType)||0)+row.count-row.delivered);
    // Validate the entire batch before charging or reserving any units.
    for(const {shipType,quantity} of requests) {
      const item=options.find(o=>o.shipType===shipType);
      if(!item?.available || item.onVacation || !p[bags[item.class]]) return refuse('This unit is unavailable.');
      if(queue.length+batch.length>item.maxWaitingOrders) return refuse('The shipyard queue is full.');
      if(!valid(quantity)||!quantity||quantity>item.maxPerOrder) return refuse('Choose an available quantity.');
      const count=(ordered.get(shipType)||0)+quantity;
      if(count+(p[bags[item.class]][camel(shipType)]||0)>(item.maxPerPlanet??Infinity)) return refuse('This planet cannot hold more of this unit.');
      ordered.set(shipType,count);
      const price=cost(item,quantity);
      for(const k of keys) total[k]+=price[k];
      const row={orderId:String(nextId++),shipType,count:quantity,delivered:0,status:'waiting'};
      batch.push({row,item,get,p,price,paid:true,base:base+'/queue',ms:seconds(item.buildTimeSeconds*quantity)*1000});
    }
    const slots=units=>(units.antiBallisticMissile||0)+2*(units.interplanetaryMissile||0);
    if(batch.some(job=>job.item.class==='missile') &&
       slots(p.missiles)+slots(Object.fromEntries(ordered))>10*(p.buildings.missileSilo||0)) return refuse('The missile silo is full.');
    if(!enough(p,total)) return shortage();
    pay(get,p,total);
    for(const job of batch) append(queue,job);
    const orders=batch.map(({row})=>({orderId:row.orderId,planetId:p.id,shipType:row.shipType,
      quantity:row.count,completesInSeconds:row.completesInSeconds,queued:true}));
    return ok(body.items?{orders}:orders[0]);
  }

  function daily(get,body) {
    const status=get('/api/achievements/check-in');
    if(!status) return;
    const credited=!!status.enabled && !status.claimed && status.day===body.day;
    if(credited) {
      const account=get('/api/account/resources');
      if(account && Number.isFinite(account.darkMatter)) account.darkMatter+=status.amount;
      for(const p of get('/api/planets')||[]) if(Number.isFinite(p.accountDarkMatter)) p.accountDarkMatter+=status.amount;
      status.claimed=true;
    }
    return ok({...status,credited});
  }

  // Both bell and inbox operate on the same captured rows for this tab.
  const inbox='/api/notifications', preferences='/api/themes/user/preferences';
  let notices, popupDefault;
  const archived=new Set();
  function noticeRows(get) {
    if(!notices) {
      const read=get.exact||get, page=inbox+'?paged=true&limit=30';
      const active=read(page)?.items||[], filed=read(page+'&archived=true')?.items||[];
      for(const row of filed) archived.add(row.id);
      notices=[...active,...filed];
    }
    return notices;
  }
  const stamp=row=>Number(row.createdAt.split(':')[1])*1e6;
  const markRead=row=>{
    if(row.isRead)return false;
    row.isRead=true;
    row.readAt='unix:'+Math.floor(Date.now()/1000);
    return true;
  };
  window.practiceRead=(key,get)=>{
    const [path,query]=key.split('?');
    // A public practice session must never ask for desktop access.
    if(path===inbox+'/browser') return {
      allowed:false,enabled:false,promptAllowed:false,promptDismissed:false,
      backgroundOnly:true,previewAllowed:false,showPreview:false,silent:true,
      minPriority:1,priorityFloor:1,cooldownSeconds:0,minCooldownSeconds:0
    };
    if(path===inbox+'/unread-count') {
      return {unreadCount:noticeRows(get).filter(n=>!n.isRead&&!archived.has(n.id)).length};
    }
    if(path!==inbox)return;
    const args=new URLSearchParams(query);
    const before=args.get('before'), paged=!!before||args.get('paged')==='true';
    const [time,id]=(before||'').split(':').map(Number);
    const search=(args.get('search')||'').trim().toLowerCase();
    const unread=args.get('unreadOnly')==='true', filed=args.get('archived')==='true';
    const limit=Math.min(100,Math.max(1,Number(args.get('limit')||(paged?30:50))));
    const rows=noticeRows(get).filter(row=>archived.has(row.id)===filed && (!unread||!row.isRead)
      && (!before||stamp(row)<time||(stamp(row)===time&&row.id<id))
      && (!search||[row.type,row.title,row.message].some(text=>text?.toLowerCase().includes(search))))
      .sort((a,b)=>stamp(b)-stamp(a)||b.id-a.id);
    const items=rows.slice(0,limit), last=items.at(-1);
    return paged?{items,nextCursor:rows.length>limit?stamp(last)+':'+last.id:null}:items;
  };

  const visited = new Set();
  let totalViews;
  function handle(path,body,get) {
    if(path===preferences && Object.hasOwn(body,'notificationPopup')) {
      const choice=body.notificationPopup, look=get(preferences), current=get('/api/themes/current');
      if(!look||!current||Object.keys(body).length!==1)return;
      if(choice!==null&&typeof choice!=='boolean')return refuse('Invalid bell setting.');
      popupDefault??=look.notificationPopupInherited?look.notificationPopup:true;
      for(const target of [look,current]) {
        target.notificationPopup=choice??popupDefault;
        target.notificationPopupInherited=choice===null;
      }
      return ok(look);
    }
    if(path===inbox+'/read-all') {
      const updated=noticeRows(get).filter(n=>!archived.has(n.id)&&markRead(n)).length;
      return ok({updated});
    }
    const notice=path.match(/^\/api\/notifications\/(\d+)\/(read|archive|restore|delete)$/);
    if(notice) {
      const row=noticeRows(get).find(n=>same(n.id,notice[1]));
      if(!row)return refuse('Notification not found.','not_found');
      if(notice[2]==='read')return ok({success:true,alreadyRead:!markRead(row)});
      if(notice[2]==='archive') {
        markRead(row);
        archived.add(row.id);
      } else {
        archived.delete(row.id);
        if(notice[2]==='delete')notices.splice(notices.indexOf(row),1);
      }
      return ok({});
    }
    if(path==='/api/users/me/profile-visibility') {
      const me=get('/api/users/me');
      const profile=get('/api/users/'+me.id+'/profile');
      if(!['off','private','public'].includes(body.viewVisibility)||typeof body.showRelationships!=='boolean')return refuse('Invalid profile settings.');
      totalViews??=profile.profileViews??0;
      profile.viewVisibility=body.viewVisibility;
      profile.showRelationships=body.showRelationships;
      if(body.viewVisibility==='off')delete profile.profileViews;
      else profile.profileViews=totalViews;
      return ok({});
    }
    const visit=path.match(/^\/api\/users\/(\d+)\/profile-view$/);
    if(visit){
      const profile=get('/api/users/'+visit[1]+'/profile');
      if(profile?.profileViews!=null&&!visited.has(visit[1])&&!same(visit[1],get('/api/users/me').id)){
        profile.profileViews++;
        visited.add(visit[1]);
      }
      return ok({});
    }
    if(path==='/api/achievements/check-in') return daily(get,body);
    if(path==='/api/shop-enhanced/matrix/visit') {
      const progress=get('/api/shop-enhanced/matrix/progress');
      const visit=progress?.sources.find(item=>item.source==='visit');
      if(!visit) return;
      if(!progress.visitedToday) {
        progress.visitedToday=true;
        progress.points+=visit.points;
        for(const level of progress.levels) {
          level.reached=progress.points>=level.points;
          if(level.reached) progress.level=Math.max(progress.level,level.level);
        }
        progress.nextLevelAt=progress.levels.find(level=>!level.reached)?.points ?? null;
      }
      return ok(progress);
    }
    if(path==='/api/research/start') return levelOrder(get,body,null);
    if(path==='/api/shipyard/build') return buildUnits(get,body);
    const build=path.match(/^\/api\/planets\/([^/]+)\/build$/);
    if(build) return levelOrder(get,body,build[1]);
    const removal=path.match(/^(\/api\/(?:research\/queue|planets\/[^/]+\/build-queue|shipyard\/[^/]+\/queue))\/([^/]+)\/cancel$/);
    if(removal) return cancel(removal[1],removal[2]);
    const rename=path.match(/^\/api\/planets\/([^/]+)\/rename$/);
    if(rename) {
      const p=findPlanet(get,rename[1]), newName=String(body.name||'').trim();
      if(!p||!newName||newName.length>30) return refuse('Choose a short planet name.');
      const oldName=p.name;
      p.name=newName;
      return ok({planetId:p.id,oldName,newName});
    }
  }

  window.practiceAction = (path,body,lookup) => {
    window.practiceSettle();
    const id=body?.commandId;
    if(id && commands.has(id)) {
      const prior=commands.get(id);
      return prior.signature===JSON.stringify([path,body])?prior.answer:refuse('This order has changed.');
    }
    const answer=handle(path,body||{},lookup);
    if(id && answer?.data) commands.set(id,{signature:JSON.stringify([path,body]),answer});
    return answer;
  };
})();
