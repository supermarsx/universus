# Email and SMS delivery

Emails and text messages go through the outbox table `communication_outbox`
(migrations 54, 169 and 170). The game only adds rows, in the transaction of the
event. The email worker (`app-email-worker`) and the SMS service (`app-sms-api`)
write the text and hand it to a provider.

Both channels are **off until a provider is configured**. The services then still
run and are healthy. `communication_channel_status` says `off` with a reason such
as `provider_not_configured`; `failing` names what the provider last answered. A
row older than two minutes means that the service is down.

## What is stored

- The outbox holds no address, no text and no token, only the player, the
  template and the event it is about.
- The token of a link is an HMAC of the event id under `AUTH_ACTION_TOKEN_KEY`.
  The database holds the event id and a digest of the token, so somebody who
  reads the database cannot build a link. Only the gateway and the email worker
  have the key.
- Codes for phone numbers are made the same way from
  `COMMUNICATION_PHONE_CODE_KEY`, which only the gateway and the SMS service
  have. It must differ from the other key: with that one the SMS service could
  reset passwords.
- Addresses that bounced, complained or answered STOP are stored as keyed
  digests in `communication_blocks`.
- Logs contain message ids and reason codes only.

## Who gets what

| Message | Email | SMS |
| --- | --- | --- |
| Links and security notices | always, cannot be switched off | never |
| Receipt for a player's own purchase | always | never |
| Attacks, messages, other purchase notices and game events | only for types the player switched on | only `under_attack`, only to a verified number |
| Code for a phone number | never | when the player asks |

Switching a type on is the consent to the channel. Unsubscribing, STOP, removing
the number or withdrawing consent in the privacy settings switches every type of
that channel off. All of this is checked again when a message is sent, not only
when it is queued.

A message is dropped, with a reason, when its link is no longer valid, when the
attack it warns of has happened, or after 24 hours for notices and 72 hours for
the rest. Ten waiting notices of one type become one summary, and after nine in a
minute the next ones wait.

The words are in `crates/app-web-frontend/locales/<language>/mail.json`. A text
missing there is taken from en-US. The language is `users.language`.

## Sending

- Several messages are on their way at once (`EMAIL_WORKER_CLAIM_LIMIT`,
  `SMS_WORKER_CLAIM_LIMIT`, default 8). Two of the slots are for security
  messages only, so a slow provider does not hold up a password reset.
- An attempt counts when the message is handed to the provider. After a failure
  the next one follows in 15 s, 30 s, 60 s and so on up to an hour, ten in all.
- When the connection breaks after the message was handed over, nobody knows
  whether it arrived. **Email over SMTP is sent again** with the same
  `Message-ID`, so a duplicate is possible. The JSON endpoint gets an idempotency
  key and must drop the second. **SMS over Twilio is not sent again**; the message
  ends as `dead`.
- A receiver that the mail server refuses for good (`5.1.1` and the like) is
  blocked at once.
- Staff with `monitoring:read` see dead messages at
  `GET /api/admin/deliveries/dead`, without text or address. With
  `monitoring:write` and a recent sign-in proof they can queue one again, once,
  with a reason: `POST /api/admin/deliveries/dead/:id/requeue`. It is audited.

## SMS costs

Staff switch SMS on, and set the price of a part, the limits per day and month
for one player and for everybody, and the countries (as prefixes such as `+351`).
No country is allowed at first. The cost is reserved before sending and given back
only if the provider certainly refused the message. A player can request three
codes per hour and five per day, a number gets three per day on each shard, and a
code allows five tries within ten minutes.

## Settings

| Variable | Service | Meaning |
| --- | --- | --- |
| `PUBLIC_SITE_URL` | gateway, email | Address of the site in links; never taken from a request |
| `AUTH_ACTION_TOKEN_KEY` | gateway, email | Key of the links; the same value |
| `COMMUNICATION_PHONE_CODE_KEY` | gateway, SMS | Key of the codes; the same value |
| `COMMUNICATION_EVIDENCE_HMAC_KEY_BASE64` | gateway, email, SMS, admin API | Key of the digests; the same value |
| `SHARD_ID` | gateway, email | Name of the shard in unsubscribe links |
| `EMAIL_PROVIDER_URL` | email | `smtps://host:465`, `smtp://host:587` (STARTTLS is required) or an `https://` JSON endpoint |
| `EMAIL_FROM` | email | Sender, for SMTP |
| `EMAIL_SMTP_USERNAME`, `EMAIL_SMTP_PASSWORD` | email | Login, for SMTP |
| `EMAIL_SMTP_CA_FILE` | email | PEM file with the certificates of a private authority. The mail server must then have a certificate of that authority; public ones are no longer accepted. Certificate checks cannot be switched off |
| `EMAIL_PROVIDER_BEARER_TOKEN` | email | For the JSON endpoint |
| `EMAIL_WEBHOOK_SECRET` | gateway | Signs reports about emails |
| `SMS_PROVIDER_URL` | SMS | `https://api.twilio.com` or a JSON endpoint |
| `SMS_ACCOUNT_SID`, `SMS_FROM` | SMS | Account and sender, for Twilio |
| `SMS_PROVIDER_BEARER_TOKEN` | SMS | Auth token of the account, or token of the JSON endpoint |
| `SMS_WEBHOOK_SECRET` | gateway | Checks answers of receivers; with Twilio the auth token |
| `COMMUNICATION_SERVICE_TOKEN_FILE` | email, SMS | JWT with `communications.dispatch` and `communications.global` |
| `EMAIL_WORKER_UNIVERSE_ID`, `SMS_WORKER_UNIVERSE_IDS` | email, SMS | Empty for every universe |

The lease (`EMAIL_WORKER_LEASE_SECONDS`, `SMS_DISPATCH_LEASE_SECONDS`, 90) must
exceed the provider timeout (`*_PROVIDER_TIMEOUT_SECONDS`, 15) by five seconds.
Unencrypted `smtp+insecure://` and `http://` work in development only.

The JSON endpoint gets `channel`, `jobId`, `destination`, `text`,
`idempotencyKey`, and for email `subject`, `html` and perhaps `unsubscribeUrl`. It
answers with `messageId`.

## What comes back

These addresses need no login. The site lets exactly these through without an
`Origin`, and a session has no effect on them.

- `/game-api/api/communications/unsubscribe?token=…`: `GET` shows a page and
  changes nothing, because mail scanners open links. `POST` unsubscribes. Mail
  programs use the `List-Unsubscribe-Post` header (RFC 8058).
- `POST /game-api/api/webhooks/email` with
  `{"kind": "bounce" | "complaint", "email": "…"}`. Send only permanent bounces.
  Header `X-Universus-Signature: t=<unix time>,v1=<hex>`, the HMAC-SHA256 of
  `<unix time>.<body>` with `EMAIL_WEBHOOK_SECRET`, at most five minutes old. Mail
  providers have formats of their own, so theirs needs a small translation.
- `POST /game-api/api/webhooks/sms`: the form and signature of Twilio. STOP blocks
  the number and withdraws consent; START lifts the block only.

A bounce or STOP blocks everything to the address. A complaint blocks everything
but security messages.

## API of the SMS service

`POST /api/send` needs the scope `communications.enqueue` and takes the player,
category, template and event, never a number or a text. `GET /api/status` and
`GET /api/audit` need `communications.audit.read`. `GET /health` is ready while
PostgreSQL answers and the service token is valid, also when SMS is off.
