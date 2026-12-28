'use strict';
const node = s => document.querySelector(s);
const groups = ['Buildings','Research','Shipyard','Defenses'];
const names = ['Metal','Crystal','Deuterium'];
const label = key => key.replaceAll('_',' ');
const fmt = n => Math.floor(n).toLocaleString();
const duration = n => [Math.floor(n/3600), Math.floor(n/60)%60,n%60].map(v=>String(v).padStart(2,'0')).join(':');
let group = groups[0], state, busy = false, rendered;
function draw(){
  const {colony:c, rates, power, items} = state;
  node('h1').textContent = c.name;
  node('#speed').textContent = c.speed + '× speed · Single player';
  node('#stores').innerHTML = names.map((k,i)=>'<span>'+k+'<b>'+fmt(c.stock[i])+'</b>'+fmt(rates[i])+' / h</span>').join('')+'<span>Energy<b>'+fmt(power)+'</b>Balance</span>';
  node('#cancel').hidden=!c.order;
  node('#queue').textContent = c.order ? 'Building '+label(c.order.key)+' · '+duration(Math.max(0,c.order.ends-c.updated)) : 'Queue available';
  node('#tabs').querySelectorAll('button').forEach(b=>b.setAttribute('aria-pressed',String(b.textContent===group)));
  const cards = items.filter(item=>item.group===group);
  const signature = group+':'+c.revision;
  if (rendered!==signature) {
    node('#cards').innerHTML = cards.map(({key,level,cost,seconds})=>'<article><h2>'+label(key)+'</h2><p>'+(groups.indexOf(group)<2?'Level ':'Owned ')+fmt(level)+' · '+duration(seconds)+'</p><div>'+Object.entries(cost).filter(([,n])=>n).map(([k,n])=>fmt(n)+' '+k).join(' · ')+'</div><span></span><button type="button" data-key="'+key+'">'+(group==='Research'?'Research':group==='Buildings'?'Upgrade':'Build 1')+'</button></article>').join('');
    rendered=signature;
  }
  node('#cards').querySelectorAll('article').forEach((el,i)=>{
    const item=cards[i];
    el.querySelector('span').textContent = item.missing.length?'Requires '+item.missing.join(' · '):'';
    el.querySelector('button').disabled=Boolean(item.missing.length||c.order);
  });
}
async function refresh(key){
  if(busy) return;
  busy=true;
  const alert=node('[role=alert]');
  try{
    const reply=await fetch(key?'/api/order':'/api/state',key?{method:'POST',headers:{'Content-Type':'application/json','X-Universus-Local':'1'},body:JSON.stringify({key,revision:state.colony.revision})}:{});
    if(!reply.ok)throw Error(await reply.text());
    state=await reply.json();
    draw(); alert.hidden=true;
  }catch(error){alert.textContent=error.message;alert.hidden=false}
  finally{busy=false}
}
for (const name of groups) {
 const b=document.createElement('button');b.textContent=name;
 b.onclick=()=>{group=name;if(state)draw()};node('#tabs').append(b);
}
node('#cancel').onclick=()=>refresh('cancel');
node('#cards').onclick=e=>{if(e.target.dataset.key)refresh(e.target.dataset.key)};
refresh();
setInterval(()=>{if(!document.hidden)refresh()},1000);
