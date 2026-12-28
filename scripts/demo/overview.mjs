export function overview(icon,colonies) {
  return `<section class="planet-hero" aria-label="Planet">
  <img class="demo-orbit" alt="" src="assets/temperate.webp" width="1280" height="480">
  <div class="hero-overlay"><div><h2 data-world>Talos</h2><a href="#galaxy" data-place></a></div>
  <dl class="hero-facts">${[['overview','Planet type'],['fields','Building fields'],['temperature','Temperature'],['planet','Diameter']].map(([key,title])=>`<div>${icon(key)}<dt>${title}</dt><dd data-fact></dd></div>`).join('')}</dl></div></section>
  <div class="play-columns"><div class="play-main">
  <a href="#achievements" class="daily-link"><strong>Daily check-in</strong><span>${icon('darkMatter')} 10</span><span class="daily-state" data-daily>Claim reward ›</span></a>
  <section class="panel"><div class="panel-heading"><h2>Fleet movements</h2><a href="#fleet">Send fleet</a></div><div data-flights></div></section>
  <section class="panel"><div class="panel-heading"><h2>Orders</h2><a href="#buildings">Buildings</a></div><div data-jobs></div></section>
  </div><div class="play-side"><section class="panel"><h2>Production per hour</h2>
  ${['metal','crystal','deuterium'].map(key=>`<p class="demo-rate">${icon(key)} ${key[0].toUpperCase()+key.slice(1)}<strong data-output="${key}"></strong></p>`).join('')}</section>
  <section class="panel"><div class="panel-heading"><h2>Colonies</h2><span class="count-badge">8 / 8</span></div>
  <ul class="colony-list">${colonies.map(([name,...coords],i)=>`<li><button class="colony-choice" data-colony="${i}"><img width="38" height="38" alt="" src="assets/world-${i%6}.webp"><span class="colony-text"><strong>${name}</strong><small>[${coords.join(':')}]</small></span></button></li>`).join('')}</ul></section></div></div>`;
}
