// Fails if logs hold a secret or personal data (PRV-019, OPS-005).
//
//   docker compose logs --no-color --no-log-prefix |
//     node scripts/test/logs-without-secrets.mjs --env .env [--file FILE] [--also TEXT]
//
// Looks for every password, key and token in the settings, for the contents of
// each --file, for each --also (the address of the admin site, the password and
// the messages of a test player), and for anything that looks like an e-mail
// address, a token or a password in a URL. It prints the kind of what it found and
// the line with the find cut out, never the secret itself.
import { readFileSync } from 'node:fs';
import { parseArgs } from 'node:util';

const { values } = parseArgs({
  options: {
    env: { type: 'string', multiple: true, default: [] },
    file: { type: 'string', multiple: true, default: [] },
    also: { type: 'string', multiple: true, default: [] },
  },
});

const secrets = new Map();
const add = (name, value) => {
  // A shorter one would be found in ordinary words.
  if (value.length >= 8) secrets.set(value, name);
};
for (const path of values.env) {
  for (const line of readFileSync(path, 'utf8').split(/\r?\n/)) {
    const [, name, value] = /^([A-Z][A-Z0-9_]*)=(.+)$/.exec(line) ?? [];
    if (!name || !/PASSWORD|SECRET|TOKEN|KEY|PEPPER|WEBHOOK_URL/.test(name)) continue;
    if (/_FILE$|_KEY_ID$|VERIFICATION_KEYS$/.test(name)) continue;
    add(name, value);
    // {"id":"key"} and id:key
    for (const part of value.split(/["{},]|(?<=:)/)) if (part.length >= 20) add(name, part);
  }
}
// What was asked for by name must really be looked for: a file that cannot be read ends
// this program, and so does something too short to look for.
const must = (name, value) => {
  if (value.length < 8) throw Error(`${name} is too short to look for, so it would not be checked`);
  add(name, value);
};
for (const path of values.file) {
  // A key file has several lines, and logs are looked at line by line. Comments hold
  // the public half.
  const parts = readFileSync(path, 'utf8').split(/\r?\n/).map((line) => line.trim())
    .filter((line) => line.length >= 8 && !line.startsWith('#'));
  must(path, parts[0] ?? '');
  for (const part of parts) add(path, part);
}
values.also.forEach((text, index) => must(`--also ${index + 1}`, text));

const patterns = [
  ['an e-mail address', /[\w.+-]+@[\w-]+(\.[\w-]+)*\.[a-z]{2,}/gi],
  ['a token', /eyJ[\w-]{8,}\.[\w-]{8,}\.[\w-]{8,}/g],
  ['a password in a URL', /[a-z][a-z0-9+]*:\/\/[^\s/:@"\[]+:(?!\[)[^\s/@"]+@/gi],
];

const text = readFileSync(0, 'utf8');
const lines = text.split(/\r?\n/).filter(Boolean);
let found = 0;
const report = (what, line, find) => {
  found += 1;
  if (found <= 40) console.error(`${what}: ${line.replaceAll(find, '<here>').slice(0, 300)}`);
};
for (const line of lines) {
  for (const [secret, name] of secrets) if (line.includes(secret)) report(name, line, secret);
  for (const [what, pattern] of patterns)
    for (const [find] of line.matchAll(pattern)) report(what, line, find);
}
if (lines.length === 0) {
  console.error('There are no logs, so nothing was checked.');
  process.exit(2);
}
console.log(`${lines.length} lines, ${secrets.size} secrets, ${found} found`);
process.exit(found ? 1 : 0);
