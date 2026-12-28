# Accounts, administration, anti-cheat, MCP and privacy

Part of the [specification](spec.md). Tags are explained in [section 2 there](spec.md#2-how-to-read-a-requirement). The test of each requirement is in [requirement-tests.md](requirement-tests.md). Where the program does less than a requirement, [section 8 of spec.md](spec.md#8-where-the-program-differs) says so.

## 1. Identity

- **IDN-001** [CODE] A username has 3 to 32 ASCII letters, digits, `_` or `-`, unique without regard to case. An email address has at most 254 characters.
- **IDN-002** [CODE] A password has at least 8 characters with an upper-case letter, a lower-case letter and a digit, and at most 1,024 bytes. It is stored only as an Argon2id hash.
- **IDN-003** [OPEN-D, NEW] Registration asks for acceptance of the terms and confirmation of the minimum age (`MINIMUM_AGE`, 16 if empty). When the version of the terms (`TERMS_VERSION`) changes, each player is asked once at the next visit, and the privacy functions stay open meanwhile. The age and the wording need legal advice.
- **IDN-004** [UD16] A new account gets a verification link by email, valid 24 hours and usable once. (24 hours is `NEW`.)
- **IDN-005** [NEW] An unverified account can play but cannot buy, trade, send messages, chat or start joint attacks (`email_unverified`). After 7 days it must verify before playing on (`verification_required`). A warning comes 2 days before (`VERIFICATION_WARNING_DAYS`, 1 to 6).
- **IDN-006** [PLAN] Changing the email needs the password and a confirmation through the new address. The old address is told and can undo the change for 7 days. The link to the new address is valid for 24 hours. (The undo and the 24 hours are `NEW`.)
- **IDN-007** [PLAN] A password reset link works once and expires after 1 hour. The answer is the same for known and unknown addresses. It never comes before 400 ms, so that its time tells nothing either. An address block can ask 10 times an hour, an account 3 times, and for confirmation mails 5 times. A completed reset ends all sessions. (The numbers are `NEW`.)
- **IDN-008** [PLAN] Changing the password needs the current one and ends all other sessions.
- **IDN-009** [CODE] Failed logins: 5 per account and 20 per address in 15 minutes block further tries for 15 minutes. Registration: 5 per address an hour, then an hour of waiting. Confirming the password while signed in: 5 wrong tries in 15 minutes. At most 4 passwords are checked at once; more get 503, which does not count as a failure. The limits are settings. (All after the first sentence but the 5 registrations is `NEW`.)
- **IDN-010** [PLAN] 25 failed logins from address A must not block address B behind the same proxy.
- **IDN-011** [PLAN] The client address is taken from a header only if the request comes from a configured proxy. A forged header is ignored.
- **IDN-012** [PLAN] Failed login answers do not reveal whether the account exists.
- **IDN-013** [CODE, NEW] An account has at most 5 sessions in the game (a setting, 1 to 100) and, counted apart, 5 at the admin site; one more ends the oldest of its kind. An access token lasts 15 minutes and a refresh token 30 days. A used refresh token cannot be used again, and its reuse ends the session.
- **IDN-014** [PLAN] Tokens are in `Secure`, `HttpOnly` cookies, with `SameSite=Lax` at the player site and `SameSite=Strict` at the admin site. No answer that reaches a script in the browser contains one, except an MCP token shown once and the token for an appeal (ANT-010). Answers from server to server may.
- **IDN-015** [PLAN] The player sees their sessions with device, approximate time and address, and can end one or all.
- **IDN-016** [PLAN] Every service checks that a session is still live. A logout, ban or password change takes effect in all of them within seconds.

### Second factor

- **IDN-017** [UD16, PLAN] A player can enrol a TOTP app after confirming the password and one valid code.
- **IDN-018** [PLAN] A code is accepted once and only for its 30-second step, one before or one after. Reuse is refused.
- **IDN-019** [PLAN, NEW] Enrolment gives 10 recovery codes, shown once, stored hashed, each usable once.
- **IDN-020** [NEW] Five wrong codes in 15 minutes block the second factor for 15 minutes.
- **IDN-021** [PLAN] Removing or replacing the second factor needs the password and a valid code or recovery code, and is announced by email.
- **IDN-022** [PLAN] Sensitive actions need a sign-in proof ("step-up") not older than 10 minutes: password, email, second factor, linked logins, tokens, erasure, export. (10 minutes is `NEW`.)

### Linked logins

- **IDN-023** [UD16, PLAN] Any OpenID Connect provider can be configured with discovery and PKCE. Presets: authentik, Google, Discord and GitHub. (The last three come from the plan.) The provider must sign its tokens with a key of its own. A sign-in there must be finished within 10 minutes, and one address can start 30 in 15 minutes. Google, Discord and GitHub cannot prove that somebody just signed in, so they do not count as step-up. (The last three sentences are `NEW`.)
- **IDN-024** [PLAN] A wrong state, nonce, issuer, audience, signature or an expired token is refused.
- **IDN-025** [PLAN] An address that the provider has not verified never opens or links an existing account. A verified one links only after the player signs in to that account.
- **IDN-026** [PLAN] The player can link and unlink providers. The last way to sign in cannot be removed.
- **IDN-027** [PLAN] authentik groups can be mapped to staff roles. A mapping can never grant superadmin, and losing the group removes the role at the next sign-in. A role that came this way ends 24 hours after the last sign-in at the provider. (The 24 hours are `NEW`.)
- **IDN-028** [PLAN] A login through a provider does not replace the admin second factor (ADM-007).
- **IDN-029** [PLAN] A complete login is proved against a disposable authentik container.
- **IDN-030** [NEW] A provider that is unavailable leaves password login working and shows a clear message.

### Challenge against automatic logins

- **IDN-031** [OLD, PLAN] After 3 failures the login, registration and reset forms ask for a proof-of-work challenge computed on the player's device (`challenge_required`), bound to the form and the client. (The 3 is `NEW`.)
- **IDN-032** [PLAN] A challenge works once, for one form, and expires after 5 minutes. (5 minutes is `NEW`.) It must have an accessible form and need no puzzle.
- **IDN-033** [PLAN] A third-party CAPTCHA is optional, off by default, and follows ADS-005 if it loads third-party script. Cloudflare Turnstile is the only one supported. (`NEW`)

## 2. Admin site

- **ADM-001** [UD3] The admin site is a separate application (`app-admin-web`). Player pages contain no admin page, script, link or text.
- **ADM-002** [UD3] It can listen on its own port or share the main port. Both use the same code and pass the same tests.
- **ADM-003** [UD3, PLAN] Its address contains a random slug of at least 128 bits, created at first start and shown only on the host.
- **ADM-004** [PLAN] A wrong or missing slug gets exactly the answer of any unknown page: same status, body and headers, with no measurable difference in time.
- **ADM-005** [PLAN] The slug can be rotated from the host or by a superadmin. Old addresses stop working at once, and all staff sessions end. On the host: `service staff address` and `service staff rotate-address`. (The commands are `NEW`.)
- **ADM-006** [CC] The slug is an extra layer only. With the slug known, a player and an admin without a second factor are both refused.
- **ADM-007** [CC, PLAN] Every admin needs a second factor. Without one, only the enrolment page opens, and only after a one-time code from another admin or the host, valid for one hour. On the host: `service staff superadmin`, `code`, `reset-second-factor`, `allow-all-addresses` and `list`. (The hour and the commands are `NEW`.)
- **ADM-008** [CC, NEW] An admin session ends after 15 minutes without use and after 8 hours in any case. Both are settings (5 to 60 minutes, 15 minutes to 24 hours).
- **ADM-009** [CC] Destructive actions need a step-up not older than 5 minutes (a setting, 1 to 15): bans, changes of balance, stock or buildings, refunds, role changes, erasure and other decisions about privacy, viewing the game as a player, closing and merging universes, planet moves, shard moves, migrations, slug rotation, and changes of the settings for security, shop and privacy. Ordinary game settings, recalling a fleet, warnings and mutes need none. (5 minutes and the details are `NEW`.)
- **ADM-010** [CC] An optional list of allowed addresses can restrict the site. A change that would lock out the admin who makes it is refused.
- **ADM-011** [PLAN] The admin cookie has its own name and path. A player cookie is useless on the admin site, and the reverse.
- **ADM-012** [PLAN] Admin pages send a strict content security policy, forbid framing and indexing, and send no referrer.
- **ADM-013** [PLAN] No public page, header, script, error, log for players, or image address reveals the slug.
- **ADM-014** [CC, PLAN] Every admin action, including a refused one and the opening of private data, writes an audit entry: time, admin, role, action, target, reason, address, result. Secrets are left out. Of equal refusals (person, route, reason) the first 5 in an hour are entries of their own, at most 100 for a person and hour; the rest become one entry with their number, so that a flood of them cannot hide anything. Requests without a sign-in are not recorded. (The last two sentences are `NEW`.)
- **ADM-015** [PLAN] The audit entry is written in the same transaction as the change. If it cannot be written, the change is rolled back. For staff routes of the API gateway and the bot API, whose changes run in the transactions of the game, an entry "requested" is written before the change, and nothing starts without it; a second entry has the result. A request without a result is shown as unclear after 2 minutes. (The last two sentences are `NEW`.)
- **ADM-016** [PLAN] Audit entries cannot be changed or deleted through any interface. Only the retention job removes them (RET-002, OPEN-B).
- **ADM-017** [PLAN] The first superadmin is created on the host. No default account or password exists.
- **ADM-018** [OLD] The dashboard shows online players, queues, delays, errors and service state from real metrics, and its counts equal direct database counts.

## 3. Roles

- **RBA-001** [UD18] Access is decided by permissions, granted through roles, checked on the server for every admin route.
- **RBA-002** [CODE, PLAN] Default roles are listed below. The first seven exist in the seed data; the last three are added by the plan.
- **RBA-003** [PLAN] An admin with the right can create, copy, change and delete custom roles. Default roles can be copied, but not changed or deleted.
- **RBA-004** [PLAN] Nobody can grant a role or permission they do not hold themselves.
- **RBA-005** [PLAN] The last superadmin cannot be removed, demoted, banned or erased, even by two simultaneous requests.
- **RBA-006** [PLAN] Removing a permission takes effect on the next request.
- **RBA-007** [PLAN] A generated test runs every admin route against every role. A route without a declared permission fails the build.
- **RBA-008** [PLAN] The site shows only what the role allows, and the server refuses the rest with 403.
- **RBA-009** [NEW] A role can be limited to certain universes, except superadmin. Whoever holds a limited role can pass it on only with the same limits.
- **RBA-010** [NEW] A role grant can have an end date, except superadmin.
- **RBA-011** [PLAN] Role changes need step-up and are audited with the old and new state.
- **RBA-012** [NEW] Except for authorized local gameplay edits and their review (ACT-020), staff cannot act on their own player account (`own_account`), nor on staff whose role is not below theirs (`target_outranks`). What is worth something is also refused for their household (ACT-020).

| Role | Purpose | Permissions |
| --- | --- | --- |
| superadmin | Everything | All rights. Only this role controls security settings, migrations, the MCP server for staff and approval of its requests. |
| super_game_master | Runs the game | Read-only player view (ACT-011), player read, personal data, write, ban, tag; settings; events; resources; monitoring; reports; alliances; fleets; manage admins; shop; universes; bots; SMS settings; analytics with export. Not: mute, warn, moderate content, audit |
| game_master | Runs events and helps players | As above without monitoring write, reports write, managing admins, shop settings, bots, changing settings, SMS settings and analytics export |
| super_mod | Leads moderation | Player read, mute, warn, tag; moderate content; reports read and write; monitoring read; analytics |
| mod | Moderates | As super_mod without writing reports and analytics |
| community_mod | Moderates community chat | Staff chat, player lookup, mute and content moderation |
| auditor | Reviews | Monitoring read; audit read; settings read; shop figures; analytics |
| support | Helps players | Player read, personal data and assist; reports read; tickets; analytics |
| finance | Payments and refunds | Player read; orders, refunds, reconciliation, financial retention; prices in real money, with superadmin the only role that may change them (`NEW` detail) |
| privacy_officer | Privacy requests | Requests, holds, approvals, retention (`NEW` detail) |
| ads_manager | Advertising | Placements, campaigns, consent totals (`NEW` detail) |

## 4. Admin actions

Every action must really change the database and write one audit entry naming the admin (UD14).

- **ACT-001** [UD14, OLD] Find players by name, id or email, and see planets, resources, fleets, research, sessions, orders, cases and history, as far as the role allows.
- **ACT-002** [PLAN] Ban a player for a time or for good, with a reason. The ban ends all sessions and sockets within seconds and blocks login. The player sees reason, end and how to appeal.
- **ACT-003** [PLAN] A ban ends by itself at its time, and access returns.
- **ACT-004** [PLAN, NEW] Planets of a banned player are protected as in vacation, and production stops.
- **ACT-005** [PLAN] Unban with a reason.
- **ACT-006** [OLD, PLAN] Add or remove resources and units, or set building levels, with a reason. A result below zero is refused (`below_zero`). The player gets a notice. (Building levels are `NEW`.)
- **ACT-007** [NEW] Adjustments of Dark Matter need the right to refund and are ledger entries.
- **ACT-008** [OLD, PLAN] Recall a fleet of a player. Rules as FLT-016. Staff can also retry a fleet that is stuck, send it home, and refund an order that failed. (The last sentence is `NEW`.)
- **ACT-009** [OLD, PLAN] Move a planet with its moon to a free position. It is refused while fleets are on the way to or from it.
- **ACT-010** [PLAN] Work through a queue of reports: assign, decide, tell the reporter. Two moderators cannot decide the same case.
- **ACT-011** [OLD, PLAN] View the game as a player ("impersonation"), read-only. Every write is refused by the server, a banner is shown, the session ends after 15 minutes, and the player is told afterwards. Only a Superadmin or a Super Game Master with access to that universe may start or continue a view. The same audited, read-only view works for active and paused bots from the bot directory. The bot account itself cannot sign in. It needs a right of its own, a reason and a step-up; the link that opens it is valid for 60 seconds. (15 minutes and the last sentence are `NEW`.)
- **ACT-012** [PLAN] In that view, private messages, payment data and security settings are hidden.
- **ACT-013** [OLD] Change settings with Use Default (SET-001 to SET-008).
- **ACT-014** [PLAN] Start and end maintenance per universe with a text in each language.
- **ACT-015** [OLD] Create, open, close and merge universes (UNI-004 to UNI-010).
- **ACT-016** [PLAN] Search the audit by admin, action, target and time, and export the result as CSV, up to 10,000 rows at a time. (The format is `NEW`.)
- **ACT-017** [NEW] Warn a player. A warning arrives in the inbox and stays in the player's case history.
- **ACT-018** [PLAN] Configure payments, ads, promotions, bots, email, SMS, MCP policy, roles and retention. Secrets can be written but never read back.
- **ACT-019** [NEW] An action on several players at once (up to 200) shows the number affected and needs a second confirmation.
- **ACT-020** [NEW] Staff cannot grant value to another household member (`own_household`). Locally signed-in global administrators with a protected admin or superadmin role can adjust their own Dark Matter, resources, units, buildings and research in either direction, manage construction orders, relocate planets, manage flights and grant rewards, boosters, cosmetics, badges and achievements. The player sheet warns about self-edits. Other self-targeted value changes including refunds are refused (`own_account`). Identity, reason, audit, limits and approval rules still apply. A peer Superadmin outside the household may review the grant. Two accounts count as one household if they have the same mailbox, if one declared the other, or if they were found to play over the same access and staff did not judge that to be nothing; one sign is enough. On another shard only the mailbox is compared. Every route of staff says what it is worth, and one that does not say so does not compile.
- **ACT-021** [NEW] Dark Matter by staff follows one set of rules, whether as an adjustment, a reward, a badge or an achievement: the right, a reason, a step-up, an entry in the log, and a limit per member of staff in 24 hours. The limit is a security setting, 10,000 unless changed, from 0 to 1,000,000. What goes above it waits up to 7 days for a second member of staff with the same right, and nothing is given before. The API for players gives nothing to anybody, whatever the role.
- **ACT-022** [NEW] Prices of packs in real money, and codes and sales for payments, can be changed only by finance and superadmin (`payments:prices`), with a reason, a step-up and an entry in the log.
- **ACT-023** [NEW] Whoever set a price, a code, a sale or the rewards of a season gains nothing from it, and neither does their household (`own_price`). A season gives them their place without the reward.
- **ACT-024** [NEW] Whoever has the right to refund can give a player an achievement, a badge or a reward from the player's page. The choice shows secret entries and what the player already has, also to staff who may not read the catalogue. These are presents, and a player who is banned or on legal hold gets none, both when it is asked for and when staff approve it under MCP-011. An adjustment of Dark Matter is a correction or a refund, not a present, and stays possible for them. Whether there is a legal hold is told only to staff who may read about them (`privacy:read`): they are told the cause (`player_held`, `player_banned`). Everybody else gets one refusal for both (`gift_not_possible`), because a code of its own for a ban would give the hold away. The answer to an assistant and the audit log always hold that one. The entry `privacy.hold`, written when staff set or end a hold, stays visible to everybody who may read the audit log: checking what staff did is the task of an auditor.
- **ACT-025** [NEW] Whatever staff can do through the admin API they can do on a page of the admin site. A route that no page calls is on a short list with the reason, for example because it is for another service or for an assistant. A test compares both and fails if a route is on neither side.
- **ACT-026** [NEW] Everybody can read about incidents on the page `/status` of the player site, also without signing in: the open ones and those that ended in the last 30 days. Public are title, text, state and times, and nothing else: no name of staff, no note, no severity, no affected part and no number. Title and text appear as staff wrote them, marked as their own words; everything around them is in the language of the reader. Before staff publish an incident or a change of it they see a preview of what everybody will read, and confirm it with a reason. While an incident is open, every page of the game shows one line with a link. The answer is kept for 15 seconds, and each address or player may ask 120 times a minute. If the status cannot be read, the page `/status` says so, and the pages of the game go on without the line. With several databases, incidents are kept in the first one only, and all players read them there.

### Account age and inactivity

The minimum age for an action counts hours since registration. The global
defaults are zero. Each universe can override each limit separately from
0 to 8,760 hours. The server checks the age when accepting the action.

| Setting | Restricted actions | Still available |
| --- | --- | --- |
| `access.trade_min_age_hours` | Posting an offer and completing a trade for either party | Cancelling an offer |
| `access.chat_min_age_hours` | Sending messages to chat channels | Reading and reporting |
| `access.attack_min_age_hours` | Attacks, joint attacks, moon destruction and missile strikes | Flights already launched |

The global `auth.inactivity_enabled` switch adds a staff review filter to
Players for staff with personal data access. It starts off. With the default
thresholds, a warning appears after 23 full days without activity, the account
becomes inactive at 30 days and long inactive at 90 days. The warning lead,
inactivity threshold and additional grace period are configurable. Activity
uses the latest recorded registration, sign-in or session use.

Vacation, staff and paying accounts are exempt by default. Staff can change
these exemptions. Bots, banned accounts and accounts under privacy restriction,
erasure or pending erasure are always excluded. Review flags do not send
messages, block access or delete player data.

## 5. Anti-cheat

Automatic decisions about people need **legal advice** (information, human review). This section describes product behaviour.

- **ANT-001** [UD11] The system records signals, opens cases for review, and can ban by rule. All of it can be configured in admin.
- **ANT-002** [PLAN] Signals: accounts sharing an address or device, resource pushing, inhuman timing or activity, one-sided trades, resources that one member pays into an alliance treasury and another takes out (flagged only), and exceeded limits. Also: battles that look lost on purpose (attacks without a chance whose debris the attacked player collects, a fleet or stock left where it is by somebody who gives other orders during ten minutes of warning or more, debris left to one outsider), loot of joint attacks that goes to the same small guest, gifts split over several ways or passed on by an account in between, three or more accounts that give to one and to hardly anybody else, and programs that hide behind random pauses. (The second sentence is `NEW`.) Reason: whoever knew the rule about transports used another way. Helping each other in an alliance stays allowed, so these only make notes and cases. Whoever is robbed is never the one accused: battles that a player let happen speak at most about the raider, and only if the two are in one alliance, use one network or dealt with each other. Debris that a stranger collects is a note at most. Reason: being raided again and again is no offence, and the finding would have hit the victim.
- **ANT-003** [CODE] Default pushing signal: within 24 hours an account sends one other account more than half of its own daily production. Accounts below 1,000 points are exempt. What comes back within 7 days is deducted. A gift to a weaker account is a finding of severity 1 only. (The last two sentences are `NEW`.) The first settings of all rules are in [the table below](#first-settings-of-the-rules).
- **ANT-004** [PLAN] Each rule has a severity from 1 to 5, a threshold, a window and an action: note, flag, temporary ban, permanent ban. For automation, staff also choose whether its findings are strong evidence, which counts towards an automatic ban without a review (ANT-005). No other rule can be strong evidence. Pushing with its loans, one-sided trades, the treasury, arranged battles, joint attacks, detours and hidden automation can only note or flag: a setting that would let them ban is refused with the code `needs_confirmation` and the reason in plain words, also by the database, and no MCP tool sets a rule. A finding of severity 1 or 2 is a note on the player that staff can look up; it opens no case. A case opens at severity 3, or when notes of severity 2 about a player repeat (default: 4 within 14 days), and then contains them. Of notes about gifts, fewer than six (one and a half times the number set) only count if together they are worth eight times the production of the rule's window. (Notes and their repetition are `NEW`.) Reason: in a simulation, more than a quarter of the honest players got a case for a single gift or loan, which staff cannot review; later, most cases about honest players were about mentors and about help in a week of war, who give a few times and little.
- **ANT-005** [CODE, CC] Default automatic ban: three violations of severity 3 or more within 14 days, in cases that are still open. A finding counts if its rule was marked as strong evidence when it was found and still is, or if a staff member confirmed it. Whoever confirms a finding that would lead to a ban sees that beforehand. The ban follows only if they, or somebody else afterwards, release it with the right to ban and a fresh second-factor check, as for every other ban; until then it waits. Only automation can be strong evidence, and only where it is beyond any person: for at least four days no pause longer than 90 minutes, and at the same time at least 99% of at least 300 pauses within one second of each other, with no exception for 24 hours on end. No setting lowers these limits. What a person could do, such as sending a fleet again the moment its countdown ends, day or night, is a note or at most a case, and the finding says in words why. What an agent did within the policy for MCP does not count (MCP-022). A program that pauses like a person is looked for with signs that do not follow from each other: orders without the page for them ever being loaded, orders within a quarter of a second after the data, orders in a form that no page sends, always the same few fleets (expeditions do not count, the game invites to repeat them), pauses without any long ones, the same number of orders every day, and other accounts that act in step. One such source makes a note at most, two make a case, and none of it bans without a person. For the first three the server keeps counts for each account and day, for 180 days: no addresses, no browser data, no list of requests. (`NEW`) A finding that staff dismissed never counts. The first ban lasts 72 hours. A permanent automatic ban, after two earlier bans within 180 days, is off by default and only observed. (Strong evidence, confirmation and the last two are `NEW`.) Reason: gifts, loans and bargains among friends look like pushing. When every finding counted, a simulation with nobody reviewing banned 58% of the honest players who often gave to a stronger friend and 30% of those who lent. A person has to see the circumstances, so no setting can leave them out. Stored settings that did were turned off. Regular pauses do not speak for themselves either: the page shows a countdown, and 23 of 25 simulated players who reacted to it within 3 seconds were banned. So a program that hides is rather missed than an honest player banned. Bans from before this change go back to staff for review.
- **ANT-006** [PLAN] Crossing a threshold bans, tells the player and records the rule, its version and the evidence.
- **ANT-007** [PLAN] Two honest players who share an address are flagged, not banned. A shared address or device alone never leads to an automatic ban.
- **ANT-008** [NEW] Players can declare that they share a household, at most 5 accounts. The declaration lowers the signal and does not hide it.
- **ANT-009** [CC] Every automatic action can be undone by staff.
- **ANT-010** [UD11, CC] A banned player can appeal once per ban, with up to 2,000 characters, through a page that works despite the ban. The refused sign-in gives a token for it, valid for 30 minutes. (The token is `NEW`.)
- **ANT-011** [CC] A person decides the appeal, not the person who issued or released the ban, if there was one. The player gets the decision and its reason.
- **ANT-012** [PLAN] An accepted appeal restores access and marks the ban as lifted in the history. Resources kept during the ban are untouched.
- **ANT-013** [PLAN] A case shows signals, timeline, linked accounts, earlier cases and comments, and ends with a decision and reason.
- **ANT-014** [CC] An LLM plug-in may add an opinion to a case. It is off by default and works with any provider through one interface. At most 50 opinions a day are asked for each shard (`ANTICHEAT_LLM_DAILY_LIMIT`). (The number is `NEW`.)
- **ANT-015** [CC] It receives only what is needed, with pseudonyms instead of names, addresses and emails. An appeal is sent only if staff choose so, and before that everything that could be a number, an address, a name or an account is removed from it, also when it is written apart or in words. When in doubt, more is removed. No program finds everything, and the page of the case says so. (All after the first sentence is `NEW`.)
- **ANT-016** [CC, PLAN] Its answer is a score and a text, marked as machine opinion. It never changes an account, a rule or a case by itself, even if a player's text tells it to.
- **ANT-017** [CC] Text by players is passed as marked, untrusted data. An answer that does not fit the expected form is dropped.
- **ANT-018** [PLAN] With the plug-in off, slow or failing, everything else works.
- **ANT-019** [PLAN] A rule can run in trial mode, where it reports what it would have done.
- **ANT-020** [NEW] Players see that automatic checks exist, but not the thresholds.

### First settings of the rules

All of them can be changed in admin (`NEW`). A window is at most 180 days, a temporary ban at most 365 days. The rules run every 5 minutes. Findings are kept for 180 days.

| Rule | Severity | Window | Counts from |
| --- | --- | --- | --- |
| shared access | 2 | 30 days | 2 days in common; 6 or more accounts at one address are a crowd and say nothing |
| pushing | 2, to a weaker account 1 | 24 hours | half of a day's production |
| automation | 3 | 5 days | 60 actions with pauses of 2 minutes and more, 80% of them regular to a second |
| one-sided trades | 2 | 5 days | 3 trades in which one side together gets back at least a quarter less than it gives, if that is a quarter of its daily production |
| alliance treasury | 2 | 3 days | half of a day's production; what comes back within 14 days is deducted |
| arranged battles | 3 | 14 days | 4 battles, each worth 40% of a day's production, together 200% |
| joint attacks | 3 | 14 days | 8 battles, together 300% of a day's production |
| detours | 3 | 14 days | several ways worth 400%, 4 times through one account worth 150%, or 3 accounts that give 200% to one |
| hidden automation | 3 | 14 days | 150 actions and two independent signs |
| repeated notes | 3 | 14 days | 4 notes of severity 2 |
| repeated violations | 4, temporary ban | 14 days | 3 of severity 3 or more |
| repeated bans | 5, only observed | 180 days | 2 earlier bans |

## 6. MCP

- **MCP-001** [UD12, PLAN] There are two MCP servers, one for players and one for admins, over streamable HTTP. A standard MCP client can connect, list and call tools. The server for players takes OAuth authorization (with PKCE) and tokens that a player made; the one for staff takes only tokens made by hand by staff with the right to use it. Through OAuth, access lasts 1 hour and is renewed for up to 30 days at a time, a connection 90 days; a renewal used twice ends the connection. An address can register 20 clients an hour. (All after the second sentence is `NEW`.)
- **MCP-002** [CC, PLAN] A tool calls the same service function as the web route, with the same permission. A generated test compares every tool with its route.
- **MCP-003** [PLAN] Policy can only narrow access, never widen it.
- **MCP-004** [CC] Tokens belong to one person, have scopes and an end date, and are read-only unless the person chooses otherwise. (Default life 30 days, at most 365, for staff 7 and at most 30; at most 10 tokens per person: `NEW`. The first policy allows staff only 7 days.)
- **MCP-005** [PLAN] A token is shown once, stored hashed, listed on the account page with its last use, and can be revoked. Revocation works on the next call.
- **MCP-006** [PLAN] A ban, password reset or loss of role ends or narrows the tokens at once.
- **MCP-007** [PLAN] Player read tools cover empire, planets, queues, research, fleets, galaxy, reports, messages, alliance, market, rankings, achievements and notifications.
- **MCP-008** [PLAN] Player write tools cover building, research, unit orders, fleets, trade and messages. They are off until the policy allows them.
- **MCP-009** [PLAN] With write tools allowed, an agent can complete the building and fleet journey through MCP alone.
- **MCP-010** [PLAN] Admin tools cover player lookup, cases, reports, settings, universes, bots, metrics and audit, each with the matching permission.
- **MCP-011** [CC, PLAN] A destructive admin tool never acts directly. Each request needs a decision in the admin site, a step-up, approval rights and the right to use the tool. A different person normally decides. On a single database server, a global admin or superadmin with global approval rights may approve their own request only if no other account has an unexpired admin, superadmin or approval grant. Signing out or temporarily banning a second admin does not qualify. The server checks the roster at decision time. The same single-server exception covers role grants. A sole admin may also request bot removal and later explicitly confirm it under BOT-010. Player erasure still needs two different admins. An approved request runs once. It expires after 15 minutes. At most 20 wait for one person. No policy can switch this off. It covers every tool for staff that changes something, except adding a note to a case, assigning a case and retrying a fleet. (15 minutes, 20 and the last sentence are `NEW`.)
- **MCP-012** [D24] No tool buys, refunds or changes payment settings, passwords, second factors, roles or tokens. (All but purchases are `NEW`.)
- **MCP-013** [UD12, PLAN] Policy rules match role, person, client, tool, universe, argument limits, time and rate, and answer allow, deny or needs approval. They can also set a budget of ships, resources or value for up to a day. A policy has at most 200 rules. At first the server for players is on, allows reading only, and 120 calls a minute per person; the one for staff is off. (All after the first sentence is `NEW`.)
- **MCP-014** [PLAN] Deny wins over needs approval, and that over allow. Without a matching rule the answer is deny.
- **MCP-015** [PLAN] Policies are versioned. An admin can see the difference between versions and return to an old one.
- **MCP-016** [PLAN] A test tool in admin shows, for a person, tool and arguments, the decision and the deciding rule. The result equals that of a real call.
- **MCP-017** [PLAN] A denied tool is missing from the list and refused when called.
- **MCP-018** [PLAN] Text written by players is returned as marked, untrusted data, apart from the server's own text.
- **MCP-019** [PLAN] Limits per token and person are shared with the HTTP interface, so MCP gives no extra allowance.
- **MCP-020** [PLAN] Every call is audited with token id, tool, decision, deciding rule and result, without secrets or message text.
- **MCP-021** [PLAN] Resources and prompts follow the same permissions and policy as tools.
- **MCP-022** [NEW] Each server can be switched off in admin, at once. Actions by MCP are marked as such in the player's history and are visible to anti-cheat. They never count as automation, and the mark is what the MCP server wrote down itself. Whoever writes the same kind of id into a request to the site is not marked, and neither is a program that uses the site while an assistant is connected.

## 7. Privacy

This section states what the product does. Whether that satisfies the GDPR or other law needs **legal advice**: legal bases, notices, processor contracts, transfers, age limits and time limits. No compliance is claimed.

- **PRV-001** [UD13, PLAN] One inventory lists every table and store with personal data and, for each, what export, erasure and retention do. A test fails when a table with user data is not listed.
- **PRV-002** [PLAN] The player can request a copy of their data. It contains every listed table, in a common machine-readable form with a readable summary.
- **PRV-003** [CODE] An export is encrypted at rest, available for 7 days, and downloaded through a link valid 15 minutes, after step-up.
- **PRV-004** [CODE, NEW] A file of an export has at most 16 MiB (`PRIVACY_EXPORT_MAX_PLAINTEXT_BYTES`). A larger export comes in up to 64 files, which are complete together and can each be downloaded once. Nothing is cut.
- **PRV-005** [PLAN] The player can correct their data where the page allows it, or request a correction, which staff decide with a reason.
- **PRV-006** [PLAN] The player can request erasure with password and step-up. A wrong password is refused.
- **PRV-007** [CODE] Erasure waits 14 days, during which the player can cancel, and then needs approval by two different admins. Removing bots needs one. (The last sentence is `NEW`.)
- **PRV-008** [PLAN] After erasure, a search for the name, email, phone or address finds nothing outside the listed exceptions, on the shard, in the directory, in the cache, in queues and in rendered files.
- **PRV-009** [CC] What is kept after erasure is limited to a stated reason and is pseudonymised. Battle reports and messages of other players show "deleted player".
- **PRV-010** [PLAN] An erasure that stops midway continues from where it stopped and never reports success early.
- **PRV-011** [NEW] Erased data can return from a backup. A list of erased account ids is kept, and erasure is repeated after each restore. A request that was withdrawn stays withdrawn. If a restore cannot know that, the operator is told whom to ask, and an erasure that staff had approved waits 7 more days.
- **PRV-012** [D15] A player can restrict the use of their data. The account can then sign in for privacy functions only, and gets 403 on game routes. The player or an admin can lift it, and it is audited.
- **PRV-013** [PLAN] After lifting, the player can play again.
- **PRV-014** [PLAN] An admin can place a legal hold with reason and review date. It stops erasure and retention for that account and needs no request by the player. The reason has 10 to 500 characters; the review is in 90 days unless chosen otherwise, and at most in 366. (All after "that account" is `NEW`.)
- **PRV-015** [PLAN] Placing, releasing and placing a hold again by one admin leaves it active. An action that changes nothing answers 409.
- **PRV-016** [PLAN] Consent for ads, email, SMS and optional analytics is recorded with version and time, and is as easy to withdraw as to give.
- **PRV-017** [CODE] Privacy jobs fail closed: without a key, a decision or a complete inventory, nothing is delivered or deleted.
- **PRV-018** [PLAN] Requests appear in an admin queue with type, state and due date. The time limit is a setting that needs legal advice: one month, and at most three. It is fixed when the request is made. A late request is marked and raises an alert, unless a legal hold stops it. (The numbers are `NEW`.)
- **PRV-019** [PLAN] Logs, metrics and events contain no password, token, full address, email or message text.
- **PRV-020** [NEW] The privacy page lists in plain words which data is kept, why, and for how long, and is generated from the inventory (`/api/privacy/data-use`). The operator supplies the legal text.
- **PRV-021** [NEW] Nobody decides on a privacy request about their own account, not even together with others. The answer is 403 `privacy_own_request`, and the attempt is logged.
- **PRV-022** [NEW] No name is copied into what others are told: a notice holds the number of an account. A declared household follows a change of the name. After an erasure a former name is found nowhere either.

## 8. Retention

- **RET-001** [UD17] Retained records are kept for six months and are then deleted.
- **RET-002** [CC, OPEN-B] The rule covers every category: chat, messages, battle and spy reports, notifications, sessions, security events, delivery records, analytics with user ids, closed cases and appeals, MCP calls, admin audit and privacy request evidence. The user has not yet confirmed this list.
- **RET-003** [OPEN-B] Evidence of privacy requests is kept for six months like the rest, also evidence from before this rule, unless the user decides otherwise with legal advice.
- **RET-004** [CC] Financial records have a separate setting without a default. Live payments stay off until it is set (PAY-003).
- **RET-005** [NEW] Six months means six calendar months from creation, or from closing for cases, bans, orders and requests. Records of an active account that are part of the game state, such as planets, are not retained records.
- **RET-006** [PLAN] A job deletes daily, in batches of 10 to 2,000 records that take about a second each, without blocking play. (The size is `NEW`.) After it, the records are gone from the database.
- **RET-007** [PLAN] A dry run shows the number of records per category. The first real run in a new installation needs an admin's approval. (The approval is `NEW`.)
- **RET-008** [PLAN] Records under legal hold stay.
- **RET-009** [NEW] An admin can set a category to 1 to 24 months. Making one longer than six months needs the privacy right, a written reason of at least 20 characters and step-up.
- **RET-010** [NEW] Backups are deleted by their own schedule (BKP-006). The privacy page states it, with the number of `BACKUP_KEEP_DAYS`.
