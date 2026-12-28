// The page is the entire state of this practice session.
;(() => {
  const dialog = document.querySelector('.practice-editor');
  if (!dialog) return;
  document.body.append(dialog);
  const one = selector => document.querySelector(selector);
  const rows = page => Array.from(one(`[data-view="${page}"] table`).tBodies[0].rows);
  const say = message => { one('.demo-bottom [role="status"]').textContent = message; };
  const form = dialog.querySelector('form');
  const edit = dialog.querySelector('[data-edit]');
  const context = dialog.querySelector('[data-context]');
  const review = dialog.querySelector('[data-review]');
  const back = dialog.querySelector('[data-back]');
  const submit = dialog.querySelector('[type=submit]');
  const history = new Map();
  const field = (label, options, value, required = true) => {
    const wrapper = document.createElement('label');
    wrapper.textContent = label;
    const input = document.createElement(options ? 'select' : 'textarea');
    if (options) options.forEach(text=>input.add(new Option(text,text)));
    else { input.rows = 3; input.maxLength = 2000; }
    input.value = value;
    input.required = required;
    wrapper.append(input);
    edit.append(wrapper);
    return input;
  };
  const line = (box, text) => {
    const p = document.createElement('p');
    p.textContent = text;
    box.append(p);
  };
  const filter = page => {
    const panel = one(`[data-view="${page}"]`);
    const value = panel.querySelector('[data-filter]')?.value;
    const query = panel.querySelector('[data-search]')?.value.trim().toLowerCase();
    const records = rows(page);
    for (const row of records) {
      row.hidden = Boolean((value && row.cells[4].textContent !== value) ||
        (query && !row.cells[0].textContent.toLowerCase().includes(query)));
    }
    panel.querySelector('[data-empty]').hidden = records.some(row=>!row.hidden);
  };
  for (const page of ['reports','support']) {
    one(`[data-view="${page}"] [data-filter]`).addEventListener('change',()=>filter(page));
  }
  one('[data-search]').addEventListener('input',()=>filter('players'));
  function updateWaiting() {
    const open = rows('reports').filter(row=>['Open','Under review'].includes(row.cells[4].textContent));
    const appeals = open.filter(row=>row.cells[2].textContent === 'Appeal').length;
    const waiting = one('[data-waiting]');
    [...waiting.children].forEach((item,i)=>{
      const count = i === 0 ? open.length - appeals : appeals;
      item.hidden = !count;
      item.firstElementChild.textContent = String(count);
      const link = item.querySelector('a');
      if (link) link.textContent = i === 0 ? (count === 1 ? 'report to check' : 'reports to check') : 'appeal to decide';
    });
    let clear = one('[data-clear]');
    if (!clear) {
      clear = document.createElement('p');
      clear.dataset.clear = '';
      clear.textContent = 'All reports and appeals reviewed.';
      waiting.after(clear);
    }
    clear.hidden = open.length > 0;
  }
  one('[data-snapshot]').addEventListener('click',()=>{
    updateWaiting();
    say('Overview updated from practice records.');
  });
  const mode = preview => {
    review.hidden = !preview;
    edit.hidden = preview;
    back.textContent = preview ? 'Back' : 'Cancel';
    submit.textContent = preview ? 'Confirm change' : 'Review change';
    dialog.scrollTop = 0;
  };
  function open(action, id) {
    const page = {profile:'players',world:'universes',report:'reports',case:'support'}[action];
    if (!page) return;
    const row = rows(page)[id];
    const [name, detail, topic, info, state] = [...row.cells].map(cell=>cell.textContent);
    const target = ({report:'Report ',case:'Support '})[action] || '';
    const title = target + name;
    one('#practice-title').textContent = title;
    context.replaceChildren();
    edit.replaceChildren();
    let choice, response, speed;
    if (action === 'profile') {
      line(context, `${topic} · Rank ${Number(id)+1} · ${detail} · ${info} points · ${state}`);
      if (name === 'Vela') context.append(one('[data-vela]').content.cloneNode(true));
      choice = field('Player action',['Add staff note','Issue warning'],'Add staff note');
    } else if (action === 'world') {
      line(context, `${detail} · ${topic} players · ${info} speed · Registration: ${state}`);
      speed = field('Universe speed',['1×','2×','3×','4×','5×','6×','8×'],info);
      choice = field('Registration',detail === 'Scheduled' ? ['Pre-registration','Closed'] : ['Open','Closed'],state);
    } else {
      line(context, `Aurora · ${detail} · ${topic} · ${state}`);
      line(context,info);
      if (action === 'case') line(context,'Updating a case does not issue a refund.');
      choice = field('Status',['Open','Under review','Resolved','Declined'],state);
      response = field('Response to player',null,history.get(row)?.response || '',false);
      const sync = () => { response.required = ['Resolved','Declined'].includes(choice.value); };
      choice.addEventListener('change',sync);
      sync();
    }
    if (history.has(row)) line(context,'Last change: ' + history.get(row).change + ' · ' + history.get(row).reason);
    const reason = field('Staff reason',null,'');
    choice.addEventListener('change',()=>choice.setCustomValidity(''));
    speed?.addEventListener('change',()=>choice.setCustomValidity(''));
    response?.addEventListener('input',()=>choice.setCustomValidity(''));
    for (const input of edit.querySelectorAll('textarea')) {
      input.addEventListener('input',()=>input.setCustomValidity(input.value && !input.value.trim() ? 'Enter a reason or response.' : ''));
    }
    mode(false);
    form.onsubmit = event => {
      event.preventDefault();
      const change = speed ? speed.value + ' · ' + choice.value : choice.value;
      if (review.hidden) {
        if (action !== 'profile' && choice.value === state &&
            (!speed || speed.value === info) && (!response || response.value.trim() === (history.get(row)?.response || ''))) {
          choice.setCustomValidity('Change a setting, status or response before reviewing.');
          choice.reportValidity();
          return;
        }
        review.replaceChildren();
        line(review, title + ' · ' + change);
        if (response?.value.trim()) line(review,'Response: ' + response.value.trim());
        line(review,'Staff reason: ' + reason.value.trim());
        mode(true);
        back.focus();
        return;
      }
      if (speed) row.cells[3].textContent = speed.value;
      if (action !== 'profile') row.cells[4].textContent = choice.value;
      history.set(row,{change,reason:reason.value.trim(),response:response?.value.trim()});
      if (response) filter(page);
      if (action === 'report') updateWaiting();
      const log = one('[data-view="audit"] table');
      const entry = log.tBodies[0].rows[0].cloneNode(true);
      const now = new Date().toISOString().slice(11,16);
      [now,'You',title,change,reason.value.trim()].forEach((text,i)=>entry.cells[i].textContent = text);
      log.tBodies[0].prepend(entry);
      dialog.close();
      say(title + ' · ' + change + ' saved in practice. See Audit log.');
    };
    dialog.showModal();
  }
  back.addEventListener('click',()=>{
    if (review.hidden) dialog.close();
    else { mode(false); edit.querySelector('select').focus(); }
  });
  dialog.querySelector('[data-dismiss]').addEventListener('click',()=>dialog.close());
  document.addEventListener('click',event=>{
    const button = event.target.closest('[data-act]');
    if (button) open(button.dataset.act,button.dataset.id);
  });
  window.addEventListener('hashchange',()=>dialog.close());
})();
