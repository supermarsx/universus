// Accelerated practice flights. The shell owns the per-colony balances.
(() => {
  const $ = key => document.querySelector(key);
  const form = $('[data-flight-plan]');
  if (!form) return;
  const game = window.demoSpace, map = $('.demo-map');
  const colonies = JSON.parse(map.dataset.colonies);
  const players = JSON.parse(map.dataset.pilots);
  const ships = [...form.querySelectorAll('[data-ship]')], hold = [...form.querySelectorAll('[data-cargo]')];
  const target = $('#flight-target'), engine = $('#flight-throttle');
  const galaxy = $('#demo-sector'), system = $('#demo-system'), home = $('#demo-own');
  const n = value => value.toLocaleString('en-US');
  const coords = row => row.slice(1,4).join(':');
  const label = row => row[0] + ' [' + coords(row) + ']';
  const origin = () => colonies.find(row => row[0] === game.current());
  const amount = input => Number(input.value || 0);
  const sum = numbers => numbers.reduce((a,b)=>a+b,0);
  const text = (selector, value) => { $(selector).textContent = value; };
  const names = ['Caldera','Lumen','Veridian','Atlas','Iris','Zephyr','Quartz','Nysa','Ember','Halcyon','Io','Frost','Pallas','Umbra','Boreas'];
  const slots = new Map(), flights = [];
  let viewed, serial = 0;
  window.demoFlights = () => flights.map(f => ({from:f.from[0], to:label(f.to), mission:f.mission, ships:f.total, returning:f.returning, due:f.due}));
  const changed = () => window.dispatchEvent(new Event('demochange'));
  const actions = {
    Transport:'Deliver cargo to a colony and bring the ships home.',
    Deploy:'Station the fleet and its cargo at another colony.',
    Attack:'Raid a defended planet. Bring combat ships and room for salvage. Attackers can be lost.',
    Expedition:'Explore the outer orbit for resources, then return to base.'
  };
  const rivals = players.filter(row => row[0] !== 'Vela');
  function sector(g,s) {
    const rows = [];
    for (let p=1; p<=16; p++) {
      const seed = 43*g + 19*s + p*13;
      const own = colonies.find(c => +c[1]===g && +c[2]===s && +c[3]===p);
      const pilot = own ? players.find(r=>r[0]==='Vela') : p===16 || seed%4===0 ? null : rivals[seed%rivals.length];
      const row = own || [p===16?'Deep space':pilot?names[(seed+p)%names.length]:'Empty orbit',g,s,p];
      const kind = p===16 ? 'Expedition' : own ? 'Transport' : !pilot || pilot[4]==='Vacation' ? '' : 'Attack';
      const entry = {row,pilot,kind,seed};
      slots.set(coords(row),entry);
      rows.push(entry);
    }
    return rows;
  }
  function button(label, action) {
    const node = document.createElement('button');
    node.type='button'; node.className='secondary compact-button'; node.textContent=label;
    node.addEventListener('click',action);
    return node;
  }
  function showSystem(g,s) {
    viewed = sector(g,s);
    galaxy.value=g; system.value=s;
    $('[data-prev]').disabled=s===1; $('[data-next]').disabled=s===499;
    text('[data-system-title]', 'System '+g+':'+s);
    home.value = coords(colonies.find(c=>+c[1]===g && +c[2]===s) || []);
    const body = map.querySelector('tbody');
    body.replaceChildren();
    for(const {row,pilot,kind,seed} of viewed) {
      const tr = body.insertRow(), key = coords(row);
      const [, ,p] = key.split(':');
      const [orbit,planet,owner,group,rank,act] = Array.from({length:6},()=>tr.insertCell());
      orbit.textContent = p;
      if(pilot) {
        const img = document.createElement('img');
        img.alt=''; img.src='assets/world-'+(kind==='Transport'?colonies.indexOf(row):seed)%6+'.webp'; img.width=38; img.height=38;
        planet.append(img);
      } else tr.className='empty-orbit';
      planet.append(row[0]);
      owner.textContent=pilot?.[0] || '—';
      group.textContent=pilot?.[1] || '—';
      rank.textContent=pilot?'#'+(players.indexOf(pilot)+1):'—';
      if(kind==='Transport') tr.className='own-orbit';
      if(key===coords(origin())) act.textContent='Here';
      else if(!kind) act.textContent=pilot?'Vacation':'—';
      else for(const task of kind==='Transport'?['Transport','Deploy']:[kind]) {
        act.append(button(task,()=>{
          form.elements.mission.value=task;
          destinations(key);
          location.hash='fleet';
          ships[0].focus();
        }));
      }
    }
  }
  home.add(new Option('Choose a colony',''));
  colonies.forEach(c=>home.add(new Option(label(c),coords(c))));
  home.addEventListener('change',()=>{
    if(home.value) showSystem(...home.value.split(':').map(Number));
  });
  map.querySelector('form').addEventListener('submit',event=>{event.preventDefault();showSystem(+galaxy.value,+system.value);});
  $('[data-prev]').onclick=()=>showSystem(+viewed[0].row[1],+viewed[0].row[2]-1);
  $('[data-next]').onclick=()=>showSystem(+viewed[0].row[1],+viewed[0].row[2]+1);
  function destinations(wanted) {
    const task=form.elements.mission.value;
    const source = task==='Attack'||task==='Expedition'
      ? viewed.filter(x=>x.kind===task).map(x=>x.row)
      : colonies.filter(c=>c[0]!==game.current());
    target.replaceChildren(...source.map(c=>new Option(label(c),coords(c))));
    if(source.some(c=>coords(c)===wanted)) target.value=wanted;
    text('[data-mission-note]',actions[task]);
    $('[data-hold]').hidden=['Attack','Expedition'].includes(task);
    for (const field of hold) field.disabled=$('[data-hold]').hidden;
    plan();
  }
  // Hull speed, fuel, hold and combat rating. Travel uses the game's distance
  // and mixed-engine throttle formulas with fixed demo drives and a 2× world.
  const stats = {
    small_cargo:[32000,20,5000,0], large_cargo:[18000,50,25000,0],
    light_fighter:[30000,20,50,50], heavy_fighter:[32000,75,100,150], cruiser:[48000,300,800,400],
    battleship:[37000,500,1500,1000], battlecruiser:[37000,250,750,700], bomber:[18500,700,500,1000],
    destroyer:[18500,1000,2000,2000], deathstar:[370,1,1000000,200000], recycler:[4800,300,20000,0],
    espionage_probe:[240000000,1,0,0], colony_ship:[8000,1000,7500,0],
    salvager:[24050,780,12000,1450], surveyor:[57600,130,6500,160]
  };
  const duration = seconds => Math.floor(seconds/60)+'m '+String(seconds%60).padStart(2,'0')+'s';
  function plan() {
    const from = origin(), to=slots.get(target.value)?.row;
    if(!to) { $('[data-flight-plan] [type=submit]').disabled=true; return; }
    const mission=form.elements.mission.value;
    const fleet=ships.map(amount), total=sum(fleet);
    const load=hold.map(input=>$('[data-hold]').hidden?0:amount(input));
    const distance = from[1]!==to[1]?20000*Math.abs(from[1]-to[1]):from[2]!==to[2]?2700+95*Math.abs(from[2]-to[2]):1000+5*Math.abs(from[3]-to[3]);
    const specs=ships.map(input=>stats[input.dataset.ship]);
    const velocity=total?Math.min(...specs.map(([v],i)=>fleet[i]?v:Infinity)):0;
    const speed=engine.value/100;
    const seconds=total?Math.max(4,Math.round((10+3500/speed*Math.sqrt(10*distance/velocity))/240)):0;
    const fuel=total?1+Math.round(sum(specs.map(([v,f],i)=>f*fleet[i]*distance/35000*(1+speed*Math.sqrt(velocity/v))**2))):0;
    const capacity=sum(specs.map((spec,i)=>spec[2]*fleet[i]))-fuel;
    const power=sum(specs.map((spec,i)=>spec[3]*fleet[i]));
    const price=load.slice(); price[2]+=fuel;
    const defense=500+(slots.get(target.value).seed%12)*250;
    const stocks=game.stocks();
    const reason = !total?'Select ships to dispatch.':flights.length>=7?'All seven fleet slots are occupied.':
      !form.checkValidity()?'Check the available quantities.':
      mission==='Attack'&&!power?'Select at least one combat ship.':
      mission==='Transport'&&!sum(load)?'Load resources for transport.':
      sum(load)>capacity?'Add more cargo space or reduce the load.':
      price.some((x,i)=>x>stocks[i])?'Insufficient resources including flight fuel.':'';
    text('[data-course]',label(from)+' → '+label(to));
    text('.speed-field output', engine.value+'%');
    const facts = {distance:n(distance),velocity:n(velocity),fuel:n(fuel),capacity:n(sum(load))+' / '+n(Math.max(0,capacity)),time:seconds?duration(seconds):'—'};
    for(const [key,value] of Object.entries(facts)) text('[data-plan="'+key+'"]',value);
    text('#flight-hint',reason || (mission==='Attack'?'Strength '+n(power)+' vs '+n(defense)+' defense. Defeat costs the fleet.':n(total)+' ships ready.'));
    $('#flight-hint').classList.toggle('is-error',!!reason);
    form.querySelector('[type=submit]').disabled=!!reason;
    return reason?null:{from,to,mission,fleet,total,load,price,power,defense,capacity,seconds};
  }
  const announce = words => {
    text('[data-flight-notice]',words);
    const log=$('[data-log]'), entry=document.createElement('li');
    entry.textContent=words; log.hidden=false;
    const items=log.querySelector('ol');
    items.prepend(entry);
    if(items.children.length>15) items.lastChild.remove();
  };
  function adjust(name,fleet,sign) {
    const current=game.ships(name);
    ships.forEach((input,i)=>{
      const key=input.dataset.ship;
      if(fleet[i]) game.setShips(name,key,(current[key]||0)+sign*fleet[i]);
    });
  }
  function returning(f,time,elapsed) {
    f.returning=true; f.start=time; f.due=time+elapsed;
  }
  function advance() {
    const now=Date.now();
    let updated=false;
    for(const f of [...flights]) {
      if(f.due>now) continue;
      updated=true;
      const home=f.from[0], place=f.to[0];
      if(!f.returning) {
        if(f.mission==='Transport' || f.mission==='Deploy') {
          game.credit(place,f.load);
          f.load=[0,0,0];
        }
        if(f.mission==='Deploy') {
          adjust(place,f.fleet,1);
          announce('Deployment complete at '+place+'.');
        } else if(f.mission==='Attack' && f.power<f.defense) {
          announce('Defeat at '+place+'. Lost '+n(f.total)+' ships.');
        } else {
          if(f.mission==='Attack'||f.mission==='Expedition') {
            const loot=Math.min(f.capacity,f.mission==='Attack'?Math.round(f.defense*1.6):2400);
            f.load=[loot-Math.floor(loot/3),Math.floor(loot/3),0];
            announce(place+' · recovered '+n(f.load[0])+' metal and '+n(f.load[1])+' crystal.');
          } else announce('Cargo delivered to '+place+'.');
          returning(f,f.due,f.seconds*1000);
          if(f.due>now) continue;
        }
      }
      if(f.returning) {
        game.credit(home,f.load);
        adjust(home,f.fleet,1);
        announce(n(f.total)+' ships returned to '+home+'.');
      }
      flights.splice(flights.indexOf(f),1);
    }
    if(updated) changed();
    for(const f of flights) {
      f.progress.value=Math.max(0,Math.min(1,(now-f.start)/(f.due-f.start)));
      f.eta.textContent=duration(Math.max(0,Math.ceil((f.due-now)/1000)));
    }
  }
  function movements() {
    text('[data-flight-count]',flights.length+' / 7 slots');
    $('[data-flight-empty]').hidden=!!flights.length;
    const list=$('[data-flight-list]');
    for(const li of list.children) if(!flights.some(f=>f.li===li)) li.hidden=true;
    list.querySelectorAll('li[hidden]').forEach(li=>li.remove());
    for(const f of flights) {
      if(!f.li) {
        f.li=document.createElement('li');
        f.li.className='demo-motion';
        f.li.innerHTML='<strong></strong><progress max="1" value="0"></progress><span></span>';
        f.progress=f.li.querySelector('progress'); f.eta=f.li.querySelector('span');
        f.recall=button('Recall',()=>{
          const now=Date.now();
          if(f.returning||now>=f.due) return advance();
          returning(f,now,Math.max(1000,now-f.start));
          announce('Recalled fleet from '+label(f.to)+'.');
          changed();
        });
        f.recall.setAttribute('aria-label','Recall flight '+f.id+' to '+label(f.to));
        f.li.append(f.recall);
        list.append(f.li);
      }
      f.recall.hidden=f.returning;
      const name=(f.returning?'Returning':f.mission)+' · '+n(f.total)+' ships · '+(f.returning?f.to[0]+' → '+f.from[0]:f.from[0]+' → '+label(f.to));
      f.progress.setAttribute('aria-label',name);
      f.li.querySelector('strong').textContent=name;
    }
  }
  function clear() { [...ships,...hold].forEach(field=>field.value=''); }
  form.addEventListener('submit',event=>{
    event.preventDefault();
    const flight=plan();
    if(!flight||!game.spend(flight.price)) return;
    adjust(flight.from[0],flight.fleet,-1);
    const start=Date.now();
    flights.push({...flight,id:++serial,returning:false,start,due:start+flight.seconds*1000});
    clear();
    announce(flight.mission+' launched to '+label(flight.to)+'.');
    changed();
  });
  form.addEventListener('input',event=>event.target.name==='mission'?destinations(target.value):plan());
  ships.forEach(input=>{
    form.querySelector('[data-ship-max="'+input.dataset.ship+'"]').onclick=()=>{input.value=input.max;plan();};
  });
  $('[data-ship-all]').onclick=()=>{ships.forEach(input=>input.value=input.max);plan();};
  $('[data-ship-clear]').onclick=()=>{clear();plan();};
  let last;
  function refresh() {
    const current=origin(), at=game.ships(current[0]);
    for(const field of ships) {
      const key=field.dataset.ship;
      field.max=at[key]||0;
      text('[data-ship-max="'+key+'"]','Max · '+n(+field.max));
    }
    if(current!==last) {
      clear();last=current;
      text('[data-origin]',label(current));
      showSystem(+current[1],+current[2]);
      destinations();
    }
    movements(); plan();
  }
  colonies.forEach(row=>slots.set(coords(row),{row}));
  window.addEventListener('demochange',refresh);
  window.addEventListener('hashchange',()=>{
    if(location.hash==='#fleet') destinations(target.value);
  });
  // The starting expedition has already paid for its trip. Its ships are
  // unavailable at Talos until the final leg finishes.
  const startingFleet=ships.map(input=>({surveyor:4,large_cargo:2}[input.dataset.ship]||0));
  const now=Date.now();
  adjust(colonies[0][0],startingFleet,-1);
  flights.push({id:++serial,from:colonies[0],to:['Deep space',2,146,16],mission:'Expedition',
    fleet:startingFleet,total:sum(startingFleet),load:[32600,15200,4800],returning:true,start:now-18000,due:now+40000});
  changed();
  advance();
  setInterval(()=>{if(flights.length) advance();},250);
})();
