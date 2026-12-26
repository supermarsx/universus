# Before launch

The going-live list: what only the owner can supply or decide. The game runs without most of it, with that part switched off; the last column says what happens then. How to do each thing is in the [guide for server admins](server-admin/README.md).

## Without these, do not let players in

| What | Setting or place | Until then |
| --- | --- | --- |
| Domain name, server, [reverse proxy](server-admin/reverse-proxy.md) with TLS | `PUBLIC_SITE_URL`, `REALTIME_ALLOWED_ORIGINS`, `TRUSTED_PROXIES`, `ADMIN_SITE_URL` | Registration over plain HTTP is refused |
| Public operator details and applicable disclosures | Fill in **Legal notice** in global server settings. Review `/impressum` while signed out. Only enter information intended for publication. | Empty fields are omitted |
| Terms and privacy policy, written with legal advice, and their version | Set `TERMS_VERSION`. The two HTTPS links under **Legal notice** override `TERMS_URL` and `PRIVACY_POLICY_URL`. Check `/terms` and `/privacy-policy` from registration. | Players see placeholders and accept a draft if neither source provides links |
| Minimum age | `MINIMUM_AGE` | 16 |
| [Mail server](server-admin/providers.md#mail), sender address, and SPF, DKIM and DMARC for its domain | `EMAIL_PROVIDER_URL`, `EMAIL_FROM`, `EMAIL_SMTP_USERNAME`, `EMAIL_SMTP_PASSWORD` | Nobody can reset a password or verify an address, and accounts stop after 7 days |
| [Backup](server-admin/backups.md) keys, two safe places for the private one, a second disk | `BACKUP_ENCRYPTION_RECIPIENT`, `BACKUP_DATABASE_PASSWORD`, `BACKUP_LOCATION` | No backups, and upgrades that change the database are refused |
| A copy of `.env` in the same safe places | outside the server | After a loss, second factors and privacy exports cannot be read |
| A copy of the backups on another machine | outside the server | A fire or a thief takes the game and its backups |
| First superadmin, and a second one | [First administrator](server-admin/install.md#first-administrator) | No admin site. Appeals, requests of assistants for staff and some privacy decisions need two people |
| Address where players report a barrier, and somebody who reads it | `ACCESSIBILITY_EMAIL` | No page offers to report one (A11-019), and the site says so in its log |
| Your own values for the checks against cheating and for the limits of staff | Admin site, "Cheating rules" and "Security" | The defaults count. This source is public, so anybody can read them and stay just below |
| Where alerts go, and something outside that asks for `/ready` | `ALERT_WEBHOOK_URL` or `ALERT_EMAIL_TO`; see [Watching](server-admin/monitoring.md) | Alerts are shown only on the server |

## Decisions

| Question | Why it matters |
| --- | --- |
| Who is the legal seller, with which address, contact and tax number, and in which countries does he sell? | Live payments refuse to start without it (PAY-003) |
| How long must records of payments be kept? | There is no default; until staff set it, they are never deleted (RET-004) |
| Is six months enough for every other record, among them the evidence that a privacy request was answered? | [OPEN-B](../specification/spec.md#3-decisions). The daily deletion begins only when staff with the right approve it on the page "Retention" |
| Does the text of a message stay with its recipient when the sender's account is erased? May staff name a person in the reason of a decision? | It does today. Both belong in the privacy policy |
| Who answers privacy requests, and within what time? Who decides on legal holds? | The law sets a deadline. The queue shows it and marks late requests, but somebody has to look; see [Privacy](server-admin/privacy.md) |
| Is there an older installation with real players? | [OPEN-C](../specification/spec.md#3-decisions): then practise the [upgrade](server-admin/upgrade.md) on a copy first |
| Which rules of anti-cheat may ban by themselves? | They are in [spec-accounts-admin.md](../specification/spec-accounts-admin.md); each can be put on trial first |
| What of the optional parts do you want: [payments](server-admin/providers.md#payments), [SMS](server-admin/providers.md#sms), [sign-in through other sites](server-admin/providers.md#sign-in-through-other-sites), [ads](server-admin/providers.md#advertising), [assistants](server-admin/providers.md#assistants-mcp), [a language model for anti-cheat](server-admin/providers.md#a-language-model-for-anti-cheat)? | Each needs an account or contract with a company, and a line in the privacy policy |

The rules marked `NEW` in the [specification](../specification/spec.md#2-how-to-read-a-requirement) were chosen while building. Read them before players get used to them.

## Languages

Somebody who grew up with each language should read its texts, first of all the terms, consents and emails. A missing text is shown in English.

## Last look

- The [list of differences](../specification/spec.md#8-where-the-program-differs) between the specification and the program: accept each, or have it done.
- A [practice restore](server-admin/backups.md#practising).
- A load run and the final journey (OPS-014, REL-003, REL-004). `tests/load` and `tests/e2e` are there for them; no run has been accepted yet.
