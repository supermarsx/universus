import { runInNewContext } from 'node:vm';

// Use production panel chrome, action buttons and table layouts on synthetic records.
export async function adminTour({staff,icon,statusChip,t,escapeHtml,formatNumber,table,players,figures,dashboard,colonies,stocks,formats}) {
  const common = staff('src/client/configuration/common.js').split('\n')
    .filter(line => /^  const (actButton|section|facts) =/.test(line));
  const {actButton,section,facts} = runInNewContext(common.join('\n') + '\n({actButton,section,facts})', {escapeHtml});
  const pages = [
    ['overview','Overview','overview'], ['players','Players','account'], ['universes','Universes','galaxy'],
    ['reports','Reports','flag'], ['support','Support','messages'], ['audit','Audit log','clock']
  ];
  const links = pages.slice(1).map(([id,name,key])=>`<a href="#${id}">${icon(key)}${name}</a>`).join('');
  const overview = (await dashboard()).replace('data-refresh','data-snapshot')
    .replace('<ul class="attention">','<ul class="attention" data-waiting>')
    .replace(/<span>(reports to check|appeal to decide)<\/span>/g,'<a href="#reports">$1</a>');
  const worlds = [
    ['Aurora','Online',893,'2×','Open'],
    ['Mirage','Online',figures.players-893,'4×','Closed'],
    ['Solstice','Scheduled',0,'1×','Pre-registration']
  ];
  const list = (caption,headers,rows,action,verb) => {
    let index = 0;
    return table(caption,headers.concat('Actions'),rows.map(row=>[...row,'']))
      .replaceAll('<td data-label="Actions"></td>',()=>{
        const id = index++;
        return `<td data-label="Actions">${actButton(action,id,verb,String(rows[id][0]))}</td>`;
      });
  };
  const chooser = (name,options)=>`<label>${name}<select data-filter><option value="">All</option>${options.map(value=>`<option>${escapeHtml(value)}</option>`).join('')}</select></label>`;
  const reports = [
    ['#381','Northwind','Trade chat','Repeated offers in one minute','Open'],
    ['#380','Aster','Alliance','Alliance description reported for abusive language','Open'],
    ['#379','Horizon','Message','Suspicious link in a private message','Open'],
    ['#378','Solace','Appeal','Request to review a temporary chat restriction','Open']
  ];
  const support = [
    ['#104','Vela','Sales · Missing delivery','Order #1708 is marked paid, but my balance has not changed.','Open'],
    ['#103','Mira','Other · Gameplay','Can I recall my transport before it arrives?','Under review'],
    ['#102','Kestrel','Privacy · Access','Where can I download a copy of my account data?','Open']
  ];
  const inbox = (rows,heading,action) => section(heading,
    `<div class="toolbar">${chooser('Status',['Open','Under review','Resolved','Declined'])}</div>` +
    list(heading,['Case','Player','Topic','Details','Status'],rows,action,'Review') +
    '<p class="muted" data-empty hidden>No cases match this filter.</p>');
  const locations = colonies.map(([name,g,s,p])=>[name,`[${g}:${s}:${p}]`]);
  const stock = facts(['metal','crystal','deuterium'].map(key=>[t('shell.resource.' + key),
    `${icon(key)} <span data-balance="${key}">${formatNumber(stocks[key])}</span>`]));
  const holdings = Object.values(formats).map(([label,kind,items])=>{
    const values = Object.entries(items).map(([key,[level]])=>[t('gameplay.'+kind+'.'+key),level]);
    const title = kind === 'tech' ? label : 'Talos · ' + label;
    return `<details><summary>${escapeHtml(title)} · ${values.length}</summary>${table(title,['Name',kind === 'unit' ? 'Quantity' : 'Level'],values)}</details>`;
  }).join('');
  const dossier = `<template data-vela>
    <details open><summary>${icon('planet')} Talos [2:146:8] · Homeworld</summary>${stock}</details>
    <details><summary>${icon('galaxy')} Colonies · ${locations.length}</summary>${table('Aurora',['Planet','Coordinates'],locations)}</details>
    ${holdings}
  </template>`;
  const seed = [
    ['14:26','Orion','Support #103','Under review','Checked fleet movement history'],
    ['14:10','Lyra','Solstice','Pre-registration','Launch schedule confirmed'],
    ['13:42','Orion','Aurora','Registration open','Capacity review completed']
  ];
  const editor = `<dialog class="editor practice-editor" aria-labelledby="practice-title">
    <form class="stacked-form">
      <div class="panel-heading"><h2 id="practice-title"></h2><button type="button" class="secondary compact-button" data-dismiss aria-label="Close">${icon('close')}</button></div>
      <div data-context></div>
      <div data-edit class="stacked-form"></div>
      <div data-review hidden></div>
      <p class="field-hint">Practice only. Changes stay in this tab until reload.</p>
      <div class="dialog-actions"><button type="button" class="secondary" data-back>Cancel</button><button type="submit">Review change</button></div>
    </form>
  </dialog>`;
  const bodies = [
    `<nav class="overview-links" aria-label="Shortcuts">${links}</nav>${overview}` +
      section('Aurora · Rank 4', facts([['Player','Vela · Orchid'],['Homeworld','Talos [2:146:8]'],['Points',formatNumber(12845320)]]),
        {action:actButton('profile',players.findIndex(row=>row[0]==='Vela'),'Open player')}),
    section('Aurora · Player directory',
      `<div class="toolbar"><label>Find a player <input data-search type="search" autocomplete="off"></label></div>`+
      list('Sample accounts',['Player','Alliance','Universe','Points','Presence'],players,'profile','Open')+
      '<p class="muted" data-empty hidden>No players found.</p>') + dossier,
    section('Universe directory',list('Universe directory',['Name','State','Players','Speed','Registration'],worlds,'world','Configure')),
    inbox(reports,'Aurora · Reports and appeals','report'),
    inbox(support,'Aurora · Support cases','case'),
    section('Staff activity',table('Recent changes',['Time (UTC)','Staff','Target','Change','Reason'],seed),
      {text:'Every confirmed practice change appears here, newest first.'})
  ];
  // The controller moves this single editor to the body before any view opens.
  bodies[0] += editor;
  return pages.map((page,i)=>[...page,bodies[i]]);
}
