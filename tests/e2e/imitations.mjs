// Runs in a container beside the game and stands in for everybody outside: a mail
// server, Stripe, a text message service and an advertising network. Nothing
// here talks to anybody else. What arrives is kept and can be read at the control
// address, which is published on 127.0.0.1 alone.
//
//   node imitations.mjs                          all of them, as the host `outside`
//   node imitations.mjs relay PORT HOST PORT     passes connections to a loopback port
//       on. It shares the network of one service, for the providers that the game
//       speaks to without TLS only on its own machine.
import crypto from 'node:crypto';
import fs from 'node:fs';
import http from 'node:http';
import https from 'node:https';
import net from 'node:net';
import tls from 'node:tls';

const { STRIPE_KEY, STRIPE_WEBHOOK_SECRET, NOTICE_ADDRESS } = process.env;

const bodyOf = (request) => new Promise((resolve) => {
  const parts = [];
  request.on('data', (part) => parts.push(part));
  request.on('end', () => resolve(Buffer.concat(parts).toString('utf8')));
});
const json = (response, status, value) => {
  response.writeHead(status, { 'content-type': 'application/json' });
  response.end(JSON.stringify(value));
};

if (process.argv[2] === 'relay') {
  const [port, host, hostPort] = process.argv.slice(3);
  net.createServer((near) => {
    const far = net.connect(Number(hostPort), host);
    near.on('error', () => far.destroy()).on('close', () => far.destroy());
    far.on('error', () => near.destroy()).on('close', () => near.destroy());
    near.pipe(far).pipe(near);
  }).listen(Number(port), '127.0.0.1');
} else {
  const certificate = { key: fs.readFileSync('/certificates/server.key'), cert: fs.readFileSync('/certificates/server.crt') };
  // Outside goes on when the game is stopped to restore a backup, and so remembers.
  const KEPT = '/kept/state.json';
  const kept = fs.existsSync(KEPT) ? JSON.parse(fs.readFileSync(KEPT, 'utf8')) : { mails: [], texts: [], adRequests: [], sessions: [], refunds: [], repeated: [], notices: [] };
  const { mails, texts, adRequests, refunds, notices } = kept;
  const sessions = new Map(kept.sessions.map((session) => [session.id, session]));
  const repeated = new Map(kept.repeated);
  const keep = () => fs.writeFileSync(KEPT, JSON.stringify({ mails, texts, adRequests, refunds, notices, sessions: [...sessions.values()], repeated: [...repeated] }));
  process.on('SIGTERM', () => { keep(); process.exit(0); });

  // --- Mail, over TLS from the first byte ---
  tls.createServer(certificate, (socket) => {
    let received = '';
    let inMail = false;
    let mail = { to: [] };
    const say = (line) => socket.write(`${line}\r\n`);
    socket.on('error', () => {});
    socket.on('data', (part) => {
      received += part.toString('latin1');
      for (;;) {
        const end = received.indexOf(inMail ? '\r\n.\r\n' : '\r\n');
        if (end < 0) return;
        const line = received.slice(0, end);
        received = received.slice(end + (inMail ? 5 : 2));
        if (inMail) {
          mails.push({ number: mails.length + 1, at: Date.now(), ...mail, raw: Buffer.from(line, 'latin1').toString('utf8') });
          mail = { to: [] };
          inMail = false;
          say('250 queued');
          continue;
        }
        const command = line.slice(0, 4).toUpperCase();
        if (command === 'EHLO' || command === 'HELO') say('250-outside\r\n250 8BITMIME');
        else if (command === 'RCPT') { mail.to.push(line.replace(/.*<(.*)>.*/, '$1').toLowerCase()); say('250 ok'); }
        else if (command === 'DATA') { inMail = true; say('354 go on'); }
        else if (command === 'QUIT') { say('221 bye'); socket.end(); }
        else say('250 ok');
      }
    });
    say('220 outside ESMTP');
  }).on('tlsClientError', () => {}).listen(465);

  // --- Stripe, with the payment page that the buyer sees, and text messages ---
  const problem = (code) => ({ error: { code, type: 'invalid_request_error', message: code } });
  const list = (data) => ({ object: 'list', has_more: false, data });
  const paidWith = (payment) => [...sessions.values()].find((session) => session.payment_intent === payment);

  /** Tells the game, signed as Stripe does, `times` times with the same number. */
  async function tell(type, object, times = 1) {
    const created = Math.floor(Date.now() / 1000);
    const body = JSON.stringify({ id: `evt_${crypto.randomBytes(8).toString('hex')}`, object: 'event', api_version: '2026-12-16.endive', created, livemode: false, type, data: { object } });
    const signature = crypto.createHmac('sha256', STRIPE_WEBHOOK_SECRET).update(`${created}.${body}`).digest('hex');
    const statuses = [];
    for (let i = 0; i < times; i += 1) {
      const status = await fetch(NOTICE_ADDRESS, { method: 'POST', headers: { 'content-type': 'application/json', 'stripe-signature': `t=${created},v1=${signature}` }, body }).then((answer) => answer.status, () => 0);
      statuses.push(status);
    }
    notices.push({ type, statuses });
    return statuses;
  }

  async function stripe(request, response, url, body) {
    const path = url.pathname.split('/').slice(2);
    if (request.headers.authorization !== `Bearer ${STRIPE_KEY}`) return json(response, 401, problem('invalid_api_key'));
    const key = request.headers['idempotency-key'];
    if (key && repeated.has(key)) return json(response, 200, JSON.parse(repeated.get(key)));
    const form = new URLSearchParams(body);
    const make = (value) => {
      if (key) repeated.set(key, JSON.stringify(value));
      return json(response, 200, value);
    };
    const payment = url.searchParams.get('payment_intent');
    const [kind, name, action] = path[0] === 'checkout' ? ['sessions', path[2], path[3]] : [path[0], path[1], path[2]];
    if (kind === 'sessions' && request.method === 'POST' && !name) {
      const id = `cs_test_${sessions.size + 1}`;
      const session = {
        id, object: 'checkout.session', livemode: false, status: 'open', payment_status: 'unpaid', payment_intent: null,
        amount_total: Number(form.get('line_items[0][price_data][unit_amount]')), currency: form.get('line_items[0][price_data][currency]'),
        client_reference_id: form.get('client_reference_id'), metadata: { order_reference: form.get('metadata[order_reference]') },
        url: `http://outside/pay/${id}`, success_url: form.get('success_url'), cancel_url: form.get('cancel_url'), customer_details: { email: 'buyer@example.test' }
      };
      sessions.set(id, session);
      return make(session);
    }
    if (kind === 'sessions' && name) {
      const session = sessions.get(name);
      if (!session) return json(response, 404, problem('resource_missing'));
      if (action === 'expire') {
        if (session.status !== 'open') return json(response, 400, problem('session_not_open'));
        session.status = 'expired';
      }
      return json(response, 200, session);
    }
    if (kind === 'sessions') return json(response, 200, list([...sessions.values()].filter((session) => session.payment_intent === payment)));
    if (kind === 'payment_intents') return paidWith(name) ? json(response, 200, { id: name, object: 'payment_intent', status: 'succeeded' }) : json(response, 404, problem('resource_missing'));
    if (kind === 'refunds' && request.method === 'POST') {
      const session = paidWith(form.get('payment_intent'));
      const amount = Number(form.get('amount'));
      if (!session) return json(response, 400, problem('resource_missing'));
      const before = refunds.filter((refund) => refund.payment_intent === session.payment_intent).reduce((sum, refund) => sum + refund.amount, 0);
      if (before + amount > session.amount_total) return json(response, 400, problem('charge_already_refunded'));
      const refund = { id: `re_${refunds.length + 1}`, object: 'refund', amount, currency: session.currency, payment_intent: session.payment_intent, status: 'pending', metadata: { refund_reference: form.get('metadata[refund_reference]') } };
      refunds.push(refund);
      return make(refund);
    }
    if (kind === 'refunds') return json(response, 200, list(refunds.filter((refund) => refund.payment_intent === payment)));
    if (kind === 'disputes') return json(response, 200, list([]));
    return json(response, 404, problem('resource_missing'));
  }

  const page = (text) => `<!doctype html><html lang="en"><meta charset="utf-8"><title>Imitation of a payment page</title><body>${text}</body></html>`;

  http.createServer(async (request, response) => {
    const url = new URL(request.url, 'http://outside');
    const body = await bodyOf(request);
    const [, first, second] = url.pathname.split('/');
    if (first === 'v1') return stripe(request, response, url, body);
    if (first === 'pay') {
      const session = sessions.get(second);
      if (!session) return json(response, 404, {});
      if (request.method === 'GET') {
        response.writeHead(200, { 'content-type': 'text/html' });
        return response.end(page(`<h1>Imitation of a payment page</h1><p id="amount">${session.amount_total} ${session.currency}</p><form method="post"><button id="pay">Pay</button></form>`));
      }
      Object.assign(session, { status: 'complete', payment_status: 'paid', payment_intent: `pi_${session.id}` });
      // Stripe may tell the same thing more than once.
      await tell('checkout.session.completed', session, 3);
      response.writeHead(303, { location: session.success_url });
      return response.end();
    }
    if (url.pathname.startsWith('/2010-04-01/Accounts/')) {
      const form = new URLSearchParams(body);
      texts.push({ at: Date.now(), to: form.get('To'), from: form.get('From'), text: form.get('Body') });
      return json(response, 201, { sid: `SM${String(texts.length).padStart(32, '0')}` });
    }
    return json(response, 404, {});
  }).listen(80);

  // --- Advertising network ---
  https.createServer(certificate, (request, response) => {
    adRequests.push({ at: Date.now(), url: request.url, cookie: request.headers.cookie || '' });
    response.writeHead(200, { 'content-type': 'text/html' });
    response.end(page('<p id="ad">Imitation of an advertisement</p>'));
  }).listen(443);

  // --- For the test ---
  http.createServer(async (request, response) => {
    const url = new URL(request.url, 'http://control');
    const sent = await bodyOf(request);
    if (url.pathname === '/mails') {
      const to = url.searchParams.get('to')?.toLowerCase();
      const after = Number(url.searchParams.get('after') || 0);
      return json(response, 200, mails.filter((mail) => mail.at >= after && (!to || mail.to.includes(to))));
    }
    if (url.pathname === '/texts') return json(response, 200, texts);
    if (url.pathname === '/ads') return json(response, 200, adRequests);
    if (url.pathname === '/stripe') return json(response, 200, { sessions: [...sessions.values()], refunds, notices });
    if (url.pathname === '/refunded') {
      // The bank has carried out the refund.
      const refund = refunds.find((one) => one.id === sent);
      refund.status = 'succeeded';
      return json(response, 200, await tell('refund.updated', refund, 2));
    }
    return json(response, url.pathname === '/' ? 200 : 404, {});
  }).listen(8090, () => console.log('ready'));
}
