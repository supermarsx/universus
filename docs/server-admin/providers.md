# Providers

Mail, payments and the rest come from other companies. Each is off until you configure it in `.env`; after a change, `docker compose up -d --wait`. The settings are explained in [Settings](settings.md#email).

## Mail

Needed for real players: without it nobody can reset a password or confirm an address, and accounts stop after 7 days.

1. Set SPF, DKIM and DMARC for the domain of the sender.
2. Set `EMAIL_PROVIDER_URL` (`smtps://host:465` or `smtp://host:587`), `EMAIL_FROM`, `EMAIL_SMTP_USERNAME` and `EMAIL_SMTP_PASSWORD`.
3. Register a player and look whether the mail arrives. "Email and SMS" on the admin site says `off` or `failing`, and why.
4. Tell the game about bounces and complaints: `EMAIL_WEBHOOK_SECRET`. Mail companies have formats of their own, so theirs needs a small translation to [the signed form](../communications-delivery.md#what-comes-back).

A mail server with a certificate of your own authority needs `EMAIL_SMTP_CA_FILE`; certificate checks cannot be switched off. How messages are sent, repeated and blocked is in [Email and SMS delivery](../communications-delivery.md).

## SMS

Optional. Only the warning of an attack and the code for a phone number are ever sent this way.

You need an account at Twilio or an endpoint of your own, a sender number or name, its registration where a country demands it, and a spending limit at the provider too. Set `SMS_PROVIDER_URL`, `SMS_ACCOUNT_SID`, `SMS_PROVIDER_BEARER_TOKEN`, `SMS_FROM`, `SMS_WEBHOOK_SECRET` and `COMMUNICATION_PHONE_CODE_KEY`.

Then staff switch SMS on, and set the price of a part, the limits per day and month for one player and for everybody, and the countries (as prefixes such as `+351`). No country is allowed at first.

## Server funding

Open **Game settings → Server funding** as a superadmin. Standard, personal and nonprofit are public descriptions. The shop, donations and membership have independent controls. All funding features start off.

### Voluntary support

Enable donations and choose the top bar, bottom bar or permanent overview shortcut. The bars use UTC start and end times. Leave either boundary empty for an open interval. Players can also open `/funding` from the menu. A contribution grants no items, currency or membership.

To accept support elsewhere, enter up to eight links, one per line. Replace the examples with accounts you control.

```text
Buy Me a Coffee | https://buymeacoffee.com/example
Ko-fi | https://ko-fi.com/example
GitHub Sponsors | https://github.com/sponsors/example
PayPal | https://paypal.me/example
```

The editor also accepts specific profile or payment links for Patreon, Open Collective, GoFundMe, Liberapay, Stripe Payment Links, PayPal donation buttons and Mollie. Check the destination before announcing it. The external service handles its payments, renewals, receipts and refunds. Universus cannot verify contributions through these links.

### Hosted checkout and membership

1. Start on a test server. Set `PUBLIC_SITE_URL` to the canonical origin and configure `STRIPE_SECRET_KEY` with a test key. Use Stripe’s standard Checkout and portal hosts. The integration uses cards and verifies sessions, subscriptions, invoices, invoice payments, payment intents and charges.
2. Create a separate [Stripe webhook destination](https://docs.stripe.com/billing/subscriptions/webhooks) at `<PUBLIC_SITE_URL>/game-api/api/webhooks/payments/stripe-funding` with the API version listed below. Subscribe to `checkout.session.completed`, `checkout.session.expired`, `checkout.session.async_payment_succeeded`, `checkout.session.async_payment_failed`, `invoice.paid`, `invoice.payment_failed`, `customer.subscription.updated`, `customer.subscription.deleted`, `charge.refunded`, `charge.dispute.created` and `charge.dispute.closed`. Use a distinct signing secret in `STRIPE_FUNDING_WEBHOOK_SECRET`.
3. Configure the [customer portal](https://docs.stripe.com/customer-management/integrate-customer-portal) for payment method management, invoices and cancellation at period end. Keep plan switching, discounts and quantity changes off. Restart the gateway.
4. Choose one to eight suggestions in euro cents and decide whether to accept custom amounts and monthly donations. The range is 100 to 100000 minor units in the chosen currency. Check your operator details, terms and refund information.
5. Start with **Optional** membership for free play. **Required** checks paid time on player game requests. Players keep access to their account, support and billing. Linked seasonal characters use their primary account’s membership. Staff accounts are exempt.
6. Test checkout, renewal, cancellation, failed payment and refund. Only verified membership payments grant access. A successful redirect alone cannot unlock play.
7. For live use, switch to live credentials and a separate live webhook and set `PAYMENTS_LIVE_ENABLED=true`. Keep membership optional until checkout, webhook delivery and the portal work. If players cannot pay, switch back to optional or off. Disabling new payments does not cancel existing subscriptions. Keep the keys, webhook and portal available until all subscriptions are closed.

### Currency preferences

Funding uses EUR by default. Save fixed price multipliers first, for example `USD=1.10,GBP=0.85`, then enable `EUR,USD,GBP`. These examples are illustrative prices. No exchange rate feed is used. A 500 cent base price in this example becomes USD 5.50 or GBP 4.25. Existing subscriptions retain the agreed price. Supported codes are EUR, USD, GBP, CAD, AUD, NZD, CHF, BRL, SEK, NOK, DKK and PLN.

Players can choose a supported currency or use automatic selection. A stored preference takes priority over the account country and browser region when a matching price exists. Billing country is confirmed separately. Dark Matter packs keep their own prices and payment limits. External providers control their own currencies.

## Payments

Optional. Nothing is for sale for money until a provider is configured. Real money also needs `PAYMENTS_LIVE_ENABLED=true` and the details of the seller on the page "Payments" of the admin site.

Try each provider in its test mode first: until now they were tested only against imitations. In production every one needs the address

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

## Sign-in through other sites

Optional. Register the return address `<PUBLIC_SITE_URL>/oauth/callback/<provider>` with `google`, `discord`, `github`, `authentik` or `oidc` at the end. A provider is on when it has a client id and a secret, for example `OAUTH_GOOGLE_CLIENT_ID` and `OAUTH_GOOGLE_CLIENT_SECRET`.

- **authentik** also needs a signing key on its provider, the grant type "authorization code" and `OAUTH_AUTHENTIK_ISSUER`.
- **Any other OpenID Connect provider** needs `OAUTH_OIDC_ISSUER`.
- **Staff roles from groups:** `OAUTH_AUTHENTIK_ROLE_MAP` or `OAUTH_OIDC_ROLE_MAP`. Superadmin is never given this way.

## Check against programs

The site has its own. Cloudflare Turnstile can be offered next to it: `CAPTCHA_PROVIDER`, `CAPTCHA_SITE_KEY`, `CAPTCHA_SECRET`. Name it in the privacy policy.

## Advertising

Optional. Everything is off until staff turn it on, on the page "Ads". Own ads need only pictures and texts. Ads of a network need an account there, its hosts on that page, an entry in the privacy policy, and a text for the question of consent in every language you offer.

## Assistants (MCP)

Optional. Set `MCP_PUBLIC_URL` and `MCP_ALLOWED_HOSTS`; the rest is in [AI assistants](../assistants.md#for-the-operator). For staff you need a contract with the company behind the assistant, because it gets data of players.

## A language model for anti-cheat

Optional. It comments on cases for staff and decides nothing: `ANTICHEAT_LLM_PROVIDER`, `ANTICHEAT_LLM_API_KEY`, `ANTICHEAT_LLM_MODEL`. It needs a contract for the same reason.
