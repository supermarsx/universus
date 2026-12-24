// The stack of one run: a Compose project of its own, made from nothing and removed
// again. Everything carries the name of the project; other stacks are not touched.
import { execFileSync, spawn } from 'node:child_process';
import { randomBytes } from 'node:crypto';
import fs from 'node:fs';
import path from 'node:path';
import { fileURLToPath } from 'node:url';

export const REPOSITORY = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '../..');
export const PROJECT = process.env.E2E_PROJECT || 'universus-e2e';
/** The first of a row of ports on 127.0.0.1. */
const FIRST_PORT = Number(process.env.E2E_PORT || 24100);
const names = ['WEB', 'API', 'ADMIN', 'BOT', 'SMS', 'REALTIME', 'POSTGRES', 'CACHE', 'MESSAGE_BROKER', 'MESSAGE_BROKER_MANAGEMENT', 'MCP', 'MCP_STAFF', 'ADMIN_WEB', 'E2E_PAY', 'E2E_ADS', 'E2E_CONTROL', 'E2E_SIGN_IN'];
export const PORTS = Object.fromEntries(names.map((name, index) => [name, FIRST_PORT + index]));
export const SITE = `http://localhost:${PORTS.WEB}`;
export const ADMIN_SITE = `http://localhost:${PORTS.ADMIN_WEB}`;
export const MCP = `http://localhost:${PORTS.MCP}`;
export const MCP_STAFF = `http://localhost:${PORTS.MCP_STAFF}`;
export const CONTROL = `http://127.0.0.1:${PORTS.E2E_CONTROL}`;
export const SHARDS = { 'shard-1': 'database', 'shard-2': 'database-shard-2' };
/** Services that share the network of another one and must follow its restarts. */
const RELAYS = { 'rust-api-gateway': 'sign-in-relay', 'rust-sms-api': 'sms-relay' };
const IMITATIONS = ['outside', 'sms-relay', 'sign-in-relay', 'sign-in', 'sign-in-worker', 'sign-in-database'];

export const sleep = (ms) => new Promise((resolve) => { setTimeout(resolve, ms); });
const forward = (name) => name.replaceAll('\\', '/');
const secret = (bytes = 24) => randomBytes(bytes).toString('hex');

/** Runs a program and gives what it prints. Its last lines are in the error. */
function run(program, args, { input, env, cwd = REPOSITORY, log, timeout = 600_000 } = {}) {
  return new Promise((resolve, reject) => {
    const child = spawn(program, args, { cwd, env, stdio: ['pipe', 'pipe', 'pipe'] });
    let output = '';
    let errors = '';
    const late = setTimeout(() => child.kill(), timeout);
    child.stdout.on('data', (part) => { output += part; log?.write(part); });
    child.stderr.on('data', (part) => { errors += part; log?.write(part); });
    child.on('error', reject);
    child.on('close', (code, signal) => {
      clearTimeout(late);
      if (code === 0) resolve(output);
      else reject(Error(`${path.basename(program)} ${args.slice(0, 6).join(' ')} ended with ${signal || code}: ${(errors || output).trim().slice(-1500)}`));
    });
    child.stdin.on('error', () => {});
    child.stdin.end(input || '');
  });
}

/** On Windows the `bash` of the path may be that of WSL, which sees other files. */
function gitProgram(name, places) {
  if (process.platform !== 'win32') return name;
  const git = execFileSync('where', ['git'], { encoding: 'utf8' }).split(/\r?\n/)[0];
  const root = path.resolve(path.dirname(git), '..');
  const found = [root, path.dirname(root)].flatMap((base) => places.map((place) => path.join(base, place, `${name}.exe`))).find((file) => fs.existsSync(file));
  if (!found) throw Error(`${name} of Git for Windows is needed`);
  return found;
}

// Only what Docker needs: a credential of a real provider in the environment of
// this machine must not get into the stack.
const inherited = Object.fromEntries(Object.entries(process.env).filter(([name]) => /^(PATH|PATHEXT|HOME|USERPROFILE|HOMEDRIVE|HOMEPATH|APPDATA|LOCALAPPDATA|PROGRAMDATA|PROGRAMFILES.*|SYSTEMROOT|SYSTEMDRIVE|WINDIR|COMSPEC|TEMP|TMP|TMPDIR|XDG_.*|DOCKER_.*|BUILDKIT_.*)$/i.test(name)));

export class Stack {
  constructor(work) {
    this.work = forward(path.resolve(work));
    this.log = fs.createWriteStream(path.join(work, 'docker.log'), { flags: 'a' });
    this.ids = {};
    this.env = {
      ...inherited,
      MSYS_NO_PATHCONV: '1',
      COMPOSE_PROJECT_NAME: PROJECT,
      COMPOSE_PATH_SEPARATOR: ';',
      COMPOSE_FILE: 'docker-compose.yml;docker-compose.local.yml;tests/e2e/compose.yml',
      COMPOSE_PROFILES: 'second-shard',
      COMPOSE_ENV_FILES: `${this.work}/settings/.env`,
      COMPOSE_PARALLEL_LIMIT: process.env.E2E_PARALLEL || '4',
      COMPOSE_PROGRESS: 'plain',
      E2E_PROJECT: PROJECT,
      E2E_WORK: this.work,
      ...Object.fromEntries(Object.entries(PORTS).map(([name, port]) => [`${name}_PORT`, String(port)]))
    };
  }

  compose(args, options) { return run('docker', ['compose', ...args], { env: this.env, log: this.log, ...options }); }

  docker(args, options) { return run('docker', args, { env: this.env, ...options }); }

  /** Whether a stack of this name is there, whoever started it. */
  static async isThere() {
    const filter = `label=com.docker.compose.project=${PROJECT}`;
    const found = await Promise.all([['ps', '-aq'], ['volume', 'ls', '-q'], ['network', 'ls', '-q']].map((words) => run('docker', [...words, '--filter', filter])));
    return found.join('').trim() !== '';
  }

  /** Images, secrets, keys and certificates. The images stay for the next run. */
  async prepare() {
    const settings = path.join(this.work, 'settings');
    const certificates = path.join(this.work, 'certificates');
    fs.mkdirSync(settings, { recursive: true });
    fs.mkdirSync(certificates, { recursive: true });
    await this.docker(['build', '-f', 'crates/Dockerfile.service', '--target', 'local-env', '-t', `${PROJECT}-local-env`, '.'], { log: this.log, timeout: 3_600_000 });
    await this.docker(['run', '--rm', '-v', `${this.work}/settings:/out`, `${PROJECT}-local-env`], { log: this.log });
    const made = Object.fromEntries(fs.readFileSync(path.join(settings, '.env'), 'utf8').split(/\r?\n/).filter((line) => /^\w+=/.test(line)).map((line) => [line.slice(0, line.indexOf('=')), line.slice(line.indexOf('=') + 1)]));
    const owner = `postgres://postgres:${made.POSTGRES_PASSWORD}`;
    const service = `postgres://universus_service:${made.DATABASE_SERVICE_PASSWORD}`;

    const openssl = gitProgram('openssl', ['usr/bin', 'mingw64/bin']);
    const at = (name) => path.join(certificates, name);
    const key = ['-newkey', 'rsa:2048', '-nodes', '-days', '3'];
    const quiet = { env: this.env };
    await run(openssl, ['req', '-x509', ...key, '-subj', '/CN=universus-e2e', '-keyout', at('ca.key'), '-out', at('ca.crt')], quiet);
    await run(openssl, ['req', ...key.slice(0, 3), '-subj', '/CN=outside', '-keyout', at('server.key'), '-out', at('server.csr')], quiet);
    fs.writeFileSync(at('names'), 'subjectAltName=DNS:outside,DNS:ads.example.test\n');
    await run(openssl, ['x509', '-req', '-days', '3', '-in', at('server.csr'), '-CA', at('ca.crt'), '-CAkey', at('ca.key'), '-CAcreateserial', '-extfile', at('names'), '-out', at('server.crt')], quiet);
    await run(openssl, ['req', '-x509', ...key, '-subj', '/CN=universus-test', '-keyout', at('sign-in.key'), '-out', at('sign-in.crt')], quiet);
    // The imitations and the mail worker run as other users of the container.
    if (process.platform !== 'win32') for (const name of ['server.key', 'server.crt', 'ca.crt']) fs.chmodSync(at(name), 0o644);

    this.signInPassword = secret();
    this.stripeSecret = secret();
    Object.assign(this.env, {
      EMAIL_WORKER_COMMUNICATION_TOKEN_FILE: `${this.work}/settings/secrets/email-worker-communications.jwt`,
      SMS_WORKER_COMMUNICATION_TOKEN_FILE: `${this.work}/settings/secrets/sms-worker-communications.jwt`,
      PUBLIC_SITE_URL: SITE,
      REALTIME_ALLOWED_ORIGINS: SITE,
      MCP_PUBLIC_URL: `${SITE}/mcp`,
      MCP_ALLOWED_HOSTS: `localhost:${PORTS.WEB},localhost:${PORTS.MCP}`,
      MCP_STAFF_ALLOWED_HOSTS: `localhost:${PORTS.MCP_STAFF}`,
      TERMS_VERSION: 'e2e-1',
      MINIMUM_AGE: '16',
      EMAIL_PROVIDER_URL: 'smtps://outside:465',
      EMAIL_FROM: 'game@example.test',
      EMAIL_SMTP_CA_FILE: '/ca.crt',
      EMAIL_WORKER_POLL_MILLIS: '300',
      SMS_PROVIDER_URL: 'http://localhost:8099',
      SMS_PROVIDER_BEARER_TOKEN: secret(),
      SMS_ACCOUNT_SID: 'ACtest0001',
      SMS_FROM: '+12065550100',
      STRIPE_SECRET_KEY: 'sk_test_imitation',
      STRIPE_WEBHOOK_SECRETS: `whsec_${this.stripeSecret}`,
      OAUTH_AUTHENTIK_ISSUER: 'http://signin.localhost:9000/application/o/universus-test/',
      OAUTH_AUTHENTIK_CLIENT_ID: 'universus-test',
      OAUTH_AUTHENTIK_CLIENT_SECRET: secret(),
      OAUTH_AUTHENTIK_ALLOW_PRIVATE_ADDRESSES: 'true',
      ID2_AUTHENTIK_KEY: secret(),
      ID2_DATABASE_PASSWORD: secret(),
      ID2_PASSWORD: this.signInPassword,
      ID2_CERTIFICATE: fs.readFileSync(at('sign-in.crt'), 'utf8'),
      ID2_CERTIFICATE_KEY: fs.readFileSync(at('sign-in.key'), 'utf8'),
      SHARD_DATABASES: `shard-2=${service}@database-shard-2:5432/universus_rpg`,
      DIRECTORY_DATABASE_URL: `${service}@database:5432/universus_rpg`,
      SHARD_OWNER_DATABASES: `shard-1=${owner}@database:5432/universus_rpg;shard-2=${owner}@database-shard-2:5432/universus_rpg`,
      BACKUP_DATABASE_PASSWORD: secret(),
      BACKUP_SERVERS: 'main=database,shard-2=database-shard-2',
      BACKUP_ARCHIVE_SECONDS: '10',
      // How often the workers look. The rules of the game stay as they are.
      ACHIEVEMENTS_INTERVAL_SECS: '5',
      ANTICHEAT_INTERVAL_SECS: '10',
      ANTICHEAT_SLICE_INTERVAL_SECS: '1',
      PAYMENTS_INTERVAL_SECS: '10',
      RANKINGS_INTERVAL_SECS: '15',
      STAFF_INTERVAL_SECS: '5'
    });
    await this.compose(['build', '--quiet'], { timeout: 3_600_000 });
    // The private key opens the backups; it is what an operator keeps elsewhere.
    const keys = await this.docker(['run', '--rm', '--entrypoint', '/opt/universus/database/scripts/backup/keys.sh', `${PROJECT}-database`]);
    this.identity = path.join(this.work, 'backup-key.txt');
    fs.writeFileSync(this.identity, keys);
    this.env.BACKUP_ENCRYPTION_RECIPIENT = keys.match(/BACKUP_ENCRYPTION_RECIPIENT=(\S+)/)[1];
  }

  /** What another process needs to go on with this stack. */
  settings() { return { work: this.work, env: this.env, identity: this.identity, signInPassword: this.signInPassword }; }

  static from({ work, env, identity, signInPassword }) {
    const stack = new Stack(work);
    return Object.assign(stack, { env: { ...env, ...inherited }, identity, signInPassword });
  }

  async up() {
    // The sign-in provider needs minutes for its first start. It gets them while
    // the first steps run; see `signInReady`.
    const others = (await this.compose(['config', '--services'])).split(/\s+/).filter((name) => name && !name.startsWith('sign-in'));
    await this.compose(['up', '-d'], { timeout: 580_000 });
    await this.compose(['up', '-d', '--no-recreate', '--wait', '--wait-timeout', '560', ...others.filter((name) => !name.endsWith('-migrate'))], { timeout: 580_000 });
    await this.remember();
  }

  async signInReady() {
    await this.healthy('sign-in', 600_000);
    await this.healthy('sign-in-worker', 600_000);
    // Healthy, it still has to read what scripts/test/authentik sets up.
    const address = `http://127.0.0.1:${PORTS.E2E_SIGN_IN}/application/o/universus-test/.well-known/openid-configuration`;
    for (const end = Date.now() + 300_000; Date.now() < end; await sleep(1000)) {
      if (await fetch(address).then((answer) => answer.ok, () => false)) return;
    }
    throw Error('the sign-in provider does not know the game');
  }

  /** Notes the containers of this project. Only those are ever touched. */
  async remember() {
    this.ids = {};
    for (const line of (await this.docker(['ps', '-a', '--no-trunc', '--filter', `label=com.docker.compose.project=${PROJECT}`, '--format', '{{.ID}} {{.Label "com.docker.compose.service"}} {{.Label "com.docker.compose.oneoff"}}'])).split('\n').filter(Boolean)) {
      const [id, service, oneOff] = line.trim().split(' ');
      if (oneOff !== 'True') this.ids[service] = id;
    }
  }

  /** Removes the containers, volumes and networks of the project. */
  async down() {
    for (const service of Object.values(SHARDS)) await this.docker(['rm', '-f', '-v', `${PROJECT}-${service}-lost`]).catch(() => {});
    await this.compose(['down', '--volumes', '--remove-orphans', '--timeout', '5'], { timeout: 300_000 });
    await this.docker(['volume', 'rm', `${PROJECT}_recovery_scratch`]).catch(() => {});
  }

  /** Removes the images that `prepare` made. */
  async removeImages() {
    const all = (await this.docker(['image', 'ls', '--format', '{{.Repository}}'])).split(/\r?\n/).filter((name) => name.startsWith(`${PROJECT}-`));
    if (all.length) await this.docker(['image', 'rm', ...new Set(all)]);
  }

  /** The services of the game, in the order of the Compose file. */
  services() { return Object.keys(this.ids).filter((name) => !IMITATIONS.includes(name) && !name.endsWith('-migrate')); }

  /** Restarts one service and waits until it is healthy again. */
  async restart(service) {
    await this.docker(['restart', this.ids[service]], { timeout: 200_000 });
    if (RELAYS[service]) await this.docker(['restart', '--time', '1', this.ids[RELAYS[service]]]);
    await this.healthy(service);
  }

  /** The state of every service of the game, by name. */
  async states() {
    const names = this.services();
    const all = (await this.docker(['inspect', '--format', '{{if .State.Health}}{{.State.Health.Status}}{{else}}{{.State.Status}}{{end}}', ...names.map((name) => this.ids[name])])).trim().split(/\s+/);
    return Object.fromEntries(names.map((name, index) => [name, all[index]]));
  }

  async healthy(service, ms = 180_000) {
    for (const end = Date.now() + ms; Date.now() < end; await sleep(500)) {
      const state = (await this.docker(['inspect', '--format', '{{if .State.Health}}{{.State.Health.Status}}{{else}}{{.State.Status}}{{end}}', this.ids[service]])).trim();
      if (state === 'healthy' || state === 'running') return;
    }
    throw Error(`${service} is not healthy again: ${await this.logs(service, 15)}`);
  }

  async logs(service, lines = 200) {
    return new Promise((resolve) => {
      let text = '';
      const child = spawn('docker', ['logs', '--tail', String(lines), this.ids[service]], { env: this.env });
      for (const stream of [child.stdout, child.stderr]) stream.on('data', (part) => { text += part; });
      child.on('close', () => resolve(text));
      child.on('error', (error) => resolve(String(error)));
    });
  }

  async saveLogs(directory) {
    fs.mkdirSync(directory, { recursive: true });
    for (const service of Object.keys(this.ids)) fs.writeFileSync(path.join(directory, `${service}.log`), await this.logs(service, 3000));
  }

  /** Reads from one of the databases; the session cannot write. */
  async rows(shard, query) {
    const text = await this.docker(['exec', '-i', '-e', 'PGOPTIONS=-c default_transaction_read_only=on', this.ids[SHARDS[shard]], 'psql', '-v', 'ON_ERROR_STOP=1', '-U', 'postgres', '-d', 'universus_rpg', '-qAt'], { input: `SELECT coalesce(json_agg(answer), '[]') FROM (${query}) AS answer`, timeout: 60_000 });
    return JSON.parse(text);
  }

  /** The first value of the first row. */
  async one(shard, query) {
    const [row] = await this.rows(shard, query);
    return row === undefined ? undefined : Object.values(row)[0];
  }

  /** `app-admin-api staff ...`, as somebody on the server runs it. */
  staff(...words) { return this.docker(['exec', this.ids['rust-admin-api'], 'service', 'staff', ...words]); }

  recover(...words) {
    return run(gitProgram('bash', ['bin', 'usr/bin']), ['scripts/backup/recover.sh', ...words], { env: this.env, log: this.log });
  }

  async startAgain() {
    await this.up();
    for (const relay of Object.values(RELAYS)) await this.docker(['restart', '--time', '1', this.ids[relay]]);
  }
}
