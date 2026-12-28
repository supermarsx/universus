const $ = selector => document.querySelector(selector);
const all = selector => [...document.querySelectorAll(selector)];
const fmt = n => Math.floor(n).toLocaleString('en-US');
const types = ['metal','crystal','deuterium','energy'];
const keys = section => Object.entries(formats[section][2]);
const levels = (section,adjust) => Object.fromEntries(keys(section).map(([k,[v]])=>[k,adjust(k,v)]));
const research = levels('research',(_,v)=>v);
const jobs = [];
const data = colonies.map(([name],i)=>{
  const fraction = [1,.41,.53,.26,.12,.65,.36,.15][i];
  const buildings = levels('buildings',(k,v)=>i && ['metal_mine','crystal_mine','solar_plant','deuterium_synthesizer'].includes(k)?v-i%4:v);
  return {name,buildings,research,temperature:[38,62,-55,89,110,32,28,5][i],
    shipyard:levels('shipyard',(k,v)=>['solar_satellite','excavator'].includes(k)?v:Math.floor(v*fraction)),
    defences:levels('defences',(k,v)=>k.endsWith('_dome')?1:Math.ceil(v*fraction)),
    stock:types.slice(0,3).map(k=>Math.floor(stocks[k]*fraction))};
});
let index=0, active=data[0], last=Date.now();
const at = name => data.find(p=>p.name===name);
const economy = p => production(p.buildings,research,p.shipyard,p.temperature);
const changed = () => window.dispatchEvent(new Event('demochange'));
window.demoSpace = {
  current:()=>active.name, stocks:()=>active.stock.map(Math.floor),
  spend(cost) {
    if(cost.length!==3||cost.some((v,i)=>!Number.isSafeInteger(v)||v<0||active.stock[i]<v))return false;
    cost.forEach((v,i)=>active.stock[i]-=v);
    return true;
  },
  credit(name,cost){cost.forEach((v,i)=>at(name).stock[i]+=v);},
  ships:name=>at(name).shipyard,
  setShips(name,k,v){at(name).shipyard[k]=v;}
};
const cards=all('[data-card]').map(node=>{
  const section=node.closest('[data-view]').dataset.view;
  return {node,section,key:node.dataset.card,button:node.querySelector('[data-action]'),input:node.querySelector('[data-quantity]'),title:node.querySelector('h3').textContent};
});
const seconds = ms => Math.max(0,Math.ceil(ms/1000))+'s';
const feedback = text => { $('[data-feedback]').textContent=text; };
function quote(card) {
  const {key,section,input}=card, level=active[section][key];
  const count=input?Number(input.value):1;
  const valid=!input||input.checkValidity()&&count>0;
  const price=priceAt(key,level).map(n=>n*(valid?count:1));
  const lane=input?'yard':section;
  const busy=jobs.some(j=>j.lane===lane&&(lane==='research'||j.planet===active));
  const conflict=jobs.some(j=>j.planet===active&&((key==='research_lab'&&j.lane==='research')||(lane==='research'&&j.key==='research_lab')));
  const limit=key.endsWith('_dome')&&level>=1;
  const power=economy(active).supply;
  const reason=limit?'Already built':!valid?'Invalid quantity':busy?'Order in progress':conflict?'Laboratory in use':
    price[3]>power?'More power needed':active.stock.some((v,i)=>v<price[i])?'Insufficient resources':'';
  const time=4+Math.ceil(Math.log2(1+(price[0]+price[1])/5000));
  return {level,count,price,lane,reason,time};
}
function drawCard(card){
  const {key,node,button,input}=card;
  const {level,price,reason,time}=quote(card);
  node.dataset.level=level;
  node.querySelector('.level-chip').textContent=input?fmt(level)+' here':'Level '+level;
  node.querySelector('[data-time]').textContent=time+'s · practice';
  price.forEach((v,i)=>{
    const line=node.querySelector('.cost .resource-'+types[i]);
    if(!line)return;
    line.lastChild.textContent=fmt(v);
    line.classList.toggle('is-short',i<3?active.stock[i]<v:economy(active).supply<v);
  });
  button.disabled=!!reason;
  button.lastChild.textContent=reason||button.dataset.action+(input?'':' to '+(level+1));
}
function order(card){
  const {price,lane,reason,count,time}=quote(card);
  if(reason||!window.demoSpace.spend(price.slice(0,3)))return;
  jobs.push({...card,lane,planet:active,count,price,due:Date.now()+time*1000});
  feedback(active.name+' · '+card.title+' started');
  changed();
}
for(const card of cards){
  card.input?.addEventListener('input',()=>drawCard(card));
  card.button.onclick=()=>order(card);
}
function jobList(){
  const target=$('[data-jobs]');
  target.replaceChildren();
  for(const job of jobs){
    const row=document.createElement('div'), label=document.createElement('a'), cancel=document.createElement('button');
    row.className='demo-rate';
    label.href='#'+job.section;
    label.textContent=job.planet.name+' · '+job.title+(job.input?' × '+fmt(job.count):'');
    label.onclick=()=>choose(data.indexOf(job.planet));
    const time=document.createElement('strong');
    time.dataset.until=job.due;
    time.textContent=seconds(job.due-Date.now());
    cancel.className='secondary compact-button';
    cancel.textContent='Cancel';
    cancel.onclick=()=>{
      window.demoSpace.credit(job.planet.name,job.price.slice(0,3));
      jobs.splice(jobs.indexOf(job),1);
      feedback(job.title+' cancelled · Resources returned');
      changed();
    };
    row.append(label,time,cancel);target.append(row);
  }
  if(!jobs.length)target.textContent='No orders in progress.';
}
function movements(){
  const list=$('[data-flights]');
  list.replaceChildren();
  for(const f of window.demoFlights?.()||[]){
    const link=document.createElement('a');
    link.href='#fleet';
    link.className='demo-rate';
    link.textContent=f.mission+' · '+f.ships+' ships · '+f.from+(f.returning?' ← ':' → ')+f.to;
    const time=document.createElement('strong');
    time.dataset.until=f.due;
    time.textContent=seconds(f.due-Date.now());
    link.append(time);list.append(link);
  }
  if(!list.children.length)list.textContent='No fleets in flight.';
}
function balances(){
  const {rates,surplus}=economy(active);
  all('[data-stock]').forEach((el,i)=>{
    el.textContent=fmt([...active.stock,surplus,stocks.darkMatter][i]);
    if(i<3) el.parentElement.querySelector('[data-rate]').textContent='+'+fmt(rates[types[i]])+'/h';
  });
  for(const el of all('[data-output]')) el.textContent='+'+fmt(rates[el.dataset.output]);
}
function draw(){
  balances();
  const used=Object.values(active.buildings).reduce((a,b)=>a+b,0);
  const max=225-index*4+active.buildings.terraformer*5;
  const facts=[worlds[index][0].toUpperCase()+worlds[index].slice(1),`${used} / ${max} (${Math.round(100*used/max)}%)`,`${active.temperature-40} to ${active.temperature} °C`,fmt(Math.sqrt(max)*1000)+' km'];
  all('[data-fact]').forEach((el,i)=>el.textContent=facts[i]);
  cards.forEach(drawCard);
  jobList();movements();
}
function choose(i){
  index=i;active=data[i];
  $('[data-world-picker]').value=i;
  $('.demo-orbit').src='assets/'+worlds[i]+'.webp';
  $('[data-world]').textContent=active.name;
  $('[data-place]').textContent='['+colonies[i].slice(1).join(':')+']';
  all('.page-place').forEach(el=>el.textContent='Aurora · '+active.name+' '+$('[data-place]').textContent);
  all('[data-colony]').forEach((button,j)=>button.setAttribute('aria-pressed',String(i===j)));
  changed();
}
$('[data-world-picker]').onchange=e=>choose(+e.target.value);
all('[data-colony]').forEach((button,i)=>button.onclick=()=>{choose(i);scrollTo(0,0);});
$('[data-claim]').onclick=e=>{
  if(e.target.disabled)return;
  stocks.darkMatter+=10;
  e.target.disabled=true;
  $('[data-daily]').textContent=e.target.textContent='✓ Claimed today';
  balances();
};
window.addEventListener('demochange',draw);
choose(0);
setInterval(()=>{
  const now=Date.now();
  for(const p of data){
    const {rates}=economy(p);
    p.stock.forEach((v,i)=>p.stock[i]+=rates[types[i]]*(now-last)/3600000);
  }
  last=now;
  for(const job of [...jobs]){
    if(job.due>now)continue;
    job.planet[job.section][job.key]+=job.count;
    jobs.splice(jobs.indexOf(job),1);
    feedback(job.planet.name+' · '+job.title+' completed');
    changed();
  }
  balances();
  for(const el of all('[data-until]')) el.textContent=seconds(+el.dataset.until-now);
  cards.filter(c=>c.button.disabled&&!c.node.closest('[hidden]')).forEach(drawCard);
},1000);
