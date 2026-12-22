//! Style sheet of the own-port shell: the player site's rules that the admin
//! pages use.

pub(crate) const CSS: &str = r#"
*:where(:not(dialog)){box-sizing:border-box;margin:0}
:root{color-scheme:dark;--bg:#050912;--surface:#0d1524;--surface-2:#111e32;--line:#21314a;--text:#d8e2f1;--muted:#8391a8;--accent:#58c7ff;--accent-2:#7c6fff;--good:#55d6a7;--warn:#ffbd5b;--danger:#ff6b7a;--radius:12px;font-family:Inter,ui-sans-serif,system-ui,-apple-system,"Segoe UI",sans-serif}
body{background:radial-gradient(circle at 70% -10%,#102c4d 0,transparent 34rem),var(--bg);color:var(--text);min-height:100vh;display:flex;flex-direction:column;line-height:1.5}
a{color:var(--accent);text-decoration:none}a:hover{text-decoration:underline}
button,.button,input,select,textarea{font:inherit}
button,.button{display:inline-flex;align-items:center;justify-content:center;gap:.45rem;background:linear-gradient(135deg,#1677ae,#4a5bd5);color:#fff;border:1px solid #5bb9ee55;padding:.62rem .9rem;cursor:pointer;border-radius:8px;font-weight:700}
button:hover,.button:hover{filter:brightness(1.13);text-decoration:none}button:disabled,.button:disabled,input:disabled{cursor:not-allowed;opacity:.48}
button.secondary,.button.secondary{background:#15233a;border-color:var(--line);color:#c7d5e9}
input,select,textarea{width:100%;background:#09111f;border:1px solid #30415d;color:var(--text);padding:.62rem .7rem;border-radius:7px}
input:focus,select:focus,textarea:focus,button:focus-visible,a:focus-visible{outline:2px solid var(--accent);outline-offset:2px}
header{position:sticky;top:0;z-index:10;background:#07101bea;backdrop-filter:blur(12px);padding:.75rem 1.25rem;display:flex;justify-content:space-between;align-items:center;border-bottom:1px solid var(--line)}
.header-brand a{color:#fff;font-size:1.25rem;font-weight:900;letter-spacing:.12em;text-transform:uppercase}
.header-user{display:flex;gap:.85rem;align-items:center;flex-wrap:wrap}.header-user .username{color:#b8dfff;font-weight:700}.header-user .role{color:var(--muted);font-size:.78rem}
.skip-link{position:fixed;top:-5rem;left:1rem;z-index:100;background:#fff;color:#000;padding:.5rem}.skip-link:focus{top:1rem}
.layout{display:flex;flex:1;min-width:0}
nav{width:220px;flex:0 0 220px;background:#08101df2;padding:1rem .75rem;border-right:1px solid var(--line);overflow-y:auto}
nav ul{list-style:none;padding:0}nav li{margin-bottom:2px}nav a{display:block;padding:.45rem .7rem;color:#9eabc0;border-radius:7px;font-size:.88rem}nav a:hover{background:#17243a;color:#fff;text-decoration:none}nav a.active{background:linear-gradient(90deg,#174c71,#293c75);color:#fff;box-shadow:inset 3px 0 var(--accent)}
nav .nav-section{color:#5e708d;font-size:.68rem;font-weight:800;letter-spacing:.16em;text-transform:uppercase;padding:1rem .7rem .35rem}
main{flex:1;min-width:0;padding:clamp(1rem,3vw,2.25rem);max-width:1500px;margin-inline:auto;width:100%}main>h1{margin-bottom:1.25rem;color:#f1f6ff;font-size:clamp(1.45rem,3vw,2.1rem);letter-spacing:-.035em}
footer{background:#070d17;padding:.65rem 1rem;text-align:center;color:#526077;font-size:.74rem;border-top:1px solid var(--line)}
h2{font-size:1.08rem;color:#f0f5ff}h3{font-size:.95rem;color:#e8f1ff}small{color:var(--muted)}hr{border:0;border-top:1px solid var(--line);margin:1.25rem 0}
.eyebrow{display:block;color:#68bfe8;font-size:.68rem;font-weight:800;letter-spacing:.14em;text-transform:uppercase;margin-bottom:.25rem}
.panel,.notice-card{background:linear-gradient(145deg,#0e1828,#0a1220);border:1px solid var(--line);border-radius:var(--radius);padding:1rem;box-shadow:0 16px 40px #0004}.panel+.panel{margin-top:1rem}
.status-chip{display:inline-flex;width:max-content;border:1px solid #39516f;border-radius:999px;padding:.15rem .45rem;color:#a9dfff;background:#10233a;font-size:.7rem;font-weight:800}.status-chip.ally{color:#a8f5d9;border-color:#27745c}.status-chip.war{color:#ffc0c7;border-color:#843745}
.empty-state{display:flex;align-items:center;justify-content:center;gap:.6rem;min-height:120px;color:var(--muted);padding:1rem;text-align:center}.empty-state.compact{min-height:auto}
.error-page{text-align:center;padding:12vh 1.5rem}.error-page h1{font-size:2rem;margin-bottom:.75rem}
@media(max-width:760px){header{position:static}.header-user .role{display:none}.layout{display:block}nav{width:100%;max-height:none;border-right:0;border-bottom:1px solid var(--line)}nav ul{display:flex;gap:.25rem;overflow-x:auto}nav .nav-section{display:none}nav li{flex:0 0 auto}}
@media(prefers-reduced-motion:reduce){*,*::before,*::after{scroll-behavior:auto!important;animation-duration:.01ms!important;animation-iteration-count:1!important}}
"#;
