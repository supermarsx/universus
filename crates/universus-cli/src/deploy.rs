//! Installing, updating, and the way back.
//!
//! The site is closed from before the database is stored until everything is healthy.
//! So nobody has played on the new version when it is taken back, and nothing is
//! lost. Once the site was open, the database is never put back by itself.

use std::io::{Read, Write};
use std::net::TcpStream;
use std::time::Duration;

use serde_json::{json, Value};

use crate::compose::{Compose, DOOR, DOOR_PORT};
use crate::engine::{Engine, Kind};
use crate::failure::{at, failed, Code, Failure, Result};
use crate::git::Git;
use crate::place::close_to_others;
use crate::reach::{self, ports_of, Container, Port, Reach};
use crate::run::{go_on, shell, shown, unless_stopped};
use crate::screen::{now_unix, utc};
use crate::settings::{EnvFile, Site};

const REPLACE_SCRIPT: &str = "scripts/deploy/replace-services.sh";
const KEEP_OPTION: &str = "--keep-images";

/// What the migration did to a database that had data.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Change {
    Nothing,
    /// A dump from before is stored.
    Stored,
    /// Changed without one, as `MIGRATE_WITHOUT_BACKUP` says.
    Unprotected,
}

pub fn backups_are_off(env: &EnvFile) -> bool {
    env.filled("BACKUP_ENCRYPTION_RECIPIENT").is_none()
        || env.get("MIGRATE_WITHOUT_BACKUP").as_deref() == Some("yes")
}

impl Change {
    fn read(log: &str) -> Self {
        if log.contains("steps follow without a dump") {
            Self::Unprotected
        } else if log.contains("Stored ") {
            Self::Stored
        } else {
            Self::Nothing
        }
    }

    /// A second start finds nothing to do, and the first change still counts.
    fn or(self, earlier: Self) -> Self {
        if self == Self::Nothing {
            earlier
        } else {
            self
        }
    }

    fn name(self) -> &'static str {
        match self {
            Self::Nothing => "nothing",
            Self::Stored => "stored",
            Self::Unprotected => "unprotected",
        }
    }

    fn named(name: &Value) -> Self {
        match name.as_str() {
            Some("stored") => Self::Stored,
            Some("unprotected") => Self::Unprotected,
            _ => Self::Nothing,
        }
    }
}

#[derive(Debug, Clone, Default)]
pub struct Options {
    pub renew_tokens: bool,
    pub leave_queue: bool,
    /// The version that runs, to go back to. `update` says it; `deploy` finds it out.
    pub from: Option<String>,
    pub by_update: bool,
    /// Set by `update` without `--yes`: its yes did not count for changes of what can be
    /// reached, which only the new version knows.
    pub ask_reach: bool,
}

/// `name:tag` -> `name:before-update`.
fn before_name(image: &str) -> String {
    let (name, _) = image.rsplit_once(':').unwrap_or((image, ""));
    format!("{name}:before-update")
}

/// Data of the old Redis and RabbitMQ. Nothing uses it any more, and nothing here
/// deletes it except `uninstall`.
pub const OLD_VOLUMES: [&str; 2] = ["redis_data", "rabbitmq_data"];

/// Answers one request. The language is chosen as on the site: first the cookie, then
/// what the browser asks for.
const CLOSED_PAGE: &str = r#"set -f
end=$(printf '\r') chosen='' asked='' resume='location.replace(location.origin+location.pathname+location.search)'
read -r request || exit 0
case "$request" in "GET "*) resume='location.reload()' ;; esac
while read -r line; do
    line=${line%"$end"}
    [ -n "$line" ] || break
    case "$line" in
        [Cc]ookie:*universus_lang=*) chosen=${line#*universus_lang=} chosen=${chosen%%;*} ;;
        [Aa]ccept-[Ll]anguage:*) asked=${line#*:} ;;
    esac
done
# The regular asset server is offline. Only these literal request targets
# map to files. Never interpolate a request path into a filesystem path.
assets=/universus-static
file='' mime=image/webp
case "$request" in
    "GET /_update/first-light.webp HTTP/"*) file=art/first-light.webp ;;
    "GET /_update/station.webp HTTP/"*) file=objects/deathstar-256.webp ;;
    "GET /_update/grain.webp HTTP/"*) file=art/button-grain.webp ;;
    "GET /_update/inter.woff2 HTTP/"*) file=fonts/inter.woff2 mime=font/woff2 ;;
    "GET /_update/archivo.woff2 HTTP/"*) file=fonts/archivo.woff2 mime=font/woff2 ;;
    "GET /ready HTTP/"*) printf 'HTTP/1.1 503 Service Unavailable\r\nContent-Length: 0\r\nRetry-After: 10\r\nX-Universus-Update: 1\r\nCache-Control: no-store\r\nConnection: close\r\n\r\n'; exit 0 ;;
esac
if [ -n "$file" ] && [ -f "$assets/$file" ] && [ -r "$assets/$file" ]; then
    printf 'HTTP/1.1 200 OK\r\nContent-Type: %s\r\nContent-Length: %s\r\nX-Content-Type-Options: nosniff\r\nCache-Control: no-store\r\nConnection: close\r\n\r\n' "$mime" "$(wc -c < "$assets/$file")"
    cat "$assets/$file"
    exit 0
fi
art=''
if [ -r "$assets/art/first-light.webp" ]; then
    art='@font-face{font-family:Inter;src:url(/_update/inter.woff2);font-weight:100 900;font-display:swap;size-adjust:97%}
@font-face{font-family:Archivo;src:url(/_update/archivo.woff2);font-weight:100 900;font-stretch:62% 125%;font-display:swap}
:root{--ship:url(/_update/first-light.webp);--station:url(/_update/station.webp);--grain:url(/_update/grain.webp)}'
fi
words() {
    lang=${1%%[-;]*}
    case "$lang" in
        en) title='Game update in progress' text='The game will open automatically in this tab as soon as the update is complete.' next='Next check in' checking='Checking availability…' retry='Check now' ;;
        de) title='Spiel wird aktualisiert' text='Das Spiel öffnet sich automatisch in diesem Tab, sobald das Update abgeschlossen ist.' next='Nächste Prüfung in' checking='Verfügbarkeit wird geprüft…' retry='Jetzt prüfen' ;;
        es) title='Actualización en curso' text='El juego se abrirá automáticamente en esta pestaña cuando termine la actualización.' next='Próxima comprobación en' checking='Comprobando disponibilidad…' retry='Comprobar ahora' ;;
        fr) title='Mise à jour en cours' text='Le jeu s’ouvrira automatiquement dans cet onglet dès que la mise à jour sera terminée.' next='Prochaine vérification dans' checking='Vérification en cours…' retry='Vérifier maintenant' ;;
        it) title='Aggiornamento in corso' text='Il gioco si aprirà automaticamente in questa scheda al termine dell’aggiornamento.' next='Prossimo controllo tra' checking='Verifica della disponibilità…' retry='Verifica ora' ;;
        pt) title='Atualização em curso' text='O jogo abrirá automaticamente neste separador assim que a atualização terminar.' next='Nova verificação em' checking='A verificar a disponibilidade…' retry='Verificar agora' ;;
        *) return 1 ;;
    esac
}
IFS=', '
for each in $chosen $asked en; do ! words "$each" || break; done
page=$(cat <<HTML
<!doctype html>
<html lang="$lang">
<head>
<meta charset="utf-8">
<meta name="viewport" content="width=device-width, initial-scale=1">
<noscript><meta http-equiv="refresh" content="15"></noscript>
<title>Universus · $title</title>
<meta name="robots" content="noindex">
<style>
$art
*{box-sizing:border-box}
[hidden]{display:none!important}
:root{color-scheme:dark;background:#0b0e1c;color:#f7f1e7;font:1rem/1.55 Inter,system-ui,sans-serif}
body{margin:0;min-height:100vh;min-height:100svh;display:grid;align-items:center;
padding:clamp(1rem,6vh,5rem) clamp(1rem,7vw,10rem);position:relative;isolation:isolate}
body:before{content:"";position:fixed;inset:0;z-index:-1;
background:linear-gradient(90deg,#020611ad,transparent 58%),linear-gradient(transparent 62%,#02061182),
var(--ship,none) 26% center/cover no-repeat,radial-gradient(ellipse at 87% 68%,#29426a,#0b0e1c 70%)}
main{width:min(100%,27rem);min-width:0;overflow-wrap:anywhere;padding:clamp(1.1rem,3vw,2rem);
border:1px solid #7888af91;border-top:2px solid #f3a257;border-radius:1.1rem;
box-shadow:0 1.5rem 5rem #0008,inset 0 1px #fff1;
background:linear-gradient(135deg,#2835555e,transparent 58%),var(--grain,none),#101529f5}
.brand{font:650 1.04rem/1.2 Archivo,system-ui,sans-serif;font-stretch:125%;letter-spacing:.025em;
display:flex;align-items:center;gap:.85rem}
.station{width:3.75rem;aspect-ratio:1;border-radius:50%;position:relative;flex:none;
background:var(--station,none) 96% 8%/156% auto no-repeat,radial-gradient(circle at 75% 25%,#bac4de,#465776 36%,#050914 74%);
box-shadow:0 0 1.5rem #78b5ff40,inset 0 0 0 1px #d2e4ff54}
.station:before{content:"";position:absolute;inset:-.24rem;border:1px solid #7888af7a;border-radius:50%;
border-top-color:#ffc793;border-right-color:#f3a257;animation:orbit 12s linear infinite}
.station:after{content:"";position:absolute;inset:56% auto auto 23%;width:14%;aspect-ratio:1;border-radius:50%;
background:radial-gradient(white,#78dfff 15%,#1687ff55 47%,transparent);box-shadow:0 0 .45rem #148aff88;animation:lamp 3.5s ease-in-out infinite alternate}
@keyframes orbit{to{transform:rotate(360deg)}}
@keyframes lamp{from{opacity:.42}to{opacity:.94}}
h1{font-size:clamp(1.72rem,3vw,2.24rem);font-weight:650;letter-spacing:-.043em;line-height:1.12;margin:1.8rem 0 .85rem;text-wrap:balance}
p{margin:0;color:#c5cfe3;text-wrap:pretty}
#status{display:flex;align-items:center;gap:.75rem;margin:1.65rem 0 .85rem;
min-height:3.45rem;padding:.65rem .82rem;border-radius:.68rem;border:1px solid #364363;
background:#0b0e1cba;color:#dbe9fa;font-size:.92rem;font-weight:500;line-height:1.35}
#status svg{flex:none;width:1.4rem;height:1.4rem;transform:rotate(-90deg);color:#ffc793}
.arc{stroke-dasharray:100;stroke-linecap:round;animation:count 10s linear forwards}
#label{flex:1}
#seconds{font-variant-numeric:tabular-nums;white-space:nowrap;font-weight:700;color:#fff}
#seconds:empty{display:none}
.checking .arc{animation:none;stroke-dasharray:28 72}
.checking svg{animation:spin 1s linear infinite}
@keyframes spin{to{transform:rotate(270deg)}}
@keyframes count{from{stroke-dashoffset:100}to{stroke-dashoffset:0}}
button{display:flex;align-items:center;justify-content:center;gap:.55rem;width:100%;min-height:2.9rem;
border:1px solid #ffc793;border-radius:.62rem;background:var(--grain,none),linear-gradient(#ffbd7d,#f3a257);color:#231309;
cursor:pointer;font:650 .96rem/1.3 Inter,system-ui,sans-serif;box-shadow:inset 0 1px #fff4,0 .4rem 1.1rem #02061140}
button span{font-size:1.35rem}
button:hover{background-color:#ffc793;filter:brightness(1.08)}
button:focus-visible{outline:2px solid #ffda99;outline-offset:3px}
button[aria-disabled=true]{cursor:wait;opacity:.72}
@media(max-width:48rem){body{justify-items:center;align-items:end;padding-block-start:min(20svh,12rem)}
body:before{background-position:center,center,53% center,center}}
@media(max-height:36rem){body{padding-block:1rem}main{padding:1rem}.station{width:2.75rem}h1{margin-top:1rem}#status{margin-top:1rem}}
@media(prefers-reduced-motion:reduce){.station:before,.station:after,.arc,.checking svg{animation:none}}
</style>
</head>
<body>
<main>
<div class="brand"><span class="station" aria-hidden="true"></span>Universus</div>
<h1>$title</h1>
<p>$text</p>
<div id="status" hidden data-checking="$checking">
<svg viewBox="0 0 24 24" fill="none" stroke-width="2.4" aria-hidden="true">
<circle cx="12" cy="12" r="9" stroke="rgb(57,78,103)"/><circle class="arc" cx="12" cy="12" r="9" pathLength="100" stroke="currentColor"/>
</svg>
<span id="label" role="status">$next</span><span id="seconds" role="timer">10 s</span></div>
<button id="retry" hidden><span aria-hidden="true">&#8635;</span>$retry</button>
</main>
<script>
const byId=id=>document.getElementById(id);
const line=byId('status'),seconds=byId('seconds'),label=byId('label'),retry=byId('retry'),next=label.textContent;
let deadline=Date.now()+10000, timer, pending=false;
line.hidden=retry.hidden=false;
function tick(){
  const left=Math.ceil((deadline-Date.now())/1000);
  if(left>0){seconds.textContent=left+' s';timer=setTimeout(tick,250)}
  else check();
}
async function check(){
  if(pending)return;
  pending=true;clearTimeout(timer);retry.setAttribute('aria-disabled','true');
  line.classList.add('checking');label.textContent=line.dataset.checking;seconds.textContent='';
  const controller=new AbortController();
  const timeout=setTimeout(()=>controller.abort(),5000);
  try{
    const reply=await fetch('/ready',{cache:'no-store',signal:controller.signal});
    if(reply.ok && (await reply.json()).status==='ok'){$resume;return}
  }catch{}finally{clearTimeout(timeout)}
  pending=false;retry.removeAttribute('aria-disabled');
  line.classList.remove('checking');label.textContent=next;deadline=Date.now()+10000;tick();
}
retry.addEventListener('click',check);
tick();
</script>
</body></html>
HTML
)
printf 'HTTP/1.1 503 Service Unavailable\r\nContent-Type: text/html; charset=utf-8\r\nContent-Length: %s\r\nRetry-After: 10\r\nX-Universus-Update: 1\r\nCache-Control: no-store\r\nConnection: close\r\n\r\n%s' "$(printf %s "$page" | wc -c)" "$page""#;

pub struct Deploy<'a> {
    pub compose: &'a Compose,
}

impl Deploy<'_> {
    fn say(&self, text: impl AsRef<str>) {
        self.compose.runner.screen.step(text);
    }

    fn dry(&self) -> bool {
        self.compose.runner.dry
    }

    fn engine(&self, what: &str, arguments: &[&str]) -> Result<()> {
        self.compose
            .runner
            .act(what, self.compose.program(), arguments)
    }

    // ── The machine ──────────────────────────────────────────────

    pub fn check_machine(&self) -> Result<()> {
        let c = self.compose;
        c.must_be_here()?;
        c.versions()?;
        if c.kind == Kind::Docker {
            let limits = c.look(&[
                "info",
                "--format",
                "{{.MemoryLimit}} {{.CPUCfsQuota}} {{.PidsLimit}}",
            ])?;
            if limits.text.trim() != "true true true" {
                return Err(failed(
                    "Docker cannot limit memory, processors or processes on this machine",
                )
                .next("Switch the memory, cpu and pids controllers of cgroups on"));
            }
        }
        self.check_neighbours()?;
        if let Some(free) = self.free_gb() {
            let least: u64 = c.particulars.or("MIN_FREE_GB", "60").parse().unwrap_or(60);
            if free < least {
                return Err(failed(format!(
                    "only {free} GB are free for {}, less than the {least} GB of MIN_FREE_GB",
                    c.program()
                ))
                .next("Make room, or lower MIN_FREE_GB in .deploy.local/deploy.env"));
            }
        }
        Ok(())
    }

    /// A project of the same name from another directory is somebody else's, and so
    /// is a name that is taken on the network of the proxy.
    pub fn check_neighbours(&self) -> Result<()> {
        let c = self.compose;
        let filter = format!("label=com.docker.compose.project={}", c.project());
        let others = c.look(&[
            "ps",
            "--all",
            "--filter",
            reach::STARTED,
            "--filter",
            &filter,
            "--format",
            "{{.Label \"com.docker.compose.project.working_dir\"}}",
        ])?;
        let here = shown(&c.place.root).to_lowercase().replace('\\', "/");
        for other in others
            .text
            .lines()
            .map(str::trim)
            .filter(|line| !line.is_empty())
        {
            if other.to_lowercase().replace('\\', "/") != here {
                return Err(failed(format!(
                    "an installation {} already runs from {other}",
                    c.project()
                ))
                .next("Go there, or choose another PROJECT"));
            }
        }
        if c.particulars.site() != Site::Proxy {
            return Ok(());
        }
        let network = c.particulars.get("PROXY_NETWORK");
        let proxy = c.particulars.get("PROXY_CONTAINER");
        let alias = c.particulars.get("SITE_ALIAS");
        if !c.exists("network", network) {
            return Err(failed(format!("there is no network {network}"))
                .next("Correct PROXY_NETWORK in .deploy.local/deploy.env"));
        }
        let on_network = format!("network={network}");
        let names = c.look(&["ps", "--filter", &on_network, "--format", "{{.Names}}"])?;
        if !names.text.lines().any(|name| name.trim() == proxy) {
            return Err(failed(format!(
                "no container {proxy} runs on {network}. With a wrong name all players would share one limit for sign-ins"
            ))
            .next("Start the proxy, or correct PROXY_CONTAINER in .deploy.local/deploy.env"));
        }
        let ids = c.look(&["ps", "--quiet", "--filter", &on_network])?.text;
        let mut arguments = vec![
            "inspect", "--format",
            // A container of somebody else may have the project as well: from an image.
            "{{if index .Config.Labels \"com.docker.compose.container-number\"}}{{index .Config.Labels \"com.docker.compose.project\"}}{{else}}-{{end}} {{.Name}}{{range .NetworkSettings.Networks}}{{range .Aliases}} {{.}}{{end}}{{end}}",
        ];
        arguments.extend(ids.split_whitespace());
        let closed = self.closed_name();
        for line in c.look(&arguments)?.text.lines() {
            let mut words = line.split_whitespace();
            let ours = words.next() == Some(c.project()) || line.contains(&closed);
            if !ours && words.any(|word| word.trim_start_matches('/') == alias) {
                return Err(failed(format!("the name {alias} is taken on {network}"))
                    .next("Choose another SITE_ALIAS in .deploy.local/deploy.env"));
            }
        }
        Ok(())
    }

    /// Where the images and volumes are, if that can be seen.
    pub fn free_gb(&self) -> Option<u64> {
        let c = self.compose;
        let format = if c.kind == Kind::Podman {
            "{{.Store.GraphRoot}}"
        } else {
            "{{.DockerRootDir}}"
        };
        let root = c
            .look(&["info", "--format", format])
            .ok()?
            .text
            .trim()
            .to_string();
        let output = if std::path::Path::new(&root).is_dir() {
            c.runner.look("df", &["-Pk", &root]).ok()?
        } else {
            // Docker Desktop: only a container sees that disk.
            c.look(&[
                "run",
                "--rm",
                "--network",
                "none",
                "--pull",
                "never",
                "--entrypoint",
                "df",
                &c.database_image(),
                "-Pk",
                "/",
            ])
            .ok()?
        };
        let kilobytes: u64 = output
            .text
            .lines()
            .nth(1)?
            .split_whitespace()
            .nth(3)?
            .parse()
            .ok()?;
        output.worked.then_some(kilobytes / 1_048_576)
    }

    // ── .env and secrets/ ────────────────────────────────────────

    pub fn check_env(&self, env: &EnvFile) -> Result<()> {
        let project = self.compose.project();
        match env.filled("DEPLOY_PROJECT") {
            Some(made_for) if made_for == project => {}
            Some(other) => {
                return Err(Failure::new(
                    Code::NotSetUp,
                    format!("this .env belongs to the installation {other}, not to {project}"),
                )
                .next("Put the right .env back"))
            }
            // `init --adopt` compared it with what runs, and does not write into it.
            None if self.compose.place.memory()["adopted"] == project => {}
            None => {
                return Err(Failure::new(
                    Code::NotSetUp,
                    "this .env was not made by universus, so it was not touched",
                )
                .next(format!(
                    "If it belongs to this installation, add the line DEPLOY_PROJECT={project}"
                )))
            }
        }
        if backups_are_off(env) {
            return Err(Failure::new(Code::NotSetUp, "backups are switched off in .env, so the database would be changed without one")
                .next("Set BACKUP_ENCRYPTION_RECIPIENT and remove MIGRATE_WITHOUT_BACKUP; see docs/server-admin/backups.md"));
        }
        Ok(())
    }

    fn prebuilt(&self) -> bool {
        self.compose.particulars.get("IMAGE_SOURCE") == "ghcr"
    }

    fn build_tools(&self) -> Result<()> {
        if self.prebuilt() {
            return crate::ghcr::pull(self.compose, [("local-env", self.tools_image())]);
        }
        self.say(
            "Building the tools. The first time this compiles the game, which takes many minutes",
        );
        let jobs = self.build_jobs();
        self.engine(
            "building the tools",
            &[
                "build",
                "-f",
                "crates/Dockerfile.service",
                "--target",
                "local-env",
                "--build-arg",
                &format!("CARGO_BUILD_JOBS={jobs}"),
                "-t",
                &self.tools_image(),
                ".",
            ],
        )
    }

    fn tools_image(&self) -> String {
        format!("{}-local-env", self.compose.project())
    }

    fn build_jobs(&self) -> &str {
        let set = &self.compose.runner.set;
        set.iter()
            .find(|(known, _)| known == "DEPLOY_BUILD_JOBS")
            .map_or("default", |(_, value)| value)
    }

    fn make_secrets(&self) -> Result<()> {
        let c = self.compose;
        if c.place.secrets().exists() {
            return Err(
                Failure::new(Code::NotSetUp, "there is secrets/ but no .env")
                    .next("Put the .env that belongs to it back"),
            );
        }
        if c.has_data() {
            return Err(Failure::new(
                Code::NotSetUp,
                format!(
                    "there is a database (volume {}_postgres_data) but no .env",
                    c.project()
                ),
            )
            .next("Put its .env and secrets/ back; without them nobody can open it"));
        }
        self.build_tools()?;
        let database = c.database_image();
        if self.prebuilt() {
            crate::ghcr::pull(c, [("database", database.clone())])?;
        } else {
            self.engine(
                "building the database",
                &["build", "-t", &database, "database"],
            )?;
        }
        self.say("Making .env and secrets/");
        if self.dry() {
            return Ok(());
        }
        let stage = c
            .place
            .make_private()?
            .join(format!("new.{}", std::process::id()));
        let made = self.fill_stage(&stage, &database);
        let _ = std::fs::remove_dir_all(&stage);
        made?;
        self.say("Made .env and secrets/. Both are private, and git ignores them");
        Ok(())
    }

    fn fill_stage(&self, stage: &std::path::Path, database: &str) -> Result<()> {
        let c = self.compose;
        at(
            "making a directory for the new secrets",
            std::fs::create_dir(stage),
        )?;
        close_to_others(stage, 0o700)?;
        c.once(
            "making the secrets",
            &["-v", &format!("{}:/out", shown(stage)), &self.tools_image()],
        )?;
        let mut recipients = Vec::new();
        for key in ["backup-key", "backup-check-key"] {
            let text = c.once(
                "making a key for the backups",
                &[
                    "--entrypoint",
                    "/opt/universus/database/scripts/backup/keys.sh",
                    database,
                ],
            )?;
            let public = text
                .lines()
                .find_map(|line| line.trim().strip_prefix("# BACKUP_ENCRYPTION_RECIPIENT="))
                .filter(|public| public.starts_with("age1"))
                .ok_or_else(|| failed("the keys of the backups could not be made"))?;
            recipients.push(public.to_string());
            crate::place::write_private(&stage.join("secrets").join(format!("{key}.txt")), &text)?;
        }
        let password = c.once(
            "making a password",
            &[
                "--entrypoint",
                "sh",
                database,
                "-c",
                "od -An -tx1 -N24 /dev/urandom | tr -d ' \\n'",
            ],
        )?;
        if password.len() != 48 {
            return Err(failed("the password for the backups could not be made"));
        }
        let made = at(
            "reading the new settings",
            std::fs::read_to_string(stage.join(".env")),
        )?;
        let mut text = format!(
            "# Made by `universus deploy`. .env.example explains every setting. Names and\n\
             # addresses come from .deploy.local/deploy.env, which wins over this file.\n\
             DEPLOY_PROJECT={}\n\
             BACKUP_ENCRYPTION_RECIPIENT={}\n\
             BACKUP_DATABASE_PASSWORD={password}\n\
             BACKUP_VERIFY_IDENTITY_FILE=./secrets/backup-check-key.txt\n\
             PAYMENTS_LIVE_ENABLED=false\n\
             # On this machine only; `universus staff open` makes the way there.\n\
             ADMIN_SITE_URL=http://localhost:{}\n\
             ADMIN_SITE_SHARED_PORT=false\n",
            c.project(),
            recipients.join(","),
            c.admin_port(),
        );
        // What local-env writes for a stack on one's own machine.
        let not_here = [
            "MIGRATE_WITHOUT_BACKUP",
            "DATABASE_URL",
            "PUBLIC_SITE_URL",
            "REALTIME_ALLOWED_ORIGINS",
        ];
        for line in made.lines().filter(|line| !line.starts_with('#')) {
            if !not_here
                .iter()
                .any(|name| line.split('=').next() == Some(name))
            {
                text.push_str(line);
                text.push('\n');
            }
        }
        if cfg!(unix) {
            let key = stage.join("secrets/backup-check-key.txt");
            let script = "scripts/deploy/protect-secrets.sh";
            c.runner.act_quietly(
                "protecting the check key",
                &shell(&c.runner)?,
                &[script, "--backup", &shown(&key)],
            )?;
        }
        at(
            "moving secrets/",
            std::fs::rename(stage.join("secrets"), c.place.secrets()),
        )?;
        crate::place::write_private(&c.place.env(), &text)
    }

    // ── Images ───────────────────────────────────────────────────

    fn build(&self, config: &Value) -> Result<()> {
        let c = self.compose;
        if self.prebuilt() {
            let images = c.images(config);
            return crate::ghcr::pull(
                c,
                images.iter().map(|(name, image)| {
                    (
                        crate::ghcr::package(name, &config["services"][name]["build"]),
                        image.clone(),
                    )
                }),
            );
        }
        self.say(format!("Building with {} processors", self.build_jobs()));
        if c.kind != Kind::Podman {
            return c.compose_act("building", &["build"]);
        }
        // One after the other, so that all share the layers of the first.
        let mut built = Vec::new();
        for (name, image) in c.images(config) {
            if built.contains(&image) {
                continue;
            }
            let build = &config["services"][&name]["build"];
            let text = |field: &str| build[field].as_str().unwrap_or_default().to_string();
            let context = text("context");
            let file = std::path::Path::new(&context).join(if text("dockerfile").is_empty() {
                "Dockerfile".to_string()
            } else {
                text("dockerfile")
            });
            let mut arguments = vec![
                "build".to_string(),
                "-f".to_string(),
                shown(&file),
                "-t".to_string(),
                image.clone(),
            ];
            if !text("target").is_empty() {
                arguments.extend(["--target".to_string(), text("target")]);
            }
            for (name, value) in build["args"].as_object().into_iter().flatten() {
                let value = value
                    .as_str()
                    .map_or_else(|| value.to_string(), str::to_string);
                arguments.extend(["--build-arg".to_string(), format!("{name}={value}")]);
            }
            arguments.push(context);
            let arguments: Vec<&str> = arguments.iter().map(String::as_str).collect();
            self.engine(&format!("building {name}"), &arguments)?;
            built.push(image);
        }
        Ok(())
    }

    /// Gives the images that run now a second name, so that they can come back.
    fn keep_images(&self, config: &Value) -> Result<bool> {
        let c = self.compose;
        let mut kept = false;
        let mut done = Vec::new();
        for (service, image) in c.images(config) {
            if done.contains(&image) {
                continue;
            }
            let label = format!("label=com.docker.compose.service={service}");
            let project = format!("label=com.docker.compose.project={}", c.project());
            let container = c
                .look(&[
                    "ps",
                    "--all",
                    "--quiet",
                    "--filter",
                    reach::STARTED,
                    "--filter",
                    &project,
                    "--filter",
                    &label,
                    "--filter",
                    "label=com.docker.compose.oneoff=False",
                ])?
                .text;
            let id = match container.split_whitespace().next() {
                Some(id) => Some(
                    c.look(&["inspect", "--format", "{{.Image}}", id])?
                        .text
                        .trim()
                        .to_string(),
                ),
                None => c.image_id(&image),
            };
            let Some(id) = id.filter(|id| !id.is_empty()) else {
                continue;
            };
            let name = before_name(&image);
            let old = c.image_id(&name);
            self.engine("keeping an image", &["tag", &id, &name])?;
            if let Some(old) = old.filter(|old| *old != id && !self.dry()) {
                self.forget_image(&old);
            }
            done.push(image);
            kept = true;
        }
        Ok(kept)
    }

    /// Only an image that has no name any more. The engine refuses if anybody uses it.
    fn forget_image(&self, id: &str) {
        let c = self.compose;
        let names = c.look(&["image", "inspect", "--format", "{{len .RepoTags}}", id]);
        if names.is_ok_and(|names| names.worked && names.text.trim() == "0") {
            let _ = c.look(&["image", "rm", id]);
        }
    }

    fn put_images_back(&self, config: &Value) -> Result<()> {
        let c = self.compose;
        let mut done = Vec::new();
        for (_, image) in c.images(config) {
            let before = before_name(&image);
            if !done.contains(&image) && c.image_id(&before).is_some() {
                self.engine("putting an image back", &["tag", &before, &image])?;
                done.push(image);
            }
        }
        if done.is_empty() && !self.dry() {
            return Err(
                failed("the images of the version before are not there any more")
                    .next("Check that version out with git, and run: universus deploy"),
            );
        }
        Ok(())
    }

    // ── Closed ───────────────────────────────────────────────────

    fn closed_name(&self) -> String {
        format!("{}-closed", self.compose.project())
    }

    /// Players read that the game comes back, instead of an error of the proxy.
    fn show_closed_page(&self) -> Result<()> {
        let c = self.compose;
        self.hide_closed_page()?;
        let name = self.closed_name();
        let mut arguments = vec![
            "run",
            "--detach",
            "--name",
            &name,
            "--restart",
            "unless-stopped",
            "--read-only",
            "--cap-drop",
            "ALL",
            "--memory",
            "64m",
            "--pids-limit",
            "64",
            "--user",
            "postgres",
        ];
        // The page stands wherever the site does: at every port, and under every name.
        let published: Vec<String> = match c.particulars.ports() {
            _ if c.particulars.site() == Site::Proxy => Vec::new(),
            Some(ports) => ports_of(&ports, DOOR)
                .filter(|port| port.inside == DOOR_PORT)
                .map(Port::binding)
                .collect(),
            None => vec![format!("127.0.0.1:{}:{DOOR_PORT}", c.web_port())],
        };
        for binding in &published {
            arguments.extend(["-p", binding]);
        }
        let mut names = std::collections::BTreeMap::new();
        if c.particulars.site() == Site::Proxy {
            arguments.extend([
                "--network",
                c.particulars.get("PROXY_NETWORK"),
                "--network-alias",
                c.particulars.get("SITE_ALIAS"),
            ]);
        } else if !self.dry() {
            names = reach::names_of(&c.config()?, c.project(), DOOR);
        }
        let image = c.database_image();
        let port = DOOR_PORT.to_string();
        // Keep artwork out of the command line (which has a tight size limit).
        // Only the public asset tree is exposed, never the project or settings.
        let public = c.place.root.join("crates/app-web-frontend/static");
        let mount = format!(
            "type=bind,src={},dst=/universus-static,readonly",
            shown(&public)
        );
        let mount_index = arguments.len();
        let with_art = public.is_dir() && !shown(&public).contains(',');
        if with_art {
            arguments.extend(["--mount", &mount]);
        }
        arguments.extend([
            "--entrypoint",
            "nc",
            &image,
            "-lk",
            "-p",
            &port,
            "-e",
            "/bin/sh",
            "-c",
            CLOSED_PAGE,
        ]);
        if self.dry() {
            c.runner
                .screen
                .say("   would show players a page that the game comes back");
            return Ok(());
        }
        // Without the page the game is closed as well.
        let mut shown = c.look(&arguments)?;
        if with_art && !shown.worked {
            // A remote engine may not have the same checkout path. The
            // self-contained page still needs to answer during the update.
            self.hide_closed_page()?;
            arguments.drain(mount_index..mount_index + 2);
            shown = c.look(&arguments)?;
        }
        for (network, names) in &names {
            if !shown.worked {
                break;
            }
            let mut join = vec!["network", "connect"];
            for name in names {
                join.extend(["--alias", name]);
            }
            join.extend([network.as_str(), name.as_str()]);
            shown = c.look(&join)?;
        }
        if !shown.worked {
            c.runner.screen.say(format!(
                "NOTE: players see an error of the proxy instead of a page: {}",
                shown.why()
            ));
            self.hide_closed_page()?;
        }
        Ok(())
    }

    fn hide_closed_page(&self) -> Result<()> {
        let name = self.closed_name();
        if !self.dry() && self.compose.exists("container", &name) {
            self.compose.look(&["rm", "--force", &name])?;
        }
        Ok(())
    }

    /// Whether players see the page that says that the game comes back.
    pub fn is_closed(&self) -> bool {
        self.compose.exists("container", &self.closed_name())
    }

    /// After a restore, or after one that left the databases as they were.
    pub fn start_and_open(&self) -> Result<()> {
        self.say("Starting");
        self.start_inside()?;
        self.open()?;
        if self.dry() {
            return Ok(());
        }
        self.compose
            .place
            .remember(|memory| memory["restore"] = Value::Null)
    }

    pub fn close(&self) -> Result<()> {
        self.say("Closing the site and stopping the game. Its data stays");
        self.compose
            .compose_act("stopping the old version", &["down", "--remove-orphans"])?;
        self.show_closed_page()
    }

    /// Everything but the door for the players.
    fn start_inside(&self) -> Result<()> {
        let services = self.compose.running_services()?;
        let mut arguments = vec!["up", "-d", "--no-build", "--wait", "--wait-timeout", "1200"];
        arguments.extend(
            services
                .iter()
                .map(String::as_str)
                .filter(|name| *name != DOOR),
        );
        self.compose.compose_act("starting", &arguments)
    }

    fn open(&self) -> Result<()> {
        self.say("Everything is healthy. Opening the site");
        self.hide_closed_page()?;
        self.compose.compose_act(
            "opening the site",
            &[
                "up",
                "-d",
                "--no-build",
                "--no-deps",
                "--wait",
                "--wait-timeout",
                "300",
                DOOR,
            ],
        )
    }

    /// The site as the proxy sees it.
    pub fn ask_site(&self) -> Result<()> {
        let c = self.compose;
        if self.dry() {
            return Ok(());
        }
        let worked = if c.particulars.site() == Site::Proxy {
            let address = format!(
                "http://{}:{DOOR_PORT}/ready",
                c.particulars.get("SITE_ALIAS")
            );
            c.look(&[
                "run",
                "--rm",
                "--network",
                c.particulars.get("PROXY_NETWORK"),
                "--entrypoint",
                "wget",
                &c.database_image(),
                "-q",
                "-T",
                "10",
                "-O",
                "/dev/null",
                &address,
            ])?
            .worked
        } else {
            match c.door(DOOR, DOOR_PORT) {
                Some((address, port)) => answers_at(&address, port, "/ready"),
                // Only a proxy on its network reaches it. Its own check has passed.
                None => true,
            }
        };
        if worked {
            Ok(())
        } else {
            Err(failed("the site does not answer").next(format!("Run: universus logs {DOOR}")))
        }
    }

    /// Only what was said since this run began: the container of the last update may
    /// still be there, and its dump is much too old to be put back.
    fn database_change(&self) -> Change {
        let since = self.compose.place.memory()["under_way"]["since"]
            .as_i64()
            .unwrap_or_else(now_unix);
        let since = utc(since);
        let log = self.compose.compose_look(&[
            "logs",
            "--no-color",
            "--no-log-prefix",
            "--since",
            &since,
            "database-migrate",
        ]);
        log.map_or(Change::Nothing, |log| Change::read(&log.text))
    }

    /// What a run did that did not come to its end. If it could not note that, the log
    /// still says it, once the migration does not go on any more.
    fn change_of_last_run(&self, memory: &Value) -> Change {
        let noted = if memory["under_way"]["step"] == "open" {
            &memory["before"]["database"]
        } else {
            &memory["under_way"]["database"]
        };
        if !noted.is_null() {
            return Change::named(noted);
        }
        if !self.dry() {
            let _ = self.compose.compose_look(&["stop", "database-migrate"]);
        }
        self.database_change()
    }

    // ── Putting a version in place ───────────────────────────────

    fn note(&self, step: &str, options: &Options) -> Result<()> {
        if self.dry() {
            return Ok(());
        }
        let command = if options.by_update {
            "update"
        } else {
            "deploy"
        };
        self.compose.place.remember(|memory| {
            let since = memory["under_way"]["since"]
                .as_i64()
                .unwrap_or_else(now_unix);
            let from = match &memory["under_way"]["from"] {
                Value::Null => json!(options.from),
                known => known.clone(),
            };
            let database = memory["under_way"]["database"].clone();
            let same = memory["under_way"]["same"].clone();
            memory["under_way"] = json!({
                "command": command, "step": step, "from": from, "since": since,
                "database": database, "same": same,
            });
        })
    }

    /// Names every change of what can be reached from outside, before anything is
    /// touched, and goes on only after a yes.
    fn confirm_reach(&self, options: &Options) -> Result<()> {
        let c = self.compose;
        let memory = c.place.memory();
        let after = reach::of_config(&c.config()?, c.project(), &c.running_services()?);
        let label = format!("project={}", c.project());
        let found = reach::containers(&c.runner, c.program(), &label)?;
        let all: Vec<Container> = found
            .iter()
            .map(Container)
            .filter(|one| !one.is_extra())
            .collect();
        // Without containers, or with only some after a run that stopped, the last yes
        // counts.
        let noted = memory["reach"].as_array().map(|lines| {
            let lines = lines.iter().filter_map(Value::as_str);
            lines.map(str::to_string).collect::<Reach>()
        });
        let half_way = matches!(memory["under_way"]["step"].as_str(), Some("start" | "open"));
        let before = match noted {
            Some(noted) if half_way || all.is_empty() => Some(noted),
            _ if all.is_empty() => None,
            _ => Some(reach::of_running(&all)),
        };
        let changes = before.map_or_else(Vec::new, |before| reach::changes(&before, &after));
        if !changes.is_empty() {
            let mut screen = c.runner.screen.clone();
            screen.say("This changes what can be reached from outside of the installation:");
            for change in &changes {
                screen.say(format!("  {change}"));
            }
            if self.dry() {
                return Ok(());
            }
            // `update` said yes to the update, but nobody has seen this list yet.
            screen.yes = screen.yes && !options.ask_reach;
            screen.confirm("A proxy or a program may need what goes. Go on?")?;
        }
        if self.dry() {
            return Ok(());
        }
        c.place.remember(|memory| memory["reach"] = json!(after))
    }

    pub fn deploy(&self, options: &Options) -> Result<Value> {
        let c = self.compose;
        let git = Git::new(&c.runner);
        self.say("Checking the machine");
        self.check_machine()?;
        c.place.make_private()?;
        if c.place.memory()["restore"].is_object() {
            return Err(failed("a restore did not come to its end")
                .next("universus backup restore --continue goes on. If it left the databases unchanged, universus start opens the game as it was"));
        }
        let mut made_now = false;
        match EnvFile::read(&c.place.env())? {
            Some(env) => {
                self.check_env(&env)?;
                self.confirm_reach(options)?;
                close_to_others(&c.place.env(), 0o600)?;
                if options.renew_tokens {
                    self.renew_tokens()?;
                }
            }
            None => {
                self.make_secrets()?;
                made_now = true;
            }
        }
        if made_now && self.dry() {
            c.runner.screen.say(if self.prebuilt() {
                "   would then pull, start and check every service"
            } else {
                "   would then build, start and check every service"
            });
            return Ok(json!({ "ok": true, "dryRun": true }));
        }
        c.check_config()?;
        let config = c.config()?;
        let missing = missing_certificates(&config);
        if !missing.is_empty() {
            return Err(failed(format!(
                "TLS inside the installation is on, but these files are missing: {}. Nothing was touched",
                missing.join(", ")
            ))
            .next("Make them with scripts/deploy/internal-tls.sh and ca.key, as docs/server-admin/keys.md says"));
        }

        // After a run that stopped half way the images from before are kept already.
        let memory = c.place.memory();
        let stopped_at = memory["under_way"]["step"].as_str();
        let half_way = matches!(stopped_at, Some("start" | "open"));
        // What that run did to the database counts as well, or the way back would
        // start old programs on a new database.
        let mut earlier = Change::Nothing;
        if half_way {
            if memory["under_way"]["command"] == "rollback" {
                return Err(failed("going back did not come to its end")
                    .next("Run universus rollback once more; it goes on where it stopped"));
            }
            self.say("Going on with a run that stopped half way");
            earlier = self.change_of_last_run(&memory);
            if !self.dry() {
                c.place
                    .remember(|memory| memory["under_way"]["database"] = json!(earlier.name()))?;
            }
        }
        // The same version once more, for example after a change of the settings: the
        // way back still leads to the one before.
        let same = if memory["under_way"].is_null() {
            memory["version"].is_string() && memory["version"].as_str() == git.head().as_deref()
        } else {
            memory["under_way"]["same"] == true
        };
        if !same && !half_way && c.has_data() {
            // An update that fails goes back by itself, and that needs the room.
            self.room_for_a_way_back("the update could not go back by itself if it failed")?;
        }
        // In a run that got as far as opening the site, players may be in.
        let by_itself = !same && stopped_at != Some("open");
        let mut options = options.clone();
        if by_itself && options.from.is_none() && c.has_data() {
            options.from = self.version_before(&memory, &git);
            self.say_what_goes_back(&options, &git);
        }
        let options = &options;
        self.note(if half_way { "start" } else { "build" }, options)?;
        if !self.dry() {
            c.place
                .remember(|memory| memory["under_way"]["same"] = json!(same))?;
        }
        // Without data this is the first time, and there is nothing to go back to.
        let had_version = !same && c.has_data() && (half_way || self.keep_images(&config)?);
        // Half way the containers may be new ones, and the old images have their names.
        let named = if half_way {
            Ok(())
        } else {
            self.keep_old_services()
        };
        let prepared = named
            .and_then(|()| self.build(&config))
            .and_then(|()| self.replace_old_services(options));
        if let Err(failure) = prepared {
            // Also when only a part of the old cache and broker was replaced.
            let closed = half_way || c.place.memory()["under_way"]["step"] == "start";
            let goes_back = by_itself && had_version && failure.code != Code::Interrupted;
            return Err(if closed && goes_back {
                self.back_by_itself(failure, options, &config, earlier)
            } else if closed {
                self.still_closed(failure)
            } else {
                self.undo_build(had_version.then_some(&config), options, failure)
            });
        }

        self.note("start", options)?;
        let started = self.close().and_then(|()| {
            self.say("Starting. A database with data is stored before it is changed");
            self.start_inside()
        });
        if let Err(failure) = started {
            return Err(self.after_a_failed_start(
                failure,
                options,
                &config,
                earlier,
                had_version,
                by_itself,
            ));
        }
        let change = self.database_change().or(earlier);

        // From here on players may be in, so the database only goes back when somebody
        // decides that.
        let before = c.place.memory()["version"].clone();
        self.note("open", options)?;
        let now = git.head();
        if !self.dry() {
            let was_open = stopped_at == Some("open");
            c.place.remember(|memory| {
                let from = match &memory["under_way"]["from"] {
                    Value::Null => before,
                    known => known.clone(),
                };
                if had_version && !was_open {
                    memory["before"] =
                        json!({ "version": from, "database": change.name(), "opened": now_unix() });
                } else if change != Change::Nothing && memory["before"].is_object() {
                    memory["before"]["database"] = json!(change.name());
                }
                memory["version"] = json!(now);
            })?;
        }
        self.open()
            .and_then(|()| self.ask_site())
            .map_err(|failure| {
                let next =
                    "Look at the log; universus deploy tries again, universus rollback goes back";
                failure.next(next)
            })?;
        if !self.dry() {
            let replaced = config["services"]["redis"].is_null()
                && OLD_VOLUMES
                    .iter()
                    .any(|name| c.exists("volume", &format!("{}_{name}", c.project())));
            c.place.remember(|memory| {
                memory["under_way"] = Value::Null;
                // For `doctor`, which names them later.
                if replaced && memory["old_services"].is_null() {
                    memory["old_services"] =
                        json!({ "since": now_unix(), "events_left": options.leave_queue });
                }
            })?;
        }
        self.closing_words(made_now);
        Ok(json!({
            "ok": true,
            "dryRun": self.dry(),
            "version": now,
            "database": change.name(),
            "site": c.site_url(),
        }))
    }

    fn bash(&self) -> Result<String> {
        if cfg!(windows) {
            shell(&self.compose.runner)
        } else {
            Ok("bash".to_string())
        }
    }

    /// Redis and RabbitMQ are not in the new files, so `keep_images` does not see their
    /// images, and a build can make the engine delete them while they still run. The
    /// script gives each a second name that ends in -before-valkey. Only staff remove
    /// those names.
    fn keep_old_services(&self) -> Result<()> {
        let c = self.compose;
        let text = std::fs::read_to_string(c.place.root.join(REPLACE_SCRIPT)).unwrap_or_default();
        // An older one would hand the unknown word on to Compose.
        if !text.contains(KEEP_OPTION) {
            return Ok(());
        }
        c.runner
            .act(
                "keeping the images of the old cache and broker",
                &self.bash()?,
                &[REPLACE_SCRIPT, KEEP_OPTION],
            )
            .map_err(|failure| {
                failure.next("Nothing was built, because the way back would be lost. Correct what is named above, then run it again")
            })
    }

    /// The one update that replaces Redis and RabbitMQ. The script knows whether there
    /// is anything to do.
    fn replace_old_services(&self, options: &Options) -> Result<()> {
        let c = self.compose;
        if !c.place.root.join(REPLACE_SCRIPT).is_file() {
            return Ok(());
        }
        let bash = self.bash()?;
        let mut arguments = vec![REPLACE_SCRIPT];
        if options.leave_queue {
            arguments.push("--leave-queue-behind");
        }
        if self.dry() {
            c.runner.show(&bash, &arguments);
            return Ok(());
        }
        let code = c.runner.code_of(&bash, &arguments);
        if matches!(&code, Ok(2))
            || code
                .as_ref()
                .is_err_and(|one| one.code == Code::Interrupted)
        {
            // Neither the old state nor the new one, so nothing may be undone here.
            go_on();
            self.note("start", options)?;
        }
        match code? {
            0 => Ok(()),
            3 => Err(failed(
                "usage events still wait in the old broker, see above; the old version runs on",
            )
            .next(
                "Try again later. Or add --leave-queue-behind: those events are then not stored",
            )),
            2 => Err(failed(
                "the old cache and broker were replaced only in part. No data was deleted",
            )),
            _ => Err(failed(
                "the old cache and broker were not replaced, see above; the old version runs on",
            )),
        }
    }

    /// Nothing was stopped yet: the old version runs on, under its own names again.
    /// `kept`: the configuration, if images from before are kept.
    fn undo_build(&self, kept: Option<&Value>, options: &Options, failure: Failure) -> Failure {
        if self.dry() {
            return failure;
        }
        go_on();
        let c = self.compose;
        let undone = (|| {
            if let Some(config) = kept {
                self.put_images_back(config)?;
            }
            // Somebody who stops a deploy still wants the version that is checked out.
            let git = Git::new(&c.runner);
            let stays =
                !options.by_update && (failure.code == Code::Interrupted || git.has_own_work());
            if let Some(from) = options.from.as_ref().filter(|_| !stays) {
                if git.head().as_ref() != Some(from) {
                    git.back_to(from)?;
                    if !options.by_update {
                        c.runner.screen.say(format!(
                            "The checkout is back at {}; `git pull` gets the new version again",
                            git.describe(from)
                        ));
                    }
                }
            }
            c.place.remember(|memory| memory["under_way"] = Value::Null)
        })();
        match undone {
            Ok(()) => Failure {
                message: format!(
                    "{}. Nothing was changed; what ran before runs on",
                    failure.message
                ),
                ..failure
            },
            Err(also) => failed(format!("{}. Then also: {}", failure.message, also.message))
                .next("Run: universus rollback"),
        }
    }

    fn still_closed(&self, failure: Failure) -> Failure {
        go_on();
        Failure {
            message: format!(
                "{}. The site is closed, and the data is safe",
                failure.message
            ),
            next: Some(
                "universus deploy goes on, universus rollback goes back to the version before"
                    .to_string(),
            ),
            ..failure
        }
    }

    fn after_a_failed_start(
        &self,
        failure: Failure,
        options: &Options,
        config: &Value,
        earlier: Change,
        had_version: bool,
        by_itself: bool,
    ) -> Failure {
        if self.dry() {
            return failure;
        }
        go_on();
        if failure.code == Code::Interrupted {
            // The migration may still be at work, so what it did is asked for later.
            return self.still_closed(failure);
        }
        let change = self.database_change().or(earlier);
        let _ = self.compose.place.remember(|memory| {
            memory["under_way"]["database"] = json!(change.name());
        });
        let reasons = self.show_what_failed();
        let failure = Failure {
            message: format!(
                "the new version did not start: {}",
                if reasons.is_empty() {
                    failure.message
                } else {
                    reasons.join("; ")
                }
            ),
            ..failure
        };
        if !had_version {
            return failure.next("Correct what the log names, then run: universus deploy");
        }
        if !by_itself {
            return self.still_closed(failure);
        }
        self.back_by_itself(failure, options, config, change)
    }

    /// Nobody has played since the site closed, so nothing is lost.
    fn back_by_itself(
        &self,
        failure: Failure,
        options: &Options,
        config: &Value,
        change: Change,
    ) -> Failure {
        self.compose
            .runner
            .screen
            .step("The new version did not start. Going back");
        match self.go_back(options.from.as_deref(), change, None, config) {
            Ok(()) => Failure::new(
                Code::WentBack,
                format!(
                    "{}. The version before runs again, and nothing was lost",
                    failure.message
                ),
            )
            .next(failure.next.unwrap_or_else(|| {
                "The log above says why. universus doctor may know more".to_string()
            })),
            Err(also) => {
                let next = also
                    .next
                    .unwrap_or_else(|| "universus rollback tries again".to_string());
                failed(format!(
                    "{}\nGoing back did not work either: {}\nThe site is closed, and the data is safe",
                    failure.message, also.message
                ))
                .next(next)
            }
        }
    }

    /// The version that runs: as noted, or what was checked out when its containers were
    /// made, for one that was installed without this command.
    fn version_before(&self, memory: &Value, git: &Git) -> Option<String> {
        let c = self.compose;
        for noted in [&memory["under_way"]["from"], &memory["version"]] {
            if let Some(commit) = noted.as_str().and_then(|name| git.commit(name)) {
                return Some(commit);
            }
        }
        let output = c
            .look(&[
                "ps",
                "--all",
                "--filter",
                reach::STARTED,
                "--filter",
                &format!("label=com.docker.compose.project={}", c.project()),
                "--filter",
                &format!("label=com.docker.compose.service={DOOR}"),
                "--format",
                "{{.CreatedAt}}",
            ])
            .ok()?;
        git.checked_out_at(created_at(output.text.lines().next()?)?)
    }

    fn say_what_goes_back(&self, options: &Options, git: &Git) {
        let screen = &self.compose.runner.screen;
        let Some(from) = &options.from else {
            screen.say("NOTE: nobody knows which version runs now. If the new one fails, programs and database go back, but not the files of this folder");
            return;
        };
        screen.say(format!("Runs now:  {}", git.describe(from)));
        if git.head().as_ref() != Some(from) && git.has_own_work() {
            screen.say("NOTE: this folder has changes of your own. If the new version fails, programs and database go back, but not the files of this folder");
        }
    }

    /// Shows the logs, and gives a short reason for each.
    fn show_what_failed(&self) -> Vec<String> {
        let mut reasons = Vec::new();
        let c = self.compose;
        let services = c.services().unwrap_or_default();
        for service in services
            .iter()
            .filter(|service| !service.is_well() && service.state != "created")
        {
            c.runner.screen.say(format!(
                "-- {} is {} {}",
                service.name, service.state, service.health
            ));
            if let Ok(log) = c.compose_look(&[
                "logs",
                "--no-color",
                "--no-log-prefix",
                "--tail",
                "20",
                &service.name,
            ]) {
                c.runner.screen.say(log.text.trim_end());
                let said = log.text.lines().rev().find(|line| {
                    let line = line.to_lowercase();
                    line.contains("error") || line.contains("fatal")
                });
                let state = if service.health == "unhealthy" {
                    "never became healthy".to_string()
                } else {
                    format!("ended ({})", service.state)
                };
                reasons.push(match said {
                    Some(said) => format!("{} {state}: {}", service.name, said.trim()),
                    None => format!("{} {state}", service.name),
                });
            }
        }
        reasons
    }

    // ── The way back ─────────────────────────────────────────────

    /// `from`: the commit to go back to. The site stays closed until it is through.
    fn go_back(
        &self,
        from: Option<&str>,
        change: Change,
        identity: Option<&str>,
        config: &Value,
    ) -> Result<()> {
        let c = self.compose;
        if change == Change::Unprotected {
            return Err(
                failed("the database was changed without a dump, so it cannot go back")
                    .next("Correct the fault and run: universus deploy"),
            );
        }
        // Noted first, so that a second try goes on where this one stopped.
        let rolled_back = c.place.memory()["under_way"]["rolled_back"] == true;
        if !self.dry() {
            c.place.remember(|memory| {
                memory["under_way"] = json!({
                    "command": "rollback", "step": "start", "from": from, "since": now_unix(),
                    "database": change.name(), "rolled_back": rolled_back,
                });
            })?;
        }
        self.close()?;
        self.put_images_back(config)?;
        let git = Git::new(&c.runner);
        match from {
            Some(from) if git.head().as_deref() != Some(from) && git.has_own_work() => {
                c.runner.screen.say(format!(
                    "NOTE: this folder has changes of your own, so its files stay as they are: {}. Programs and database go back to {}",
                    git.describe("HEAD"),
                    git.describe(from)
                ));
            }
            Some(from) => {
                self.say(format!("Going back to {}", git.describe(from)));
                git.back_to(from)?;
            }
            None => c.runner.screen.say(
                "NOTE: nobody knows which version ran before, so the files of this folder stay as they are. Programs and database go back",
            ),
        }
        // The files of that version may name other services.
        let old = Compose::new(
            c.runner.clone(),
            c.kind,
            c.place.clone(),
            c.particulars.clone(),
        )?;
        let old = Deploy { compose: &old };
        if change == Change::Stored {
            let key = match identity {
                Some(path) => path.to_string(),
                None => old.check_key()?,
            };
            if !rolled_back {
                old.say("Putting the database back as it was before the update");
                old.recover(&["rollback", "--identity", &key]).map_err(|failure| {
                    failure.next("The reason is above. If a database of an earlier rollback is in the way: universus backup clean. Then universus rollback goes on. Players see the page that says that the game comes back")
                })?;
                if !self.dry() {
                    c.place
                        .remember(|memory| memory["under_way"]["rolled_back"] = json!(true))?;
                }
            }
            old.recover(&["settle"])?;
            old.recover(&["release"])?;
            if !self.dry() {
                c.place
                    .remember(|memory| memory["old_database_kept"] = json!(true))?;
            }
        }
        old.say("Starting the version before");
        old.start_inside()?;
        old.open()?;
        old.ask_site()?;
        if !self.dry() {
            let version = from.map(str::to_string);
            c.place.remember(|memory| {
                memory["under_way"] = Value::Null;
                memory["before"] = Value::Null;
                memory["reach"] = Value::Null;
                // That version may use the old volumes again.
                memory["old_services"] = Value::Null;
                memory["version"] = json!(version);
            })?;
        }
        Ok(())
    }

    /// The check key opens every backup and is on the server, so the way back does not
    /// have to wait for the key in the safe.
    fn check_key(&self) -> Result<String> {
        let env = EnvFile::read(&self.compose.place.env())?;
        env.and_then(|env| env.filled("BACKUP_VERIFY_IDENTITY_FILE"))
            .map(|name| self.compose.place.root.join(name))
            .filter(|path| crate::compose::is_filled(path))
            .map(|path| shown(&path))
            .ok_or_else(|| {
                failed("the dump cannot be opened: there is no check key on this machine").next(
                    "Bring your private key here, then run: universus rollback --identity FILE",
                )
            })
    }

    /// A rollback keeps the database that it replaces under one name, so there is no
    /// second one while the first is kept. Asked before anything is stopped.
    fn room_for_a_way_back(&self, what: &str) -> Result<()> {
        let c = self.compose;
        let mut asked = false;
        let mut kept = false;
        for service in c.services()? {
            if !service.name.starts_with("database")
                || service.name.ends_with("migrate")
                || service.state != "running"
            {
                continue;
            }
            let question = r#"psql -X -At -U "$POSTGRES_USER" -d postgres -c "SELECT count(*) FROM pg_database WHERE datname LIKE '%\_before\_rollback'""#;
            let answer = c.compose_look(&["exec", "-T", &service.name, "sh", "-c", question])?;
            if answer.worked {
                asked = true;
                kept |= answer.text.trim() != "0";
            }
        }
        if kept || (!asked && c.place.memory()["old_database_kept"] == true) {
            return Err(failed(format!(
                "the database from before an earlier rollback is still kept, so {what}. Nothing was touched"
            ))
            .next("If you do not need it any more: universus backup clean. Then run this again"));
        }
        Ok(())
    }

    pub fn recover(&self, arguments: &[&str]) -> Result<()> {
        let runner = &self.compose.runner;
        let mut all = vec!["scripts/backup/recover.sh"];
        all.extend(arguments);
        runner.act(
            &format!("recover.sh {}", arguments[0]),
            &shell(runner)?,
            &all,
        )
    }

    pub fn rollback(
        &self,
        version: Option<&str>,
        with_database: bool,
        identity: Option<&str>,
    ) -> Result<Value> {
        let c = self.compose;
        let screen = &c.runner.screen;
        let git = Git::new(&c.runner);
        c.must_be_here()?;
        let memory = c.place.memory();
        let under_way = &memory["under_way"];
        // The version that ran before was only being started anew, so "before" is still
        // the one of the last update, and people have played since that.
        let same = under_way["same"] == true;
        // A run that never opened the site: nobody has played since.
        let closed = under_way["step"] == "start" && !same;
        let before = if under_way.is_null() || same {
            &memory["before"]
        } else {
            under_way
        };
        if before.is_null() {
            return Err(
                Failure::new(Code::NotSetUp, "there is no update to go back from")
                    .next("For an older state see: universus help backup restore"),
            );
        }
        let config = c.config()?;
        if under_way["step"] == "build" {
            let options = Options {
                from: under_way["from"].as_str().map(str::to_string),
                ..Options::default()
            };
            screen.say("The last run stopped while it was building. What ran before runs on");
            let kept = (!same).then_some(&config);
            let result = self.undo_build(kept, &options, failed("undone"));
            return if c.place.memory()["under_way"].is_null() || self.dry() {
                Ok(json!({ "ok": true, "version": git.head() }))
            } else {
                Err(result)
            };
        }
        let known = if closed {
            under_way["from"].as_str().or(memory["version"].as_str())
        } else {
            memory["before"]["version"].as_str()
        };
        let from = match version {
            Some(name) => Some(
                git.commit(name)
                    .ok_or_else(|| failed(format!("there is no version {name}")))?,
            ),
            None => known.map(str::to_string),
        };
        let change = if closed {
            self.change_of_last_run(&memory)
        } else {
            Change::named(&memory["before"]["database"])
        };
        let Some(from) = from else {
            return Err(failed("the program does not know which version ran before; it was installed in another way")
                .next(match git.before_the_last_change() {
                    Some(last) => format!(
                        "Before the last change of this checkout it was {}. If that one ran: universus rollback --version {}. Otherwise `git reflog` shows more",
                        git.describe(&last),
                        &last[..last.len().min(12)]
                    ),
                    None => "Name it: universus rollback --version COMMIT. `git reflog` shows the last ones".to_string(),
                }));
        };
        // What is noted about the database belongs to the version before. Another one has
        // to fit the database that is there afterwards.
        if version.is_some() && known != Some(from.as_str()) {
            let afterwards = if change == Change::Stored {
                known
            } else {
                Some("HEAD")
            };
            if afterwards.is_some_and(|there| !git.same_database(&from, there)) {
                return Err(failed(format!(
                    "the version {} needs another database than the one that would be there, so nothing was touched",
                    git.describe(&from)
                ))
                .next("Without --version it goes to the version before the last update. For an older state see: universus help backup restore"));
            }
        }
        if git.head().as_deref() != Some(from.as_str()) {
            git.must_be_clean()?;
        }
        screen.say(format!("Back to:  {}", git.describe(&from)));
        screen.say(format!("From:      {}", git.describe("HEAD")));
        let mut change = change;
        if change == Change::Stored && !closed {
            let since = memory["before"]["opened"]
                .as_i64()
                .map_or_else(|| "the update".to_string(), utc);
            if !with_database {
                return Err(Failure::new(
                    Code::NotConfirmed,
                    format!("the update changed the database, and people may have played since {since}. The version before cannot work with the new database"),
                )
                .next(format!(
                    "To put the old database back and lose everything that happened in the game since then: universus rollback --with-database{}",
                    version.map(|name| format!(" --version {name}")).unwrap_or_default()
                )));
            }
            self.room_for_a_way_back("the database cannot go back")?;
            if let Some(opened) = memory["before"]["opened"].as_i64() {
                if dump_too_old(opened, now_unix()) {
                    return Err(failed(format!(
                        "the update was at {}, and its dump is only put back within two days. Nothing was touched",
                        utc(opened)
                    ))
                    .next("For an older state see: universus help backup restore"));
                }
            }
            screen.say(format!("Database:  as it was before the update. Everything that players did since {since} is LOST;"));
            screen.say(
                "           payments, erasures and security changes since then are carried over",
            );
        } else if change != Change::Stored {
            screen.say("Database:  stays, the update did not change it");
            change = if change == Change::Unprotected {
                change
            } else {
                Change::Nothing
            };
        } else {
            screen.say("Database:  as it was before the update. Nobody has played since, so nothing is lost");
        }
        screen.confirm("Go back now?")?;
        self.go_back(Some(&from), change, identity, &config)?;
        screen.step("The version before runs again");
        if !self.dry() && !c.place.root.join("universus").is_file() {
            screen.say("NOTE: that version does not have this command. Until the next update use: bash scripts/deploy/deploy.sh");
        }
        Ok(json!({ "ok": true, "dryRun": self.dry(), "version": from, "database": change.name() }))
    }

    // ── Tokens and last words ────────────────────────────────────

    pub fn renew_tokens(&self) -> Result<()> {
        let c = self.compose;
        self.build_tools()?;
        c.once(
            "making new tokens",
            &[
                "-v",
                &format!("{}:/out", shown(&c.place.root)),
                &self.tools_image(),
                "renew",
            ],
        )?;
        self.say("The workers have new tokens");
        Ok(())
    }

    fn closing_words(&self, made_now: bool) {
        let c = self.compose;
        let screen = &c.runner.screen;
        if self.dry() {
            screen.say("Nothing was changed.");
            return;
        }
        if token_days(c).is_some_and(|days| days > 60) {
            screen.say("NOTE: the tokens of the workers are more than 60 days old and end after 90. Run: universus keys renew");
        }
        if let Ok(Some(env)) = EnvFile::read(&c.place.env()) {
            let old = ["RABBITMQ_", "REDIS_"];
            let is_new = c
                .place
                .root
                .join("scripts/deploy/replace-services.sh")
                .exists();
            if is_new
                && env
                    .names()
                    .any(|(name, _)| old.iter().any(|old| name.starts_with(old)))
            {
                screen.say("NOTE: in .env, rename RABBITMQ_... to MESSAGE_BROKER_... and REDIS_... to CACHE_.... The old names stop working in the next release");
            }
        }
        if c.place.secrets().join("backup-key.txt").exists() {
            screen.say("NOTE: move secrets/backup-key.txt to a safe place away from this machine, with a copy of .env");
        }
        screen.step(format!("The game runs at {}", c.site_url()));
        match c.particulars.site() {
            Site::Proxy => screen.say(format!(
                "The proxy must forward it to http://{}:{DOOR_PORT}, with websockets",
                c.particulars.get("SITE_ALIAS")
            )),
            Site::Ports if c.particulars.ports().is_some() => {
                screen.say("The proxy reaches it as before");
            }
            Site::Ports => screen.say(format!(
                "The proxy must forward it to http://127.0.0.1:{}, with websockets",
                c.web_port()
            )),
            Site::Local => {}
        }
        if made_now {
            screen.say("Next: register on the site, then run: universus staff first NAME");
        }
    }

    // ── Deleting ─────────────────────────────────────────────────

    pub fn uninstall(&self, keep_data: bool, name: Option<&str>) -> Result<Value> {
        let c = self.compose;
        let screen = &c.runner.screen;
        let project = c.project().to_string();
        let project_label = format!("label=com.docker.compose.project={project}");
        let list = |arguments: &[&str]| -> Result<Vec<String>> {
            Ok(c.look(arguments)?
                .text
                .split_whitespace()
                .map(str::to_string)
                .collect())
        };
        // What somebody else started from an image of the game is not ours to delete.
        let mut containers = list(&[
            "ps",
            "--all",
            "--filter",
            reach::STARTED,
            "--filter",
            &project_label,
            "--format",
            "{{.Names}}",
        ])?;
        if c.exists("container", &self.closed_name()) {
            containers.push(self.closed_name());
        }
        let mut volumes = list(&[
            "volume",
            "ls",
            "--filter",
            &project_label,
            "--format",
            "{{.Name}}",
        ])?;
        let scratch = format!("{project}_recovery_scratch");
        if c.exists("volume", &scratch) && !volumes.contains(&scratch) {
            volumes.push(scratch);
        }
        let config = c.config().ok();
        let mut images: Vec<String> = config
            .iter()
            .flat_map(|config| c.images(config))
            .map(|(_, image)| image)
            .collect();
        images.extend(images.clone().iter().map(|image| before_name(image)));
        images.push(self.tools_image());
        images.sort();
        images.dedup();
        images.retain(|image| c.image_id(image).is_some());
        if containers.is_empty() && volumes.is_empty() && images.is_empty() {
            return Err(Failure::new(
                Code::NotSetUp,
                format!("there is nothing of {project} here"),
            ));
        }
        screen.say(format!("This deletes from {}:", c.program()));
        screen.say(format!("  containers  {}", words_or_none(&containers)));
        if keep_data {
            screen.say(format!("  (kept)      volumes {}", words_or_none(&volumes)));
        } else {
            screen.say(format!("  volumes     {}", words_or_none(&volumes)));
            screen.say("              with ALL PLAYERS and every backup in them");
        }
        screen.say(format!("  images      {}", words_or_none(&images)));
        screen.say("It keeps the checkout, .env, secrets/, .deploy.local/, a backup directory of your own, and everything of other apps.");
        if self.dry() {
            screen.say("Nothing was changed.");
            return Ok(
                json!({ "ok": true, "dryRun": true, "containers": containers, "volumes": volumes, "images": images }),
            );
        }
        screen.confirm_name(&project, name)?;
        for container in &containers {
            unless_stopped()?;
            c.look(&["rm", "--force", container])?;
        }
        let networks = list(&[
            "network",
            "ls",
            "--filter",
            &project_label,
            "--format",
            "{{.Name}}",
        ])?;
        for network in &networks {
            c.look(&["network", "rm", network])?;
        }
        let mut left = Vec::new();
        if !keep_data {
            for volume in &volumes {
                if !c.look(&["volume", "rm", volume])?.worked {
                    left.push(volume.clone());
                }
            }
        }
        for image in &images {
            if !c.look(&["image", "rm", image])?.worked {
                left.push(image.clone());
            }
        }
        if !keep_data {
            let _ = std::fs::remove_file(c.place.private().join("state.json"));
        }
        if !left.is_empty() {
            return Err(failed(format!(
                "not everything could be deleted: {}",
                left.join(", ")
            ))
            .next("Something else uses it. Stop that, then run the command again"));
        }
        screen.step(format!("{project} is gone"));
        if !keep_data {
            screen.say("Delete .env, secrets/ and .deploy.local/ too, once you are sure that no backup elsewhere needs them");
        }
        Ok(json!({ "ok": true, "containers": containers, "volumes": volumes, "images": images }))
    }
}

fn words_or_none(words: &[String]) -> String {
    if words.is_empty() {
        "none".to_string()
    } else {
        words.join(", ")
    }
}

/// Days since the tokens of the workers were made.
pub fn token_days(compose: &Compose) -> Option<u64> {
    std::fs::read_dir(compose.place.secrets())
        .ok()?
        .filter_map(|entry| entry.ok())
        .filter(|entry| entry.path().extension().is_some_and(|end| end == "jwt"))
        .filter_map(|entry| entry.metadata().ok()?.modified().ok()?.elapsed().ok())
        .map(|age| age.as_secs() / 86_400)
        .max()
}

/// `2026-12-24 15:13:20 +0100 CET` as seconds. Docker and Podman both write it so.
fn created_at(text: &str) -> Option<i64> {
    let mut words = text.split_whitespace();
    let (day, time, zone) = (words.next()?, words.next()?, words.next()?);
    let numbers = |text: &str, sign: char| -> Option<Vec<i64>> {
        text.split(sign).map(|one| one.parse().ok()).collect()
    };
    let day = numbers(day, '-')?;
    let time = numbers(time.split('.').next()?, ':')?;
    let (&[year, month, day], &[hour, minute, second]) = (&day[..], &time[..]) else {
        return None;
    };
    let offset: i64 = zone.parse().ok()?;
    // Days since 1970, after Howard Hinnant's days_from_civil.
    let year = if month <= 2 { year - 1 } else { year };
    let era = year.div_euclid(400);
    let of_era = year.rem_euclid(400);
    let of_year = (153 * ((month + 9) % 12) + 2) / 5 + day - 1;
    let days = era * 146_097 + of_era * 365 + of_era / 4 - of_era / 100 + of_year - 719_468;
    let away = offset.signum() * (offset.abs() / 100 * 3600 + offset.abs() % 100 * 60);
    Some(days * 86_400 + hour * 3600 + minute * 60 + second - away)
}

/// Docker would make an empty directory in the place of each, and only the start would
/// fail. A version may want certificates for servers that the one before did not have.
fn missing_certificates(config: &Value) -> Vec<String> {
    let mut missing: Vec<String> = config["services"]
        .as_object()
        .into_iter()
        .flat_map(|services| services.values())
        .flat_map(|service| service["volumes"].as_array().into_iter().flatten())
        .filter(|volume| volume["type"] == "bind")
        .filter_map(|volume| volume["source"].as_str())
        .filter(|source| source.ends_with(".crt") || source.ends_with(".key"))
        .filter(|source| !std::path::Path::new(source).is_file())
        .map(str::to_string)
        .collect();
    missing.sort();
    missing.dedup();
    missing
}

/// rollback-server.sh takes no dump that is older than two days. The site opened some
/// time after the dump, so an hour is taken off.
fn dump_too_old(opened: i64, now: i64) -> bool {
    now - opened > 47 * 3600
}

/// Whether a port of this machine answers 200.
pub fn answers(port: u16, path: &str) -> bool {
    answers_at("127.0.0.1", port, path)
}

fn answers_at(address: &str, port: u16, path: &str) -> bool {
    let Ok(address) = address.parse::<std::net::IpAddr>() else {
        return false;
    };
    let ask = || -> std::io::Result<String> {
        let mut stream =
            TcpStream::connect_timeout(&(address, port).into(), Duration::from_secs(5))?;
        stream.set_read_timeout(Some(Duration::from_secs(10)))?;
        write!(
            stream,
            "GET {path} HTTP/1.1\r\nHost: localhost:{port}\r\nConnection: close\r\n\r\n"
        )?;
        let mut answer = [0; 32];
        let count = stream.read(&mut answer)?;
        Ok(String::from_utf8_lossy(&answer[..count]).into_owned())
    };
    ask().is_ok_and(|answer| answer.split_whitespace().nth(1) == Some("200"))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The words are those of database/scripts/backup/before-migration.sh.
    #[test]
    fn the_log_of_the_migration_says_whether_there_is_a_way_back() {
        let script = std::fs::read_to_string(
            std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("../../database/scripts/backup/before-migration.sh"),
        )
        .unwrap();
        assert!(script.contains("say \"Stored ") && script.contains("steps follow without a dump"));
        for (log, change) in [
            ("2026 No step is pending", Change::Nothing),
            ("2026 A new database, nothing to keep", Change::Nothing),
            (
                "3 steps are pending. Storing x first\nERROR: the dump failed; nothing was changed",
                Change::Nothing,
            ),
            (
                "3 steps are pending. Storing x first\nStored /backup/x (5 bytes)\nERROR",
                Change::Stored,
            ),
            (
                "WARNING: 3 steps follow without a dump, as MIGRATE_WITHOUT_BACKUP says",
                Change::Unprotected,
            ),
            ("", Change::Nothing),
        ] {
            assert_eq!(Change::read(log), change, "{log}");
            assert_eq!(Change::named(&json!(change.name())), change);
        }
    }

    #[test]
    fn the_time_of_a_container_is_read() {
        for (text, time) in [
            ("1970-01-01 00:00:00 +0000 UTC", 0),
            ("2026-12-24 15:13:20 +0000 UTC", 1_798_125_200),
            ("2026-12-24 16:13:20 +0100 CET", 1_798_125_200),
            ("2026-12-24 09:43:20.123456 -0530 X", 1_798_125_200),
        ] {
            assert_eq!(created_at(text), Some(time), "{text}");
        }
        assert_eq!(utc(1_798_125_200), "2026-12-24T15:13:20Z");
        for odd in [
            "",
            "yesterday",
            "2026-12-24 15:13 +0000",
            "about an hour ago",
        ] {
            assert_eq!(created_at(odd), None, "{odd}");
        }
    }

    #[test]
    fn a_dump_that_the_script_would_refuse_is_refused_before() {
        let script = std::fs::read_to_string(
            std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("../../database/scripts/backup/rollback-server.sh"),
        )
        .unwrap();
        assert!(script.contains("-lt 172800 ]"));
        assert!(script.contains("old=${database}_before_rollback"));
        assert!(!dump_too_old(0, 46 * 3600));
        assert!(dump_too_old(0, 172_800));
    }

    #[test]
    fn certificates_that_are_not_there_are_named_once() {
        let there = concat!(env!("CARGO_MANIFEST_DIR"), "/Cargo.toml");
        let bind = |source: &str| json!({ "type": "bind", "source": source });
        let config = json!({ "services": {
            "cache": { "volumes": [bind("/no/cache.key"), bind("/no/ca.crt"), bind(there)] },
            "database": { "volumes": [bind("/no/ca.crt"), { "type": "volume", "source": "x.key" }] },
            "rust-api-gateway": {},
        } });
        assert_eq!(
            missing_certificates(&config),
            ["/no/ca.crt", "/no/cache.key"]
        );
        assert!(missing_certificates(&json!({})).is_empty());
    }

    #[test]
    fn the_closed_page_speaks_every_language_of_the_game() {
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
        let mut count = 0;
        for entry in std::fs::read_dir(root.join("../app-web-frontend/locales")).unwrap() {
            let name = entry.unwrap().file_name().into_string().unwrap();
            if let Some((language, _)) = name.split_once('-') {
                assert!(CLOSED_PAGE.contains(&format!("        {language}) title=")));
                count += 1;
            }
        }
        assert!(count >= 6);
        assert!(CLOSED_PAGE.contains("The game will open automatically in this tab"));
        assert!(!CLOSED_PAGE.contains("reopen"));
        for line in CLOSED_PAGE.lines().filter(|line| line.contains(") title=")) {
            for word in ["text", "next", "checking", "retry"] {
                assert!(line.contains(&format!(" {word}='")), "{line}");
            }
        }
    }

    #[test]
    #[cfg(unix)]
    fn closed_page_retries_without_reposting_orders() {
        use std::io::Write;
        use std::process::{Command, Stdio};
        for (method, action) in [("GET", "location.reload()"), ("POST", "location.replace(")] {
            let mut child = Command::new("sh")
                .args(["-c", CLOSED_PAGE])
                .stdin(Stdio::piped())
                .stdout(Stdio::piped())
                .spawn()
                .unwrap();
            write!(
                child.stdin.take().unwrap(),
                "{method} /fleet HTTP/1.1\r\nAccept-Language: en\r\nCookie: universus_lang=es-ES\r\n\r\n"
            ).unwrap();
            let result = child.wait_with_output().unwrap();
            assert!(result.status.success());
            let response = String::from_utf8(result.stdout).unwrap();
            let (headers, page) = response.split_once("\r\n\r\n").unwrap();
            assert!(headers.starts_with("HTTP/1.1 503"));
            assert!(headers.contains(&format!("Content-Length: {}", page.len())));
            assert!(headers.contains("Cache-Control: no-store"));
            assert!(headers.contains("X-Universus-Update: 1"));
            assert!(page.contains(r#"<html lang="es">"#));
            assert!(page.contains("fetch('/ready'") && page.contains(action));
            assert!(page.contains("Comprobar ahora") && page.contains(r#"role="timer""#));
            assert!(!page.contains("$resume"));
            assert_eq!(page.contains("location.reload()"), method == "GET");
            assert!(page.contains("<noscript>") && page.contains("prefers-reduced-motion"));
        }
    }

    #[test]
    fn images_get_a_second_name() {
        assert_eq!(
            before_name("game-database:local"),
            "game-database:before-update"
        );
        assert_eq!(
            before_name("game-rust-api-gateway"),
            "game-rust-api-gateway:before-update"
        );
    }
}
