# Settings

Settings are lines `NAME=value` in the file `.env`, next to `docker-compose.yml`. After a change:

```bash
docker compose up -d --wait
```

Only what is in this chapter up to [Not passed on by Compose](#not-passed-on-by-compose) has an effect there. Speeds, costs and limits of the game are not here: staff change them on the page "Game settings" of the admin site.

**Default** is what counts while the line is missing or empty. "Required" means that Compose refuses to start without it; `local-env` and `scripts/deploy/deploy.sh` make a value for every required one. With `deploy.sh`, the address of the site and of the proxy come from `.deploy.local/deploy.env` and win over `.env`.

`node scripts/check-documents.mjs` compares these tables with the Compose files and the programs: a name that is missing here, a name that nothing reads, and a wrong default all fail.

## Player site and content

A global superadmin can open **Game settings → Site branding** to set the player site name, a square raster logo, an accent, a default theme and a stylesheet. Existing theme choices take priority. Review scripts as production code before authorizing them on the host. A script runs with a signed-in player's privileges. It stays off the sign-in, staff-view and Admin pages. Never put secrets into public assets.

Open **Game settings → Site content** to add and reorder blocks. Choose a page, placement, language and universe. Use UTC for schedules. Keep work in progress disabled. A published block, including its text, schedule and image, is public even when its placement filters hide it. Do not use this feature for confidential notices. The editor supports up to 50 blocks and a combined 128 KiB. Uploaded raster files share that budget. Links point to local game pages.

The web service caches branding and content together for 20 seconds by default. Choose 0 to fetch on every page request or up to 900 seconds for an infrequently changed site. Changes take effect after the previous cache expires and the next document opens. Loaded blocks enter and leave their scheduled slots without a refresh.

## Fair play

**Game settings → Fair play** sets server defaults. Select a universe to override individual values. Start in observation mode to understand how the rules affect the players. Repeated-attack limits, direct transfer restrictions, language checks, account sitting and empire handover requests ship disabled.

- Repeated attacks use a rolling window. Choose individual targets or combine a defender's sites. Configure war exceptions and the treatment of recalls. Pure espionage probes do not count.
- Direct transport policies cover player deliveries, trade balances, repayment and restrictions on transfers between players of different standings. Review cases before applying sanctions.
- Public language checks use common words as evidence, leave uncertain messages alone and exclude private conversations and alliance chat. The initial setting sends likely mismatches for review.
- Temporary exceptions use comma-separated entries such as `bash:42:2027-01-31`. The middle field is the player ID. Zero covers the entire universe. Dates include the full UTC day. Available rules are `bash`, `transfer` and `language`.
- Account sitting requires a named invite and acceptance. Grant only the emergency actions required. A sitter can start vacation under the normal restrictions or deploy a fleet between the owner's colonies. Either participant can end access.
- Empire handover requests record consent and a staff decision. Approval does not move assets, passwords or account history.

## Protection and assistants

Open **Game settings → Security / scanner protection** for probe, client, unusual request and country counters. Scanner counts are a recent snapshot from the reporting web process. Login counts show active account and address limits. Start with monitor mode. Verify the trusted proxy strips any client-supplied country header, test a known country and check the unknown-country policy before enforcing it. Deny rules take precedence. Health endpoints remain reachable. Probe rejections use HTTP 429. Quarantine is temporary and process-local.

**Shop → Codes** sets the redemption limits. The default allows five failed entries per hour. Repeated guesses reaching 25 in 24 hours trigger a two-hour lock. The initial duration doubles during the first seven days of an account. Repeat incidents within 30 days increase the lock up to six days. Attempts while locked do not extend it. Sign-in remains available.

**Game settings → AI assistants** separates guide questions from optional staff opinions. Configure provider connections on the host. Select model identifiers and lower timeouts or budgets in Admin. HelpBot returns published guide passages and staff remain responsible for reviewing suspected cheating. Computer players use a separate strategy engine.

## Order times

In **Game settings**, search for **Default order times** (`buildings.order_end_time`). Leave it on **Duration** to show the time required for the proposed order alone. **Finish time including queue** uses the server clock and displays the projected date and time in the player's locale. A paused queue has no reliable finish time, so cards show duration.

Set a default for the server and override it for individual universes. In **Settings → Appearance → Order times**, players can choose either display or return to **Universe default**. This changes presentation only. Resource forecasts and active order countdowns keep their own behavior.

A waiting shipyard upgrade does not block unit orders. It waits for the site's accepted unit batches to finish or be cancelled before charging for the upgrade. Once the upgrade starts, that yard cannot take unit orders until the upgrade finishes or is cancelled.

## Galaxy shape

In **Game settings → Gameplay → Galaxy shape**, choose the server default or edit a universe to override it. Reset the universe value to inherit future server changes. The default is **Flocculent spiral** for every galaxy. A fixed shape uses the selected type throughout that universe. The shape only changes the map. System numbers, distances and flight times stay the same.

**Observed mix** assigns a shape from the universe ID and galaxy number. Everyone sees the same map, even after a restart. Players see the map without a shape label or probability. A small universe may contain several similar galaxies.

The mix uses the 5,836 nearby galaxies in [Ann et al., Table 2](https://iopscience.iop.org/article/10.1088/0067-0049/217/2/27). Elliptical and dwarf elliptical galaxies share a renderer. The nine visual styles subdivide those broad groups for gameplay. In particular, the weights for rings, interacting pairs and flocculent spirals are design choices.

## Flexible shop and limited editions

In Game settings, choose **Flexible shop and limited editions**. Each universe inherits the server defaults until you override them. Reset an override to follow the defaults again.

| Rarity | Sales per cosmetic in each universe |
| --- | ---: |
| Common | Unlimited |
| Rare | 250 |
| Epic | 75 |
| Legendary | 5 |

Existing custom server limits and explicit universe overrides survive the change to these defaults. Zero removes a tier limit. A separate global stock limit still applies if set. The shop displays the smaller remaining quantity. Each sale counts once, including purchases before a limit was lowered. Owners keep their items. Gifts issued by staff and earned rewards use only global stock. Anonymous totals survive account deletion. The initial count uses existing purchase records and each buyer’s universe at migration.

Flexible officers, flexible boosters and custom resource packs each start disabled. Enabling one leaves fixed offers in place. Custom orders are personal and require a fresh price confirmation when the offer changes.

- Contracts run for 1 to 60 days by default. The daily rate starts at 50% above the catalogue rate. The surcharge falls with the square of the fraction of the interval left, reaching zero at 60 days.
- A custom pack spends the entire Dark Matter balance when it falls within the configured range (100 to 100,000 by default). The price per unit uses the starter pack as a baseline. The markup falls from 40% to 20% over that range using the same curve. Resource quantities round down.
- If the minimum and maximum coincide, the longest contract or largest pack rate applies. Check inherited limits before changing a server default.

## Planet relocation

In **Game settings → Planets**, turn on relocation only if players should be able to move their own planets. Each universe inherits the server settings until you override individual values.

| Setting | Default | Effect |
| --- | --- | --- |
| Allow planet relocation | Off | Hides player controls and rejects new moves on the server. |
| Relocation cost | 0 | Free at zero, otherwise charged in Dark Matter per successful move. |
| Relocation window | 48 hours | Starts at account creation. Zero removes the age limit. Enabling the feature later does not restart this clock. |
| Moves per account | 1 | Counts successful moves across all colonies. Zero removes the limit. |
| Relocation cooldown | 0 hours | Minimum time between moves across all colonies. Zero allows consecutive moves. |

Players can choose a vacant slot in Galaxy or enter coordinates from Overview. They review the price and destination before confirming. The planet moves immediately with its moon and queues. Fleets, missiles, open trades and vacation mode can block a move. Paid moves require a verified email and follow the server's purchase verification policy.

## Address, terms and age

| Setting | Default | What it does |
| --- | --- | --- |
| `PUBLIC_SITE_URL` | empty | Where players open the site: `https://` and the name, no path. Links in mails and the return addresses of sign-in and payment providers begin with it |
| `REALTIME_ALLOWED_ORIGINS` | required | Address of the site once more. Live updates accept only pages from there |
| `UNIVERSUS_ALLOW_BRANDING_JS` | `false` | Permit a global superadmin to publish JavaScript on signed-in player pages. This code has the privileges of the game client. Leave off unless you trust and review every script. |
| `UNIVERSUS_TRUST_COUNTRY_PROXY` | `false` | Accept the two-letter `X-Universus-Country` header from trusted proxy peers for country rules. The proxy must strip incoming copies and set its own value. Unknown locations use XX. |
| `TRUSTED_PROXIES` | empty | Addresses, networks or names of the reverse proxy, with commas. Only what it writes into `X-Forwarded-For` is believed. If it is empty behind a proxy, all players share one limit for sign-ins |
| `TERMS_VERSION` | empty | Version of your terms. Every player is asked again when it changes. Empty: players accept a "draft" |
| `TERMS_URL`, `PRIVACY_POLICY_URL` | empty | Your texts: `https://...`, or a path of the site. Empty: a placeholder |
| `MINIMUM_AGE` | empty | Minimum age. Empty means 16 |
| `PRIVACY_POLICY_VERSION` | `privacy-v1` | Version of the privacy policy that is stored with each request and consent |
| `HERO_PRELOAD_LIMIT` | `3` | Number of page header images the player site keeps ready per tab. Set to `0` to disable. Values above `8` are capped. Only static site images load on hover, keyboard focus or touch. Data Saver and hidden headers skip this work. |
| `ACCESSIBILITY_EMAIL` | empty | Where players report a barrier. Every page links to it; empty: no link |
| `VERIFICATION_WARNING_DAYS` | empty | Days before the end of the seven days to confirm an address at which players are warned, 1 to 6. Empty means 2 |

## Database

| Setting | Default | What it does |
| --- | --- | --- |
| `POSTGRES_PASSWORD` | required | Password of the owner of the tables. Counts only when the database is created; [how to change it](keys.md#password-of-the-database-owner) |
| `POSTGRES_USER` | `postgres` | The owner. Do not change it later |
| `POSTGRES_DB` | `universus_rpg` | Name of the database. Do not change it later |
| `DATABASE_SERVICE_PASSWORD` | required | Password of `universus_service`, the role of the services. Letters and digits only, for example from `openssl rand -hex 24` |
| `DATABASE_URL_OPTIONS` | empty | `?sslmode=verify-full` with [TLS](keys.md#tls-inside-the-installation) |
| `API_DATABASE_CONNECTIONS` | `16` | Most connections of one API gateway, 4 to 200; see [Capacity](capacity.md) |
| `MIGRATION_WAIT_SECONDS` | `60` | How long the migration waits for the database |
| `MIGRATION_LOCK_TIMEOUT_SECONDS` | `120` | How long it waits for another migration to finish |
| `MIGRATE_WITHOUT_BACKUP` | empty | `yes` changes the database without a dump first. Only if it may be lost |

## Several databases

Leave these empty for one database. How they work together is in [Universes and databases](universes.md#several-databases).

| Setting | Default | What it does |
| --- | --- | --- |
| `SHARD_ID` | empty | Name of the first database. Empty means `shard-1`. Never change it later |
| `SHARD_DATABASES` | empty | The others, as the role of the services: `shard-2=postgres://universus_service:password@host/name`, with `;` between them |
| `DIRECTORY_DATABASE_URL` | empty | Where names are kept unique. May be the first database |
| `SHARD_OWNER_DATABASES` | empty | All of them, the first one too, as the owner of the tables. Only the sharding worker gets it, for moves and migrations |
| `DIRECTORY_OWNER_DATABASE_URL` | empty | The directory as its owner, only if it has a database of its own. Restoring needs it |

## Backups

See [Backups](backups.md).

| Setting | Default | What it does |
| --- | --- | --- |
| `BACKUP_ENCRYPTION_RECIPIENT` | empty | Public keys (`age1...`), with commas. Empty: no backups, and upgrades that change the database are refused. Never put a private key here |
| `BACKUP_DATABASE_PASSWORD` | empty | Password of the role `universus_backup`, which can read everything |
| `BACKUP_LOCATION` | `backup_data` | Folder for the backups, better on another disk, owned by user 70. Default: a volume of this name |
| `BACKUP_VERIFY_IDENTITY_FILE` | `/dev/null` | File with a private key for the daily trial restore. Default: no trial |
| `BACKUP_SERVERS` | `main=database` | Name and Compose service of every PostgreSQL server. Never rename one |
| `BACKUP_ARCHIVE_SECONDS` | `60` | Most seconds of play that the loss of the machine costs |
| `BACKUP_INTERVAL_HOURS` | `24` | Hours between two whole copies |
| `BACKUP_KEEP_DAYS` | `30` | Days until a backup is deleted, at most 180. Erased people are in the backups for that long, and the privacy page says so |
| `BACKUP_PGSSLMODE` | `prefer` | How the backup service uses TLS to the database. `docker-compose.tls.yml` sets what is needed |
| `BACKUP_PGSSLROOTCERT` | empty | Authority for that, as a path inside the container |

## Keys of accounts and sessions

`local-env` makes all of these. How to replace each is in [Keys](keys.md).

| Setting | Default | What it does |
| --- | --- | --- |
| `AUTH_JWT_SIGNING_KEY_ID` | required | Name of the key that signs sessions |
| `AUTH_JWT_PRIVATE_KEY_BASE64` | required | Its private part. Only the API gateway gets it |
| `AUTH_JWT_VERIFICATION_KEYS` | required | Public parts, `name:key`, with commas |
| `AUTH_JWT_ISSUER` | `https://auth.universus.internal` | Name of the issuer in the tokens. It is not an address that has to exist. A change ends all sessions and worker tokens |
| `AUTH_SESSION_DIGEST_KEY` | required | Protects stored sessions and recovery codes. `openssl rand -base64 48` |
| `AUTH_ACTION_TOKEN_KEY` | required | Signs the links in mails and the addresses of planet pictures. `openssl rand -base64 48` |
| `AUTH_SECOND_FACTOR_KEYS` | required | Encrypts second factors: `id:key`, with a key from `openssl rand -base64 32`. **Without it players and staff with a second factor cannot sign in** |
| `COMMUNICATION_EVIDENCE_HMAC_KEY_BASE64` | required | Recognises addresses without storing them. `openssl rand -base64 32` |
| `AUTH_PASSWORD_PEPPER_BASE64` | empty | Optional Base64 secret shared by all gateways. Generate once with `openssl rand -base64 32` and back it up separately from the database. Losing or replacing it requires password resets for accounts hashed with it. |
| `AUTH_PASSWORDS_AT_ONCE` | empty | Passwords checked side by side, 1 to 256; each takes 19 MiB and a processor for a moment. Empty: as many as processors and free memory allow |
| `COOKIE_SECURE` | `true` | Cookies only over https. Leave it |
| `UNIVERSUS_ALLOW_INSECURE_LOCAL_HTTP_COOKIE` | `false` | Allows plain http on your own machine, with `docker-compose.local.yml`. Never on a server |

## Tokens of the workers

They end after 90 days; [renew them every two months](keys.md#every-two-months). Each is good for one service and one purpose, so never use one for another.

| Setting | Default | What it does |
| --- | --- | --- |
| `API_GATEWAY_REALTIME_PUBLISH_TOKEN`, `BOT_WORKER_REALTIME_PUBLISH_TOKEN`, `ANALYTICS_WORKER_REALTIME_PUBLISH_TOKEN`, `NOTIFICATIONS_WORKER_REALTIME_PUBLISH_TOKEN`, `CHAT_WORKER_REALTIME_PUBLISH_TOKEN`, `SCHEDULER_WORKER_REALTIME_PUBLISH_TOKEN`, `SHARDING_WORKER_REALTIME_PUBLISH_TOKEN`, `PRIVACY_WORKER_REALTIME_PUBLISH_TOKEN` | required | Let each service report changes to the realtime gateway |
| `BOT_WORKER_SERVICE_TOKEN` | required | Lets the bot worker give the bots their turns |
| `EMAIL_WORKER_COMMUNICATION_TOKEN_FILE`, `SMS_WORKER_COMMUNICATION_TOKEN_FILE` | required | Files with the tokens of the two senders. [Only user 10001 may read them](keys.md#secret-files) |

## Admin site

See [Staff](staff.md#where-the-admin-site-is).

| Setting | Default | What it does |
| --- | --- | --- |
| `ADMIN_SITE_URL` | `http://localhost:4305` | Where staff open the site: https, no path. Requests for another name get an unknown page. The default follows `ADMIN_WEB_PORT` |
| `ADMIN_SITE_SHARED_PORT` | `false` | `true`: also on the port of the player site, below `PUBLIC_SITE_URL` |
| `ADMIN_WEB_BIND` | `127.0.0.1` | Address of the machine on which the port is open. Never publish it without a proxy that adds TLS |
| `ADMIN_TRUSTED_PROXIES` | empty | As `TRUSTED_PROXIES`, for a proxy in front of the admin API itself. The admin site uses `TRUSTED_PROXIES` |

## Ports of the machine

Change one if it is taken.

| Setting | Default | What it does |
| --- | --- | --- |
| `WEB_PORT` | `8080` | Player site. The only one that players need |
| `ADMIN_WEB_PORT` | `4305` | Admin site, on 127.0.0.1 |
| `API_PORT` | `3300` | API gateway, open on every address of the machine |
| `REALTIME_PORT` | `4304` | Realtime gateway, open on every address |
| `BOT_PORT` | `4301` | Bot API, open on every address |
| `SMS_PORT` | `4303` | SMS API, open on every address |
| `ADMIN_PORT` | `4302` | Admin API, on 127.0.0.1 |
| `MCP_PORT`, `MCP_STAFF_PORT` | `3020`, `3021` | MCP servers for players and staff, on 127.0.0.1 |
| `POSTGRES_PORT` | `5432` | Database, on 127.0.0.1 |
| `CACHE_PORT` | `6379` | Cache, on 127.0.0.1 |
| `MESSAGE_BROKER_PORT`, `MESSAGE_BROKER_MANAGEMENT_PORT` | `5672`, `15672` | Message broker and its page, on 127.0.0.1 |
| `REDIS_PORT`, `RABBITMQ_PORT`, `RABBITMQ_MANAGEMENT_PORT` | empty | Names of before for the three above. They count for one more release, with a warning. Nothing starts if old and new name are set and differ |

Close those that are open on every address in the firewall in front of the machine. Docker goes around the usual firewall tools of the machine itself.

## Message broker

| Setting | Default | What it does |
| --- | --- | --- |
| `MESSAGE_BROKER_USER`, `MESSAGE_BROKER_PASSWORD` | required | Name and password. Letters and digits only, because they become part of an address. The broker has this one account and takes a change at the next `up` |
| `RABBITMQ_USER`, `RABBITMQ_PASSWORD` | empty | Names of before for these two, as [above](#ports-of-the-machine) |

## Email

See [Mail](providers.md#mail). Email is off while `EMAIL_PROVIDER_URL` is empty.

| Setting | Default | What it does |
| --- | --- | --- |
| `EMAIL_PROVIDER_URL` | empty | `smtps://host:465`, `smtp://host:587` (must switch to encryption) or an `https://` address that takes JSON. No name or password in it |
| `EMAIL_FROM` | empty | Sender. Required for SMTP |
| `EMAIL_SMTP_USERNAME`, `EMAIL_SMTP_PASSWORD` | empty | Sign-in at the mail server |
| `EMAIL_SMTP_CA_FILE` | empty | Authority of your own mail server, as a path inside the container. Public ones are not accepted then |
| `EMAIL_PROVIDER_BEARER_TOKEN` | empty | Token for the JSON address |
| `EMAIL_PROVIDER_KEY` | empty | Name of the provider in the records. Empty: chosen by the kind of address |
| `EMAIL_PROVIDER_TIMEOUT_SECONDS` | `15` | How long to wait for the provider |
| `EMAIL_WEBHOOK_SECRET` | empty | Signs the reports about bounces and complaints. Empty: none are accepted |
| `EMAIL_WORKER_UNIVERSE_ID` | empty | Only this universe. Empty: all |
| `EMAIL_WORKER_ID` | `email-worker-1` | Name of the worker. A second one needs another |
| `EMAIL_WORKER_CLAIM_LIMIT` | `8` | Messages on their way at once. Two places are kept for security messages |
| `EMAIL_WORKER_LEASE_SECONDS` | `90` | After this time another worker takes a message over. At least five seconds more than the timeout |
| `EMAIL_WORKER_POLL_MILLIS` | `1000` | Pause between two looks at the queue |
| `EMAIL_WORKER_RETRY_BASE_SECONDS` | `15` | Pause before the second try. It doubles each time, up to an hour |
| `EMAIL_WORKER_HEALTH_PORT` | `3002` | Port of its health check, inside the network only |
| `EMAIL_READINESS_MAX_STALENESS_SECONDS` | `30` | After this time without a round it counts as not ready |

## SMS

See [SMS](providers.md#sms). SMS is off while `SMS_PROVIDER_URL` is empty, and until staff switch it on.

| Setting | Default | What it does |
| --- | --- | --- |
| `SMS_PROVIDER_URL` | empty | `https://api.twilio.com`, or an `https://` address that takes JSON |
| `SMS_ACCOUNT_SID`, `SMS_FROM` | empty | Account and sender at Twilio |
| `SMS_PROVIDER_BEARER_TOKEN` | empty | Auth token at Twilio, or token of the JSON address |
| `SMS_PROVIDER_KEY` | empty | Name of the provider in the records. Empty: chosen by the kind of address |
| `SMS_PROVIDER_TIMEOUT_SECONDS` | `15` | How long to wait for the provider |
| `SMS_WEBHOOK_SECRET` | empty | Checks answers such as STOP. At Twilio the auth token again |
| `COMMUNICATION_PHONE_CODE_KEY` | empty | Makes the codes for phone numbers. `openssl rand -base64 48`; another one than `AUTH_ACTION_TOKEN_KEY` |
| `SMS_WORKER_UNIVERSE_IDS` | empty | Only these universes. Empty: all |
| `SMS_DISPATCH_WORKER_ID` | `sms-api-dispatcher-1` | Name of the sender. A second one needs another |
| `SMS_WORKER_CLAIM_LIMIT` | `8` | Messages on their way at once |
| `SMS_DISPATCH_LEASE_SECONDS` | `90` | As for email |
| `SMS_WORKER_POLL_MILLIS` | `1000` | Pause between two looks at the queue |
| `SMS_READINESS_MAX_STALENESS_SECONDS` | `30` | After this time without a round it counts as not ready |

## Sign-in through other sites

See [Sign-in](providers.md#sign-in-through-other-sites). A provider is on when it has a client id and a secret.

| Setting | Default | What it does |
| --- | --- | --- |
| `OAUTH_GOOGLE_CLIENT_ID`, `OAUTH_GOOGLE_CLIENT_SECRET`, `OAUTH_DISCORD_CLIENT_ID`, `OAUTH_DISCORD_CLIENT_SECRET`, `OAUTH_GITHUB_CLIENT_ID`, `OAUTH_GITHUB_CLIENT_SECRET`, `OAUTH_AUTHENTIK_CLIENT_ID`, `OAUTH_AUTHENTIK_CLIENT_SECRET`, `OAUTH_OIDC_CLIENT_ID`, `OAUTH_OIDC_CLIENT_SECRET` | empty | What the provider gave you |
| `OAUTH_GOOGLE_LABEL`, `OAUTH_DISCORD_LABEL`, `OAUTH_GITHUB_LABEL`, `OAUTH_AUTHENTIK_LABEL`, `OAUTH_OIDC_LABEL` | empty | Name on the button. Empty: the usual one |
| `OAUTH_AUTHENTIK_ISSUER`, `OAUTH_OIDC_ISSUER` | empty | Address of the issuer. At authentik it ends with a slash |
| `OAUTH_AUTHENTIK_SCOPES`, `OAUTH_OIDC_SCOPES` | empty | What to ask for. Empty: `openid profile email` |
| `OAUTH_AUTHENTIK_ROLE_MAP`, `OAUTH_OIDC_ROLE_MAP` | empty | Staff roles from groups: `group=role;other group=other role`. Never superadmin. Empty: off |
| `OAUTH_AUTHENTIK_GROUPS_CLAIM`, `OAUTH_OIDC_GROUPS_CLAIM` | empty | Where the groups are in the answer. Empty: `groups` |
| `OAUTH_AUTHENTIK_EXTRA_HOSTS`, `OAUTH_OIDC_EXTRA_HOSTS` | empty | Other hosts of the provider, with commas, if its keys are not at the issuer |
| `OAUTH_AUTHENTIK_ALLOW_PRIVATE_ADDRESSES`, `OAUTH_OIDC_ALLOW_PRIVATE_ADDRESSES` | empty | `true` only for a provider in your own network |

## Check against programs

| Setting | Default | What it does |
| --- | --- | --- |
| `CAPTCHA_PROVIDER` | empty | `turnstile` offers Cloudflare Turnstile next to the check that the site has itself. Name it in your privacy policy |
| `CAPTCHA_SITE_KEY`, `CAPTCHA_SECRET` | empty | Its two keys |

## Payments

See [Payments](providers.md#payments). A provider is on when all it needs is there.

| Setting | Default | What it does |
| --- | --- | --- |
| `PAYMENTS_LIVE_ENABLED` | `false` | `true` allows real money, once staff have entered seller, terms, countries, age and retention |
| `PAYMENTS_INTERVAL_SECS` | `60` | Seconds between two rounds that ask providers about open orders |
| `STRIPE_SECRET_KEY`, `STRIPE_WEBHOOK_SECRETS` | empty | Key, and signing secrets of the notices. Several secrets with commas |
| `STRIPE_FUNDING_WEBHOOK_SECRET` | empty | Separate signing secret for the [donations and membership endpoint](providers.md#server-funding). Leave empty to disable hosted funding. |
| `STRIPE_CHECKOUT_DOMAIN` | empty | Your own domain for the payment page at Stripe, if you have one |
| `PAYPAL_MODE` | `test` | `test` or `live` |
| `PAYPAL_CLIENT_ID`, `PAYPAL_CLIENT_SECRET`, `PAYPAL_WEBHOOK_IDS` | empty | The app, and the ids of its webhooks |
| `ADYEN_MODE` | `test` | `test` or `live` |
| `ADYEN_API_KEY`, `ADYEN_MERCHANT_ACCOUNT`, `ADYEN_HMAC_KEYS`, `ADYEN_WEBHOOK_USERNAME`, `ADYEN_WEBHOOK_PASSWORD` | empty | Key, account, and what protects the notices |
| `ADYEN_REPORT_API_KEY` | empty | Key of a user that may download reports, to find lost refunds |
| `ADYEN_LIVE_URL_PREFIX` | empty | Needed for real money |
| `MOLLIE_API_KEY` | empty | Key of the website profile |

## Assistants (MCP)

See [Assistants](../assistants.md).

| Setting | Default | What it does |
| --- | --- | --- |
| `MCP_PUBLIC_URL`, `MCP_STAFF_PUBLIC_URL` | empty | Whole address, shown where people make their tokens. For players `<PUBLIC_SITE_URL>/mcp` needs no other proxy. With https it also lets apps ask a player for access |
| `MCP_ALLOWED_HOSTS`, `MCP_STAFF_ALLOWED_HOSTS` | empty | Names under which the servers are reached, with commas. Empty: only localhost |
| `MCP_ALLOWED_ORIGINS`, `MCP_STAFF_ALLOWED_ORIGINS` | empty | Web pages that may call them. Programs that are no web page need nothing here |
| `MCP_TRUSTED_PROXIES` | `rust-web-frontend` | Proxies in front of them. Default: the site |

## Anti-cheat

What counts as suspicious is not set here but on the page "Cheating rules" of the admin site.

> The values that come with the game are in this public source, so anybody can read them. Set your own before real players come, and do not publish them.

| Setting | Default | What it does |
| --- | --- | --- |
| `ANTICHEAT_INTERVAL_SECS` | `300` | Rest between two rounds of the rules |
| `ANTICHEAT_SLICE_INTERVAL_SECS` | `2` | Rest between two short slices of a round |
| `HELPBOT_LLM_PROVIDER` | `off` | Set `generic` or `anthropic` to match questions against guide passages. Also enable HelpBot in the game settings for the intended universe. See [HelpBot configuration](../seasonal-play-and-helpbot.md) |
| `HELPBOT_LLM_API_KEY`, `HELPBOT_LLM_API_KEY_FILE` | empty | Supply a key or a mounted file containing it. Choose one method only |
| `HELPBOT_LLM_MODEL`, `HELPBOT_LLM_ENDPOINT` | empty | The generic provider requires both |
| `HELPBOT_LLM_ALLOW_PRIVATE` | `false` | Allow an endpoint on a private network only for a trusted provider you operate |
| `HELPBOT_LLM_TIMEOUT_SECS` | `15` | Seconds to wait for a guide match |
| `ANTICHEAT_LLM_PROVIDER` | `off` | `anthropic` or `generic`: a language model comments on cases, for staff only. It decides nothing |
| `ANTICHEAT_LLM_API_KEY` | empty | Its key |
| `ANTICHEAT_LLM_MODEL`, `ANTICHEAT_LLM_ENDPOINT` | empty | `generic` needs both |
| `ANTICHEAT_LLM_ALLOW_PRIVATE` | `false` | `true` for a model in your own network |
| `ANTICHEAT_LLM_TIMEOUT_SECS` | `60` | How long to wait for an answer |
| `ANTICHEAT_LLM_DAILY_LIMIT` | `50` | Most questions a day |
| `ANTICHEAT_LLM_MAX_TOKENS` | `8000` | Longest answer |

## Privacy

See [Privacy](privacy.md).

| Setting | Default | What it does |
| --- | --- | --- |
| `PRIVACY_EXPORT_KEYRING_JSON` | required | Keys that encrypt exports: `{"v1:name":"key"}`, each from `openssl rand -base64 32` |
| `PRIVACY_EXPORT_ACTIVE_KEY_ID` | required | The one in use. Begins with `v1:` |
| `PRIVACY_REQUEST_IP_PEPPER` | required | Compares the addresses of requests without storing them. `openssl rand -base64 48` |
| `PRIVACY_WORKER_ID` | required | Name of the worker. A second one needs another |
| `PRIVACY_EXPORT_RETENTION_SECS` | `604800` | How long an export can be downloaded: 7 days |
| `PRIVACY_EXPORT_DELIVERY_TOKEN_TTL_SECS` | `900` | How long the link to it is valid: 15 minutes |
| `PRIVACY_EXPORT_MAX_PLAINTEXT_BYTES` | `16777216` | Size of one file of an export: 16 MiB. A larger export has several |
| `PRIVACY_OUTBOX_RETENTION_DAYS` | `30` | Days until finished jobs are deleted |
| `PRIVACY_RETENTION_INTERVAL_SECS` | `3600` | Seconds between two looks whether old records are due |
| `PRIVACY_WORKER_CLAIM_LIMIT` | `8` | Jobs at once |
| `PRIVACY_WORKER_LEASE_SECS` | `60` | After this time another worker takes a job over. The next two must be below it |
| `PRIVACY_WORKER_JOB_TIMEOUT_SECS` | `55` | Longest time for a job |
| `PRIVACY_WORKER_CLAIM_TIMEOUT_SECS` | `5` | Longest time to fetch jobs |
| `PRIVACY_WORKER_RETRY_DELAY_SECS` | `30` | Pause before the next try |
| `PRIVACY_WORKER_POLL_INTERVAL_MS` | `1000` | Pause between two looks at the queue |
| `PRIVACY_WORKER_READINESS_STALE_SECS` | `30` | After this time without a round it counts as not ready |

## Work in the background

| Setting | Default | What it does |
| --- | --- | --- |
| `SCHED_FLEETS_AT_ONCE` | `16` | Fleets carried out side by side, 1 to 64. Each uses a connection to the database |
| `VACATIONS_INTERVAL_SECS` | `5` | Check up to 100 due vacation schedules on each shard at this interval in seconds. Keep below 60 seconds for plans of exactly 48 hours. |
| `ACCOUNTS_INTERVAL_SECS` | `600` | Seconds between two looks for players to warn about their unconfirmed address |
| `ACHIEVEMENTS_INTERVAL_SECS` | `10` | Seconds between two rounds of achievements |
| `RANKINGS_INTERVAL_SECS` | `900` | Seconds between two rankings |
| `ADS_INTERVAL_SECS` | `600` | Seconds between two rounds that forget who saw which ad |
| `STAFF_INTERVAL_SECS` | `60` | Seconds between two rounds that give planets their production back after a ban, and tell players whose account staff looked at |
| `PLANET_WORKER_THREADS` | empty | Processors for one planet picture. Empty: half of them |
| `PLANET_IMAGE_CACHE_MIB` | `64` | Memory limit per API gateway in MiB for rendered planet and moon images. Set to 0 to disable the memory cache. Maximum 1024. |
| `PLANET_IMAGES_MAX_MB` | `2048` | Largest size of all stored pictures. Those not used for longest go first |

## Live updates

| Setting | Default | What it does |
| --- | --- | --- |
| `REALTIME_WS_QUEUE_CAPACITY` | `64` | Messages that wait for one slow window before it is closed |
| `REALTIME_WS_MAX_SUBSCRIPTIONS` | `32` | Channels of one window |
| `REALTIME_WS_HEARTBEAT_INTERVAL_SECS` | `30` | Seconds between two signs of life |
| `REALTIME_WS_IDLE_TIMEOUT_SECS` | `90` | After this time without an answer a window is closed. Your proxy must wait at least as long |

## Site as an app

| Setting | Default | What it does |
| --- | --- | --- |
| `SERVICE_WORKER` | `on` | The worker in the browsers of players keeps files of the site and shows a page while there is no connection. `off` takes it out of every browser again; see [When something is broken](troubleshooting.md#the-game-behaves-oddly) |

## Monitoring

Only with `--profile monitoring`; see [Watching](monitoring.md).

| Setting | Default | What it does |
| --- | --- | --- |
| `GRAFANA_ADMIN_PASSWORD` | required | Password of `admin`, also required without the profile. Counts only at the first start |
| `GRAFANA_PORT`, `PROMETHEUS_PORT`, `ALERTMANAGER_PORT` | `3000`, `9090`, `9093` | Ports, on 127.0.0.1 |
| `PROMETHEUS_RETENTION` | `30d` | How long figures are kept |
| `ALERT_WEBHOOK_URL` | empty | Where alerts go, as JSON |
| `ALERT_EMAIL_TO`, `ALERT_EMAIL_FROM`, `ALERT_SMTP_HOST`, `ALERT_SMTP_USERNAME`, `ALERT_SMTP_PASSWORD` | empty | Alerts by mail. The host with its port: `host:port` |

## Two of every service, and TLS

| Setting | Default | What it does |
| --- | --- | --- |
| `SITE_HOST` | empty | With `docker-compose.scale.yml`: name of the site, if players reach the machine without another proxy |
| `ACME_EMAIL` | empty | Address for the certificate from Let's Encrypt |
| `HTTP_PORT`, `HTTPS_PORT` | `80`, `443` | Ports for that |
| `INTERNAL_TLS_DIR` | required | With `docker-compose.tls.yml` only: folder with the certificates; see [TLS](keys.md#tls-inside-the-installation) |

## Not passed on by Compose

The programs read these too, but `docker-compose.yml` sets them itself or leaves them out, so a line in `.env` changes nothing. They are for services that run without Compose. To change one with Compose, write a file `docker-compose.override.yml`, which `docker compose` adds by itself as long as neither `-f` nor `COMPOSE_FILE` is used:

```yaml
services:
  rust-api-gateway:
    environment:
      RUST_LOG: warn
```

With `deploy.sh`, the same goes into `.deploy.local/compose.yml`.

| Setting | Default | What it does |
| --- | --- | --- |
| `RUST_LOG` | `info` | How much is written to the log: `error`, `warn`, `info`, `debug` |
| `UNIVERSUS_ENV`, `APP_ENV`, `RUST_ENV` | `production` | Kind of installation. The first one that is set counts. `development` allows what is unsafe on a server |
| `LISTEN_ADDRESS` | `127.0.0.1` | Address on which a service listens; the images set `0.0.0.0`. See [Without containers](install.md#services-without-containers) |
| `METRICS_PORT` | empty | Port for `/health`, `/ready` and `/metrics`. Compose: 9464. Never publish it |
| `DATABASE_URL` | none | Address of the database |
| `CACHE_URL` | none | Address of the cache: `redis://host:6379`, or `rediss://` with TLS |
| `MESSAGE_BROKER_URL` | none | Address of the message broker: `amqp://user:password@host:5672`, or `amqps://` with TLS |
| `DATABASE_CA_FILE`, `CACHE_CA_FILE`, `MESSAGE_BROKER_CA_FILE` | none | Authority of each server's certificate. `docker-compose.tls.yml` sets them. Without one, public authorities count |
| `REDIS_URL`, `RABBITMQ_URL`, `REDIS_CA_FILE`, `RABBITMQ_CA_FILE` | none | Names of before for these four. They count for one more release, with a warning. A service does not start if old and new name are set and differ |
| `CACHE_TLS_CERT_FILE`, `CACHE_TLS_KEY_FILE`, `MESSAGE_BROKER_TLS_CERT_FILE`, `MESSAGE_BROKER_TLS_KEY_FILE` | none | Certificate and key of the two servers themselves. `docker-compose.tls.yml` sets them. With them, both refuse connections without TLS |
| `API_GATEWAY_URL`, `ADMIN_API_URL`, `REALTIME_GATEWAY_URL`, `BOT_API_URL`, `MCP_GATEWAY_URL`, `PRIVACY_WORKER_INTERNAL_URL`, `SERVER_ENDPOINT` | set by Compose | Where the services find each other |
| `COMMUNICATION_SERVICE_TOKEN_FILE`, `PLATFORM_EVENTS_SERVICE_TOKEN` | set by Compose | The worker tokens from above, under the name that the program reads |
| `AUTH_TOKEN_ISSUER`, `AUTH_TOKEN_AUDIENCES`, `AUTH_STAFF_TOKEN_AUDIENCES`, `AUTH_EXPECTED_AUDIENCE` | set by Compose | Who makes tokens, for whom, and which ones a service accepts. See [Signing keys](keys.md#how-the-tokens-work) |
| `AUTH_ALLOW_LEGACY_HS256`, `JWT_SECRET` | off | Simple tokens for development with cargo. Refused in production |
| `JWT_EXPIRY_SECONDS`, `REFRESH_EXPIRY_SECONDS` | `900`, `2592000` | How long a session lasts without and with renewing |
| `MAX_SESSIONS_PER_USER` | `5` | Sessions of one player at once |
| `AUTH_LOGIN_ACCOUNT_FAILURE_LIMIT`, `AUTH_LOGIN_IP_FAILURE_LIMIT` | `5`, `20` | Failed sign-ins for one account and one address before a pause |
| `AUTH_LOGIN_WINDOW_SECONDS`, `AUTH_LOGIN_BLOCK_SECONDS` | `900` | Time in which they are counted, and the pause |
| `AUTH_REGISTRATION_IP_ATTEMPT_LIMIT` | `5` | New accounts from one address before a pause |
| `AUTH_REGISTRATION_IP_WINDOW_SECONDS`, `AUTH_REGISTRATION_IP_BLOCK_SECONDS` | `3600` | Time in which they are counted, and the pause |
| `BCRYPT_COST` | `12` | Only for old passwords |
| `GAME_LOOP_INTERVAL_SECS` | `5` in Compose | Seconds between two looks for finished building, research and ship orders |
| `FLEET_SCHEDULER_INTERVAL_SECS` | `1` in Compose | The same for fleets |
| `MOON_DESTROY_INTERVAL_SECS` | `10` in Compose | The same for attacks on moons |
| `STORAGE_ALERT_INTERVAL_SECS` | `15` | Seconds between checks for planets due for a storage warning |
| `MISSILE_SCHEDULER_INTERVAL_SECS`, `MARKET_INTERVAL_SECS`, `ALLIANCE_WARS_INTERVAL_SECS`, `UNIVERSE_MERGE_INTERVAL_SECS` | `10`, `60`, `60`, `5` | The same for missiles, trades, wars and merges |
| `SHARD_HEALTH_INTERVAL_SECS` | `60` in Compose | Seconds between two looks at the databases |
| `SCHED_TASK_LEASE_SECS`, `SCHED_TASK_RETRY_DELAY_SECS`, `SCHED_TASK_MAX_ATTEMPTS` | `30`, `15`, `3` in Compose | When a task is taken over, tried again and given up |
| `SCHED_JOB_TIME_LIMIT_SECS` | `120` | Longest time for one round of a job |
| `SCHED_RUNTIME_MAX_INFLIGHT` | `32` | Tasks at once |
| `SCHEDULER_WORKER_ID`, `SCHED_TENANT_ID`, `SCHED_QUEUE_NAME`, `SCHED_REGION` | `app-scheduler-worker`, `tenant-default`, `scheduler.default`, `global` | Names in the log |
| `SCHEDULER_RUN_ONCE`, `PRIVACY_WORKER_RUN_ONCE`, `CHAT_CLEANUP_RUN_ONCE`, `NOTIFICATION_CLEANUP_RUN_ONCE` | `false` | One round, then the program ends |
| `BOT_WORKER_INTERVAL_MS`, `BOT_WORKER_MAX_INFLIGHT`, `BOT_HTTP_TIMEOUT_SECS` | `60000`, `8`, `30` | Turns of the bots |
| `BOT_WORKER_TENANT_ID`, `BOT_WORKER_TENANT_NAME` | see the program | Names in the log |
| `CHAT_CLEANUP_INTERVAL_SECS` | `300` in Compose | Seconds between two rounds of cleaning the chat |
| `NOTIFICATION_CLEANUP_INTERVAL_SECS`, `NOTIFICATION_ARCHIVE_RETENTION_DAYS`, `NOTIFICATION_BATCH_SIZE` | `900`, `30`, `1000` | Cleaning old notices |
| `ANALYTICS_BATCH_SIZE`, `ANALYTICS_BATCH_WAIT_MS`, `ANALYTICS_QUEUE_NAME`, `ANALYTICS_QUEUE_DISABLED` | `100`, `1000`, see the program, `false` | How usage events are collected |
| `REALTIME_POLL_INTERVAL_MS` | `500` | How often the realtime gateway looks for events, 50 to 5000 |
| `PRIVACY_WORKER_UNIVERSE_ID` | none | Only this universe |
| `PRIVACY_WORKER_HEALTH_ADDR` | `0.0.0.0:3010` in Compose | Address and port of the privacy worker. Comes before `LISTEN_ADDRESS` |
| `PRIVACY_EXPORT_KEY_ID`, `PRIVACY_EXPORT_KEY_BASE64` | none | Older form of the export key. Use the keyring |
| `PLANET_WORKER_HEALTH_PORT`, `SHARDING_WORKER_HEALTH_PORT` | `3011`, `3012` | Ports of two health checks |
| `SHARD_STALE_AFTER_SECS` | `120` in Compose | After this time a database that says nothing counts as gone |
| `SERVER_REGION`, `SERVER_MAX_CAPACITY` | `global`, `100000` | What the sharding worker reports about this machine |
| `MIGRATION_COMMAND`, `MIGRATION_SQL_DIR` | set by the image | How the sharding worker brings a database up to date |
| `SMS_WORKER_UNIVERSE_ID` | none | Older form of `SMS_WORKER_UNIVERSE_IDS` |
| `ANTICHEAT_LLM_API_KEY_FILE` | none | File with the key instead of the key. The payment keys above work the same way, with `_FILE` behind the name |
| `STRIPE_TEST_BASE_URL`, `PAYPAL_TEST_BASE_URL`, `ADYEN_TEST_BASE_URL`, `MOLLIE_TEST_BASE_URL` | none | Imitations of the payment providers, for tests |
| `DRAW_THREADS` | `8` | Threads of `draw_objects`, the tool with which developers draw the pictures of the game. No service reads it |
| `ASSETS_DIR` | `assets` | Folder of the pictures of the site |
| `LOST_HOST_FORMAT`, `LOST_DATABASE_FORMAT` | set by `recover.sh` | Where a restore finds the second copy of the databases |

## For the command `universus`

`universus init` writes these into `.deploy.local/deploy.env`. They do not belong in `.env`, except for `DEPLOY_PROJECT` and `COMPOSE_FILE`. See [The command](command.md).

- `PROJECT` is the name of the installation. Never change it after the first deploy.
- `SITE` says where players come in: `proxy` (also if the line is missing), `ports` or `local`.
- `ENGINE` is `docker`, `podman` or `systemd`. Without it, the one that is found.
- `PORTS` is written by `init --adopt`: every port of the machine that leads to a service, such as `rust-web-frontend=0.0.0.0:8080:3005`, or `none`. With this line, ports and names of the containers stay as they were. Without it, only the site and the admin site have a port, on 127.0.0.1.
- `FILES` is written by `init --adopt`, too: further Compose files that the game was started with, with commas between them.
- `PROGRAMS` is the folder with the built programs, for `systemd` only.
- `HOST` is for your own computer only, and alone in the file: `user@server:/directory`.

| Setting | Default | What it does |
| --- | --- | --- |
| `SITE_URL` | none | Where players open the site |
| `PROXY_NETWORK`, `PROXY_CONTAINER`, `SITE_ALIAS` | none | With `SITE=proxy`: the network of the proxy, its container, and the name of the site there |
| `EXTRA_TRUSTED_PROXIES` | empty | Further proxies in front of that one |
| `IMAGE_SOURCE` | build | Set to `ghcr` to pull [prebuilt Docker images](../ghcr.md) for this checkout |
| `BUILD_JOBS` | half of the processors | Processors for the compiler. Another number compiles everything again |
| `SERVICE_CPUS`, `DATABASE_CPUS`, `DATABASE_MEMORY` | `2`, `4`, `4g` | Most processors for each service and for the database, and its memory |
| `MIN_FREE_GB` | `60` | A deploy does not begin with less free disk space |
| `DEPLOY_PROJECT` | written by `deploy` | In `.env`: to which installation the file belongs |
| `COMPOSE_FILE` | none | In `.env`: further Compose files, such as `docker-compose.tls.yml` |

The command reads these from the shell that starts it.

| Setting | Default | What it does |
| --- | --- | --- |
| `UNIVERSUS_PROGRAM` | none | A program that you built yourself, for the starter |
| `UNIVERSUS_ROOT` | set by the starter | The checkout |
| `UNIVERSUS_UPDATE_FROM` | set by `update` | The version to go back to |
| `UNIVERSUS_UPDATE_ASK` | set by `update` | `yes`: ask before a change of what can be reached from outside |
| `NO_COLOR` | none | No colours |
| `DOCKER_HOST` | none | Docker of another machine; good for looking only |
