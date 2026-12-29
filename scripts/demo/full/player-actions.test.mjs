import { test } from 'node:test';
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { runInNewContext } from 'node:vm';

const source = readFileSync(new URL('./player-actions.js', import.meta.url), 'utf8');

function practice() {
  let now = 0;
  const window = {};
  runInNewContext(source, { window, URLSearchParams, Date: { now: () => now } });
  const planet = {
    id:'4', name:'Talos', fieldsUsed:12, fieldsMax:190, accountDarkMatter:400,
    metal:20000, crystal:10000, deuterium:4190, buildings:{metalMine:1, missileSilo:1},
    ships:{lightFighter:12}, defences:{}, missiles:{antiBallisticMissile:8},
    resources:{
      forecast:{stock:{metal:20000,crystal:10000,deuterium:4190},perHour:{metal:100}},
      productionPerHour:{metal:100},storageCap:{},energy:{supply:100,net:40,demand:60}
    }
  };
  const levels = [0,1,2,3,4,5].map(level=>({
    level,cost:{metal:200*level,crystal:30*level,deuterium:0,energy:0},seconds:1,
    effects:{energyDemand:level*10,metalPerHour:level*100}
  }));
  const quote = {...levels[2].cost,planetId:'4',timeSeconds:1,nextLevel:2,currentLevel:1};
  const item = {buildingType:'metalMine',quote,levels,available:true,currentLevel:1,queueLimit:3};
  const option = {metal:50,crystal:10,available:true,maxPerOrder:100,maxWaitingOrders:4,buildTimeSeconds:1};
  const responses = {
    '/api/themes/current':{notificationPopup:true,notificationPopupAllowed:true,notificationPopupInherited:true},
    '/api/themes/user/preferences':{themeKey:'polar',notificationPopup:true,notificationPopupAllowed:true,notificationPopupInherited:true},
    '/api/notifications?paged=true&limit=30':{items:Array.from({length:7},(_,i)=>({
      id:8-i, createdAt:'unix:200000', type:'fleet_returned', isRead:i>=4,
      title:i===0?'Lyra':'Convoy',message:i===1?'Talos':'Iona'
    }))},
    '/api/notifications?paged=true&limit=30&archived=true':{items:[
      {id:1,createdAt:'unix:180000',type:'building_complete',isRead:true,title:'Crystal mine'}
    ]},
    '/api/planets':[planet],
    '/api/planets/4/buildings':[item,{buildingType:'researchLab',currentLevel:1}],
    '/api/planets/4/build-queue':[],
    '/api/shipyard/4/queue':[],
    '/api/shipyard/4/build-options?locked=true':[
      {...option,class:'ship',shipType:'lightFighter'},
      {...option,class:'defence',shipType:'smallShieldDome',maxPerPlanet:1},
      {...option,class:'missile',shipType:'interplanetaryMissile'}
    ],
    '/api/research':[{techId:'laser_technology',level:1}],
    '/api/research/costs':[{techId:'laser_technology',levels,...quote}],
    '/api/research/queue':[],
    '/api/shop-enhanced/matrix/progress':{points:8,level:0,levels:[{level:1,points:10},{level:2,points:25}],sources:[{source:'visit',points:5}]},
    '/api/achievements/check-in':{enabled:true,claimed:false,amount:10,day:'2026-01-01'}
  };
  const get = path=>responses[path];
  const act = (path,body={})=>window.practiceAction(path,body,get);
  return {get,act,read:path=>window.practiceRead(path,get),item,planet,advance(ms){ now+=ms; window.practiceSettle(); }};
}

test('the notification bell shares settings with the full site and can restore inheritance',()=>{
  const {act,get}=practice(), path='/api/themes/user/preferences';
  const set=notificationPopup=>act(path,{notificationPopup});
  assert.equal(set(false).data.notificationPopupInherited,false);
  assert.equal(get('/api/themes/current').notificationPopup,false);
  assert.ok(set('false').error);
  assert.equal(set(null).data.themeKey,'polar');
  assert.equal(get('/api/themes/current').notificationPopupInherited,true);
  assert.equal(get('/api/themes/current').notificationPopup,true);
});

test('the popup, archive and full inbox use one searchable, paged list',()=>{
  const {act,read}=practice(), path='/api/notifications';
  const list=query=>read(path+'?paged=true&'+query);
  const count=()=>read(path+'/unread-count').unreadCount;
  const page=list('limit=5');
  assert.equal(page.items.length,5);
  assert.equal(list('limit=30&before='+encodeURIComponent(page.nextCursor)).items.length,2);
  assert.equal(list('search=LYRA').items[0].id,8);
  assert.equal(list('search=talos').items[0].id,7);
  assert.equal(list('search=fleet').items.length,7);
  assert.equal(count(),4);
  assert.ok(act(path+'/8/archive').data);
  assert.equal(count(),3);
  assert.equal(list('archived=true').items.length,2);
  assert.equal(list('search=lyra&archived=true').items[0].isRead,true);
  assert.equal(list('limit=30').items.length,6);
  assert.ok(act(path+'/8/restore').data);
  assert.equal(list('limit=5').items[0].id,8);
  assert.equal(act(path+'/7/read').data.alreadyRead,false);
  assert.equal(act(path+'/7/read').data.alreadyRead,true);
  assert.ok(act(path+'/6/delete').data);
  assert.ok(act(path+'/6/read').error);
  assert.equal(read(path+'?limit=20&unreadOnly=true').length,1);
  assert.equal(act(path+'/read-all').data.updated,1);
  assert.equal(count(),0);
  assert.equal(list('unreadOnly=true').items.length,0);
  assert.equal(practice().read(path+'/unread-count').unreadCount,4);
});

test('building orders pay once, then on activation, and restore the correct price on cancellation', () => {
  const {act,advance,planet,get,item} = practice();
  const order = commandId=>act('/api/planets/4/build',{buildingType:'metalMine',commandId});
  const first = order('first');
  assert.equal(first.data.status,'queued');
  assert.deepEqual(order('first'),first);
  const second=order('second');
  assert.equal(second.data.status,'waiting');
  assert.equal(item.nextLevel,4);
  assert.equal(planet.metal,19600);
  advance(first.data.finishesInSeconds*1000);
  assert.equal(planet.metal,19000);
  assert.equal(planet.buildings.metalMine,2);
  assert.equal(planet.resources.energy.net,30);
  const path='/api/planets/4/build-queue/'+second.data.queueId+'/cancel';
  assert.equal(act(path).data.refundedMetal,600);
  assert.ok(act(path).error);
  assert.equal(planet.metal,19600);
  assert.equal(planet.resources.forecast.stock.metal,19600);
  assert.equal(get('/api/planets/4/build-queue').length,0);
  assert.equal(item.quote.nextLevel,3);
  assert.equal(item.quote.metal,600);
});

test('research uses global lab and tech IDs, suppresses parallel orders and updates captured levels', () => {
  const {act,get,advance} = practice();
  const start = ()=>act('/api/research/start',{technologyType:'laser_technology'});
  const answer=start().data;
  assert.equal(answer.planetId,'4');
  assert.ok(start().error);
  assert.equal(get('/api/planets/4/buildings')[1].upgradeBusy,true);
  advance(answer.finishesInSeconds*1000);
  assert.equal(get('/api/research')[0].level,2);
  assert.equal(get('/api/research/costs')[0].nextLevel,3);
  assert.equal(get('/api/planets/4/buildings')[1].upgradeBusy,false);
});

test('shipyard validates whole batch, delivers partial units, and refunds only unfinished work', () => {
  const {act,get,advance,planet} = practice();
  const submit = quantity=>act('/api/shipyard/build',{planetId:'4',items:[
    {shipType:'lightFighter',quantity:8},{shipType:'smallShieldDome',quantity}
  ]});
  assert.ok(submit(2).error);
  assert.equal(planet.metal,20000);
  assert.equal(get('/api/shipyard/4/queue').length,0);
  const orders=submit(1).data.orders;
  assert.equal(orders.length,2);
  advance(orders[0].completesInSeconds*500);
  assert.equal(planet.ships.lightFighter,16);
  const result=act('/api/shipyard/4/queue/'+orders[0].orderId+'/cancel').data;
  assert.equal(result.delivered,4);
  assert.equal(result.refundedMetal,200);
  advance(30000);
  assert.equal(planet.defences.smallShieldDome,1);
  assert.equal(planet.metal,19750);
  assert.equal(planet.resources.forecast.stock.metal,planet.metal);
});

test('missile orders reserve silo space and daily check-in is idempotent', () => {
  const {act,advance,planet} = practice();
  const order=()=>act('/api/shipyard/build',{planetId:'4',shipType:'interplanetaryMissile',quantity:1});
  assert.ok(order().data);
  assert.ok(order().error);
  advance(30000);
  assert.equal(planet.missiles.interplanetaryMissile,1);
  const claim=day=>act('/api/achievements/check-in',{day}).data.credited;
  assert.equal(claim('2025-12-31'),false);
  assert.equal(claim('2026-01-01'),true);
  assert.equal(claim('2026-01-01'),false);
  assert.equal(planet.accountDarkMatter,410);
  const visit=()=>act('/api/shop-enhanced/matrix/visit').data;
  assert.equal(visit().visitedToday,true);
  assert.equal(visit().points,13);
  assert.equal(visit().level,1);
  assert.equal(visit().nextLevelAt,25);
  assert.equal(act('/api/unknown'),undefined);
});

test('the public sample never prompts for browser notification permission', () => {
  const policy = practice().read('/api/notifications/browser');
  assert.equal(policy.allowed, false);
  assert.equal(policy.promptAllowed, false);
});
