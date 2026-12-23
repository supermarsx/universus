# Before launch

What only the owner can supply or decide. The game runs without most of it, with that part switched off; the last column says what happens then. Settings go into `.env`, and `.env.example` explains each one. How to install is in [DEPLOYMENT.md](DEPLOYMENT.md).

## Without these, do not let players in

| What | Setting or place | Until then |
| --- | --- | --- |
| Domain name, server, reverse proxy with TLS | `PUBLIC_SITE_URL`, `REALTIME_ALLOWED_ORIGINS`, `TRUSTED_PROXIES`, `ADMIN_SITE_URL` | Registration over plain HTTP is refused |
| Terms and privacy policy, written with legal advice, and their version | `TERMS_VERSION`, `TERMS_URL`, `PRIVACY_POLICY_URL` | Players see placeholders and accept a draft |
| Minimum age | `MINIMUM_AGE` | 16 |
| Mail server, sender address, and SPF, DKIM and DMARC for its domain | `EMAIL_PROVIDER_URL`, `EMAIL_FROM`, `EMAIL_SMTP_USERNAME`, `EMAIL_SMTP_PASSWORD` | Nobody can reset a password or verify an address, and accounts stop after 7 days |
| Backup keys, two safe places for the private one, a second disk | `BACKUP_ENCRYPTION_RECIPIENT`, `BACKUP_DATABASE_PASSWORD`, `BACKUP_LOCATION` | No backups, and upgrades that change the database are refused |
| A copy of `.env` in the same safe places | outside the server | After a loss, second factors and privacy exports cannot be read |
| First superadmin, and a second one | [First administrator](DEPLOYMENT.md#first-administrator) | No admin site. Appeals, requests of assistants for staff and some privacy decisions need two people |
| Address where players report a barrier, and somebody who reads it | `ACCESSIBILITY_EMAIL` | No page offers to report one (A11-019), and the site says so in its log |
| Where alerts go, and something outside that asks for `/ready` | `ALERT_WEBHOOK_URL` or `ALERT_EMAIL_TO`; see [Monitoring](../observability-service/README.md) | Alerts are shown only on the server |

## Decisions

| Question | Why it matters |
| --- | --- |
| Who is the legal seller, with which address, contact and tax number, and in which countries does he sell? | Live payments refuse to start without it (PAY-003) |
| How long must records of payments be kept? | There is no default; until staff set it, they are never deleted (RET-004) |
| Is six months enough for every other record, among them the evidence that a privacy request was answered? | [OPEN-B](../specification/spec.md#3-decisions). The daily deletion begins only when staff with the right approve it on the page "Retention" |
| Does the text of a message stay with its recipient when the sender's account is erased? May staff name a person in the reason of a decision? | It does today. Both belong in the privacy policy |
| Who answers privacy requests, and within what time? Who decides on legal holds? | The queue shows no due date yet, so somebody must watch it |
| Is there an older installation with real players? | [OPEN-C](../specification/spec.md#3-decisions): then practise the upgrade on a copy first |
| Move to RabbitMQ 4.2? | Version 3.13 gets no more updates. The step cannot be undone. The queue holds only usage events, so an empty new one is acceptable |
| Which rules of anti-cheat may ban by themselves? | They are in [spec-accounts-admin.md](../specification/spec-accounts-admin.md); each can be put on trial first |

The rules marked `NEW` in the [specification](../specification/spec.md#2-how-to-read-a-requirement) were chosen while building. Read them before players get used to them.

## Payments (optional)

Nothing is for sale for money until a provider is configured, and real money needs `PAYMENTS_LIVE_ENABLED=true` and the details of the seller on the page "Payments". Try each provider in its test mode first: until now they were tested only against imitations. In production every one needs the address

`<PUBLIC_SITE_URL>/game-api/api/webhooks/payments/<provider>`

with `stripe`, `paypal`, `adyen` or `mollie` at the end.

**Stripe**
- Secret key, or a restricted one with write access to Checkout Sessions and Refunds and read access to PaymentIntents and Disputes: `STRIPE_SECRET_KEY`.
- A webhook endpoint, API version 2026-12-16.endive, with the events `checkout.session.completed`, `checkout.session.async_payment_succeeded`, `checkout.session.async_payment_failed`, `checkout.session.expired`, `refund.created`, `refund.updated`, `refund.failed`, `charge.refunded`, `charge.dispute.created`, `charge.dispute.updated`, `charge.dispute.closed`, `charge.dispute.funds_withdrawn` and `charge.dispute.funds_reinstated`. Its signing secret: `STRIPE_WEBHOOK_SECRETS`.
- The payment methods, switched on in the dashboard.

**PayPal**
- A business account and a REST app with access to customer disputes: `PAYPAL_CLIENT_ID`, `PAYPAL_CLIENT_SECRET`, and `PAYPAL_MODE`.
- A webhook of that app with all events of checkout orders, captures, refunds and customer disputes. Its id: `PAYPAL_WEBHOOK_IDS`.
- The simulator in the dashboard signs with another id, so its notices are refused. Test with sandbox payments.

**Adyen**
- A merchant account for e-commerce, with capture at once: `ADYEN_MERCHANT_ACCOUNT`, `ADYEN_MODE`.
- An API credential with the Checkout role and Pay by Link: `ADYEN_API_KEY`. One that may download reports, to find lost refunds: `ADYEN_REPORT_API_KEY`.
- A standard webhook in JSON with an HMAC key and a user: `ADYEN_HMAC_KEYS`, `ADYEN_WEBHOOK_USERNAME`, `ADYEN_WEBHOOK_PASSWORD`. Switch on the dispute events, `REFUND_FAILED`, `REFUNDED_REVERSED`, `CAPTURE_FAILED`, `EXPIRE`, `TECHNICAL_CANCEL`, and "Include the originalReference for CHARGEBACK_REVERSED events".
- For real money, `ADYEN_LIVE_URL_PREFIX`. The address of live reports has never been tried; look at the first one yourself.

**Mollie**
- A website profile with a payment method, and its key: `MOLLIE_API_KEY`. The webhook address goes with each payment.

## Mail and SMS

- A webhook for bounces and complaints, translated to the signed form in [communications-delivery.md](communications-delivery.md): `EMAIL_WEBHOOK_SECRET`.
- SMS (optional): an account at Twilio or an endpoint of your own, a sender number or name, its registration where a country demands it, the allowed countries, and a spending limit at the provider too: `SMS_PROVIDER_URL`, `SMS_ACCOUNT_SID`, `SMS_PROVIDER_BEARER_TOKEN`, `SMS_FROM`, `SMS_WEBHOOK_SECRET`, `COMMUNICATION_PHONE_CODE_KEY`.

## Sign-in through other sites (optional)

Register the return address `<PUBLIC_SITE_URL>/oauth/callback/<provider>` with `google`, `discord`, `github`, `authentik` or `oidc` at the end. A provider is on when it has a client id and a secret, for example `OAUTH_GOOGLE_CLIENT_ID` and `OAUTH_GOOGLE_CLIENT_SECRET`. authentik also needs a signing key on its provider, the grant type "authorization code" and `OAUTH_AUTHENTIK_ISSUER`. Staff roles from groups: `OAUTH_AUTHENTIK_ROLE_MAP`.

The site has its own check against programs. Cloudflare Turnstile can be offered next to it (`CAPTCHA_PROVIDER`, `CAPTCHA_SITE_KEY`, `CAPTCHA_SECRET`); name it in the privacy policy.

## Advertising (optional)

Everything is off until staff turn it on. Own ads need only pictures and texts. Ads of a network need an account there, its hosts on the page "Ads", an entry in the privacy policy, and a text for the question of consent in every language you offer.

## Assistants and anti-cheat (optional)

- MCP servers: `MCP_PUBLIC_URL` and `MCP_ALLOWED_HOSTS`; see [assistants.md](assistants.md). For staff, a contract with the company behind the assistant, because it gets data of players.
- A language model that comments on anti-cheat cases: `ANTICHEAT_LLM_PROVIDER`, `ANTICHEAT_LLM_API_KEY`, `ANTICHEAT_LLM_MODEL`, and a contract for the same reason. It decides nothing.

## Languages

Somebody who grew up with each language should read its texts, first of all the terms, consents and emails. A missing text is shown in English.

## Last look

- The [list of differences](../specification/spec.md#8-where-the-program-differs) between the specification and the program: accept each, or have it done.
- A practice restore ([Practising](DEPLOYMENT.md#practising)), a load run and the final journey (OPS-014, REL-003, REL-004). The last two do not exist yet.
