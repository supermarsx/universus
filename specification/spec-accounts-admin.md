# Accounts, administration, anti-cheat, MCP and privacy

Part of the [specification](spec.md). Tags are explained in [section 2 there](spec.md#2-how-to-read-a-requirement). Everything here is target behaviour.

## 1. Identity

- **IDN-001** [CODE] A username has 3 to 32 ASCII letters, digits, `_` or `-`, unique without regard to case. An email address has at most 254 characters.
- **IDN-002** [CODE] A password has at least 8 characters with an upper-case letter, a lower-case letter and a digit, and at most 1,024 bytes. It is stored only as an Argon2id hash.
- **IDN-003** [OPEN-D, NEW] Registration asks for acceptance of the terms and confirmation of the minimum age. The age and the wording need legal advice.
- **IDN-004** [UD16] A new account gets a verification link by email, valid 24 hours and usable once. (24 hours is `NEW`.)
- **IDN-005** [NEW] An unverified account can play but cannot buy, trade, send messages or chat. After 7 days it must verify before playing on.
- **IDN-006** [PLAN] Changing the email needs the password and a confirmation through the new address. The old address is told and can undo the change for 7 days. (The undo is `NEW`.)
- **IDN-007** [PLAN] A password reset link works once and expires after 1 hour. The answer is the same for known and unknown addresses. A completed reset ends all sessions. (1 hour is `NEW`.)
- **IDN-008** [PLAN] Changing the password needs the current one and ends all other sessions.
- **IDN-009** [CODE] Failed logins: 5 per account and 20 per address in 15 minutes block further tries for 15 minutes. Registration: 5 per address an hour.
- **IDN-010** [PLAN] 25 failed logins from address A must not block address B behind the same proxy.
- **IDN-011** [PLAN] The client address is taken from a header only if the request comes from a configured proxy. A forged header is ignored.
- **IDN-012** [PLAN] Failed login answers do not reveal whether the account exists.
- **IDN-013** [CODE, NEW] An account has at most 5 sessions; a sixth login ends the oldest. An access token lasts 15 minutes and a refresh token 30 days. A used refresh token cannot be used again, and its reuse ends the session.
- **IDN-014** [PLAN] Tokens are in `Secure`, `HttpOnly`, `SameSite` cookies. No response body contains a token, except MCP tokens shown once.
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

- **IDN-023** [UD16, PLAN] Any OpenID Connect provider can be configured with discovery and PKCE. Presets: authentik, Google, Discord and GitHub. (The last three come from the plan.)
- **IDN-024** [PLAN] A wrong state, nonce, issuer, audience, signature or an expired token is refused.
- **IDN-025** [PLAN] An address that the provider has not verified never opens or links an existing account. A verified one links only after the player signs in to that account.
- **IDN-026** [PLAN] The player can link and unlink providers. The last way to sign in cannot be removed.
- **IDN-027** [PLAN] authentik groups can be mapped to staff roles. A mapping can never grant superadmin, and losing the group removes the role at the next sign-in.
- **IDN-028** [PLAN] A login through a provider does not replace the admin second factor (ADM-007).
- **IDN-029** [PLAN] A complete login is proved against a disposable authentik container.
- **IDN-030** [NEW] A provider that is unavailable leaves password login working and shows a clear message.

### Challenge against automatic logins

- **IDN-031** [OLD, PLAN] After repeated failures the login, registration and reset forms ask for a proof-of-work challenge computed on the player's device. Proposal: after 3 failures (`NEW`).
- **IDN-032** [PLAN] A challenge works once, for one form, and expires after 5 minutes. (5 minutes is `NEW`.) It must have an accessible form and need no puzzle.
- **IDN-033** [PLAN] A third-party CAPTCHA is optional, off by default, and follows ADS-005 if it loads third-party script.

## 2. Admin site

- **ADM-001** [UD3] The admin site is a separate application (`app-admin-web`). Player pages contain no admin page, script, link or text.
- **ADM-002** [UD3] It can listen on its own port or share the main port. Both use the same code and pass the same tests.
- **ADM-003** [UD3, PLAN] Its address contains a random slug of at least 128 bits, created at first start and shown only on the host.
- **ADM-004** [PLAN] A wrong or missing slug gets exactly the answer of any unknown page: same status, body and headers, with no measurable difference in time.
- **ADM-005** [PLAN] The slug can be rotated from the host or by a superadmin. Old addresses stop working at once.
- **ADM-006** [CC] The slug is an extra layer only. With the slug known, a player and an admin without a second factor are both refused.
- **ADM-007** [CC, PLAN] Every admin needs a second factor. Without one, only the enrolment page opens, and only after a one-time code from another admin or the host.
- **ADM-008** [CC, NEW] An admin session ends after 15 minutes without use and after 8 hours in any case.
- **ADM-009** [CC] Destructive actions need a step-up not older than 5 minutes: bans, balance or stock changes, refunds, role changes, erasure, merges, shard moves, migrations, slug rotation. (5 minutes is `NEW`.)
- **ADM-010** [CC] An optional list of allowed addresses can restrict the site. A change that would lock out the admin who makes it is refused.
- **ADM-011** [PLAN] The admin cookie has its own name and path. A player cookie is useless on the admin site, and the reverse.
- **ADM-012** [PLAN] Admin pages send a strict content security policy, forbid framing and indexing, and send no referrer.
- **ADM-013** [PLAN] No public page, header, script, error, log for players, or image address reveals the slug.
- **ADM-014** [CC, PLAN] Every admin action, including a refused one and the opening of private data, writes an audit entry: time, admin, role, action, target, reason, address, result. Secrets are left out.
- **ADM-015** [PLAN] The audit entry is written in the same transaction as the change. If it cannot be written, the change is rolled back.
- **ADM-016** [PLAN] Audit entries cannot be changed or deleted through any interface. Only the retention job removes them (RET-002, OPEN-B).
- **ADM-017** [PLAN] The first superadmin is created on the host. No default account or password exists.
- **ADM-018** [OLD] The dashboard shows online players, queues, delays, errors and service state from real metrics, and its counts equal direct database counts.

## 3. Roles

- **RBA-001** [UD18] Access is decided by permissions, granted through roles, checked on the server for every admin route.
- **RBA-002** [CODE, PLAN] Default roles are listed below. The first seven exist in the seed data; the last three are added by the plan.
- **RBA-003** [PLAN] An admin with the right can create, copy, change and delete custom roles. Default roles can be copied but not deleted.
- **RBA-004** [PLAN] Nobody can grant a role or permission they do not hold themselves.
- **RBA-005** [PLAN] The last superadmin cannot be removed, demoted, banned or erased, even by two simultaneous requests.
- **RBA-006** [PLAN] Removing a permission takes effect on the next request.
- **RBA-007** [PLAN] A generated test runs every admin route against every role. A route without a declared permission fails the build.
- **RBA-008** [PLAN] The site shows only what the role allows, and the server refuses the rest with 403.
- **RBA-009** [NEW] A role can be limited to certain universes.
- **RBA-010** [NEW] A role grant can have an end date.
- **RBA-011** [PLAN] Role changes need step-up and are audited with the old and new state.
- **RBA-012** [NEW] An admin cannot adjust, unban, or approve requests for their own player account.

| Role | Purpose | Permissions |
| --- | --- | --- |
| superadmin | Everything | all |
| super_game_master | Runs the game | Player read, write, ban, tag; settings; events; resources; monitoring; reports; alliances; fleets; manage admins; shop; universes; bots; analytics |
| game_master | Runs events and helps players | As above without monitoring write, reports write, managing admins, shop settings, bots and analytics export |
| super_mod | Leads moderation | Player read, mute, warn, tag; moderate content; reports read and write; monitoring read; analytics |
| mod | Moderates | As super_mod without writing reports and analytics |
| auditor | Reviews | Monitoring read; audit read |
| support | Helps players | Player read and assist; reports read; tickets |
| finance | Payments and refunds | Orders, refunds, reconciliation, financial retention (`NEW` detail) |
| privacy_officer | Privacy requests | Requests, holds, approvals, retention (`NEW` detail) |
| ads_manager | Advertising | Placements, campaigns, consent totals (`NEW` detail) |

## 4. Admin actions

Every action must really change the database and write one audit entry naming the admin (UD14).

- **ACT-001** [UD14, OLD] Find players by name, id or email, and see planets, resources, fleets, research, sessions, orders, cases and history, as far as the role allows.
- **ACT-002** [PLAN] Ban a player for a time or for good, with a reason. The ban ends all sessions and sockets within seconds and blocks login. The player sees reason, end and how to appeal.
- **ACT-003** [PLAN] A ban ends by itself at its time, and access returns.
- **ACT-004** [PLAN, NEW] Planets of a banned player are protected as in vacation, and production stops.
- **ACT-005** [PLAN] Unban with a reason.
- **ACT-006** [OLD, PLAN] Add or remove resources and units, with a reason. A result below zero is refused. The player gets a notice.
- **ACT-007** [NEW] Adjustments of Dark Matter need the finance right and are ledger entries.
- **ACT-008** [OLD, PLAN] Recall a fleet of a player. Rules as FLT-016.
- **ACT-009** [OLD, PLAN] Move a planet with its moon to a free position. It is refused while fleets are on the way to or from it.
- **ACT-010** [PLAN] Work through a queue of reports: assign, decide, tell the reporter. Two moderators cannot decide the same case.
- **ACT-011** [OLD, PLAN] View the game as a player ("impersonation"), read-only. Every write is refused by the server, a banner is shown, the session ends after 15 minutes, and the player is told afterwards. (15 minutes is `NEW`.)
- **ACT-012** [PLAN] In that view, private messages, payment data and security settings are hidden.
- **ACT-013** [OLD] Change settings with Use Default (SET-001 to SET-008).
- **ACT-014** [PLAN] Start and end maintenance per universe with a text in each language.
- **ACT-015** [OLD] Create, open, close and merge universes (UNI-004 to UNI-010).
- **ACT-016** [PLAN] Search the audit by admin, action, target and time, and export the result.
- **ACT-017** [NEW] Warn a player. A warning arrives in the inbox and stays in the player's case history.
- **ACT-018** [PLAN] Configure payments, ads, promotions, bots, email, SMS, MCP policy, roles and retention. Secrets can be written but never read back.
- **ACT-019** [NEW] An action on several players at once shows the number affected and needs a second confirmation.

## 5. Anti-cheat

Automatic decisions about people need **legal advice** (information, human review). This section describes product behaviour.

- **ANT-001** [UD11] The system records signals, opens cases for review, and can ban by rule. All of it can be configured in admin.
- **ANT-002** [PLAN] Signals: accounts sharing an address or device, resource pushing, inhuman timing or activity, one-sided trades, resources that one member pays into an alliance treasury and another takes out (flagged only), and exceeded limits. Also: battles that look lost on purpose (attacks without a chance whose debris the attacked player collects, a fleet or stock left where it is by somebody who gives other orders during ten minutes of warning or more, debris left to one outsider), loot of joint attacks that goes to the same small guest, gifts split over several ways or passed on by an account in between, three or more accounts that give to one and to hardly anybody else, and programs that hide behind random pauses. (The second sentence is `NEW`.) Reason: whoever knew the rule about transports used another way. Helping each other in an alliance stays allowed, so these only make notes and cases. Whoever is robbed is never the one accused: battles that a player let happen speak at most about the raider, and only if the two are in one alliance, use one network or dealt with each other. Debris that a stranger collects is a note at most. Reason: being raided again and again is no offence, and the finding would have hit the victim.
- **ANT-003** [CODE] Default pushing signal: within 24 hours an account sends one other account more than half of its own daily production. Accounts below 1,000 points are exempt. (The current code compares with a fixed 100,000 a day instead of real production.)
- **ANT-004** [PLAN] Each rule has a severity from 1 to 5, a threshold, a window and an action: note, flag, temporary ban, permanent ban. For automation, staff also choose whether its findings are strong evidence, which counts towards an automatic ban without a review (ANT-005). No other rule can be strong evidence. Pushing with its loans, one-sided trades, the treasury, arranged battles, joint attacks, detours and hidden automation can only note or flag: a setting that would let them ban is refused with the code `needs_confirmation` and the reason in plain words, also by the database, and no MCP tool sets a rule. A finding of severity 1 or 2 is a note on the player that staff can look up; it opens no case. A case opens at severity 3, or when notes of severity 2 about a player repeat (default: 4 within 14 days), and then contains them. Of notes about gifts, fewer than six (one and a half times the number set) only count if together they are worth eight times the production of the rule's window. (Notes and their repetition are `NEW`.) Reason: in a simulation, more than a quarter of the honest players got a case for a single gift or loan, which staff cannot review; later, most cases about honest players were about mentors and about help in a week of war, who give a few times and little.
- **ANT-005** [CODE, CC] Default automatic ban: three violations of severity 3 or more in cases that are still open. A finding counts if its rule was marked as strong evidence when it was found and still is, or if a staff member confirmed it. Whoever confirms a finding that would lead to a ban sees that beforehand. The ban follows only if they, or somebody else afterwards, release it with the right to ban and a fresh second-factor check, as for every other ban; until then it waits. Only automation can be strong evidence, and only where it is beyond any person: for at least four days no pause longer than 90 minutes, and at the same time at least 99% of at least 300 pauses equal to the second, with no exception for 24 hours on end. No setting lowers these limits. What a person could do, such as sending a fleet again the moment its countdown ends, day or night, is a note or at most a case, and the finding says in words why. What an agent did within the policy for MCP does not count (MCP-022). A program that pauses like a person is looked for with signs that do not follow from each other: orders without the page for them ever being loaded, orders within a quarter of a second after the data, orders in a form that no page sends, always the same few fleets (expeditions do not count, the game invites to repeat them), pauses without any long ones, the same number of orders every day, and other accounts that act in step. One such source makes a note at most, two make a case, and none of it bans without a person. For the first three the server keeps counts for each account and day, for 180 days: no addresses, no browser data, no list of requests. (`NEW`) A finding that staff dismissed never counts. The first ban is temporary. A permanent automatic ban is off by default and only observed. (Strong evidence, confirmation and the last two are `NEW`.) Reason: gifts, loans and bargains among friends look like pushing. When every finding counted, a simulation with nobody reviewing banned 58% of the honest players who often gave to a stronger friend and 30% of those who lent. A person has to see the circumstances, so no setting can leave them out. Stored settings that did were turned off. Regular pauses do not speak for themselves either: the page shows a countdown, and 23 of 25 simulated players who reacted to it within 3 seconds were banned. So a program that hides is rather missed than an honest player banned. Bans from before this change go back to staff for review.
- **ANT-006** [PLAN] Crossing a threshold bans, tells the player and records the rule, its version and the evidence.
- **ANT-007** [PLAN] Two honest players who share an address are flagged, not banned. A shared address or device alone never leads to an automatic ban.
- **ANT-008** [NEW] Players can declare that they share a household. The declaration lowers the signal and does not hide it.
- **ANT-009** [CC] Every automatic action can be undone by staff.
- **ANT-010** [UD11, CC] A banned player can appeal once per ban, with up to 2,000 characters, through a page that works despite the ban.
- **ANT-011** [CC] A person decides the appeal, not the person who issued or released the ban, if there was one. The player gets the decision and its reason.
- **ANT-012** [PLAN] An accepted appeal restores access and marks the ban as lifted in the history. Resources kept during the ban are untouched.
- **ANT-013** [PLAN] A case shows signals, timeline, linked accounts, earlier cases and comments, and ends with a decision and reason.
- **ANT-014** [CC] An LLM plug-in may add an opinion to a case. It is off by default and works with any provider through one interface.
- **ANT-015** [CC] It receives only what is needed, with pseudonyms instead of names, addresses and emails.
- **ANT-016** [CC, PLAN] Its answer is a score and a text, marked as machine opinion. It never changes an account, a rule or a case by itself, even if a player's text tells it to.
- **ANT-017** [CC] Text by players is passed as marked, untrusted data. An answer that does not fit the expected form is dropped.
- **ANT-018** [PLAN] With the plug-in off, slow or failing, everything else works.
- **ANT-019** [PLAN] A rule can run in trial mode, where it reports what it would have done.
- **ANT-020** [NEW] Players see that automatic checks exist, but not the thresholds.

## 6. MCP

- **MCP-001** [UD12, PLAN] There are two MCP servers, one for players and one for admins, over streamable HTTP with OAuth authorization. A standard MCP client can connect, list and call tools.
- **MCP-002** [CC, PLAN] A tool calls the same service function as the web route, with the same permission. A generated test compares every tool with its route.
- **MCP-003** [PLAN] Policy can only narrow access, never widen it.
- **MCP-004** [CC] Tokens belong to one person, have scopes and an end date, and are read-only unless the person chooses otherwise. (Default life 30 days, at most 365: `NEW`.)
- **MCP-005** [PLAN] A token is shown once, stored hashed, listed on the account page with its last use, and can be revoked. Revocation works on the next call.
- **MCP-006** [PLAN] A ban, password reset or loss of role ends or narrows the tokens at once.
- **MCP-007** [PLAN] Player read tools cover empire, planets, queues, research, fleets, galaxy, reports, messages, alliance, market, rankings, achievements and notifications.
- **MCP-008** [PLAN] Player write tools cover building, research, unit orders, fleets, trade and messages. They are off until the policy allows them.
- **MCP-009** [PLAN] With write tools allowed, an agent can complete the building and fleet journey through MCP alone.
- **MCP-010** [PLAN] Admin tools cover player lookup, cases, reports, settings, universes, bots, metrics and audit, each with the matching permission.
- **MCP-011** [CC, PLAN] A destructive admin tool never acts directly. It creates a request that a person approves in the admin site with a step-up. An approved request runs once. It expires after 15 minutes. (15 minutes is `NEW`.) No policy can switch this off.
- **MCP-012** [D24] No tool buys, refunds or changes payment settings, passwords, second factors, roles or tokens. (All but purchases are `NEW`.)
- **MCP-013** [UD12, PLAN] Policy rules match role, person, client, tool, universe, argument limits, time and rate, and answer allow, deny or needs approval.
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
- **PRV-004** [CODE, NEW] An export is limited to 16 MiB per file today. A larger one must be split into several files, never cut.
- **PRV-005** [PLAN] The player can correct their data where the page allows it, or request a correction, which staff decide with a reason.
- **PRV-006** [PLAN] The player can request erasure with password and step-up. A wrong password is refused.
- **PRV-007** [CODE] Erasure waits 14 days, during which the player can cancel, and then needs approval by two different admins.
- **PRV-008** [PLAN] After erasure, a search for the name, email, phone or address finds nothing outside the listed exceptions, on the shard, in the directory, in Redis, in queues and in rendered files.
- **PRV-009** [CC] What is kept after erasure is limited to a stated reason and is pseudonymised. Battle reports and messages of other players show "deleted player".
- **PRV-010** [PLAN] An erasure that stops midway continues from where it stopped and never reports success early.
- **PRV-011** [NEW] Erased data can return from a backup. A list of erased account ids is kept, and erasure is repeated after each restore.
- **PRV-012** [D15] A player can restrict the use of their data. The account can then sign in for privacy functions only, and gets 403 on game routes. The player or an admin can lift it, and it is audited.
- **PRV-013** [PLAN] After lifting, the player can play again.
- **PRV-014** [PLAN] An admin can place a legal hold with reason and review date. It stops erasure and retention for that account.
- **PRV-015** [PLAN] Placing, releasing and placing a hold again by one admin leaves it active. An action that changes nothing answers 409.
- **PRV-016** [PLAN] Consent for ads, email, SMS and optional analytics is recorded with version and time, and is as easy to withdraw as to give.
- **PRV-017** [CODE] Privacy jobs fail closed: without a key, a decision or a complete inventory, nothing is delivered or deleted.
- **PRV-018** [PLAN] Requests appear in an admin queue with type, state and due date. The time limit is a setting that needs legal advice.
- **PRV-019** [PLAN] Logs, metrics and events contain no password, token, full address, email or message text.
- **PRV-020** [NEW] The privacy page lists in plain words which data is kept, why, and for how long, and is generated from the inventory. The operator supplies the legal text.

## 8. Retention

- **RET-001** [UD17] Retained records are kept for six months and are then deleted.
- **RET-002** [CC, OPEN-B] The rule covers every category: chat, messages, battle and spy reports, notifications, sessions, security events, delivery records, analytics with user ids, closed cases and appeals, MCP calls, admin audit and privacy request evidence. The user has not yet confirmed this list.
- **RET-003** [OPEN-B] Evidence of privacy requests is kept for six years in the current schema. The target is six months unless the user decides otherwise with legal advice.
- **RET-004** [CC] Financial records have a separate setting without a default. Live payments stay off until it is set (PAY-003).
- **RET-005** [NEW] Six months means six calendar months from creation, or from closing for cases, bans, orders and requests. Records of an active account that are part of the game state, such as planets, are not retained records.
- **RET-006** [PLAN] A job deletes daily, in batches, without blocking play. After it, the records are gone from the database.
- **RET-007** [PLAN] A dry run shows the number of records per category. The first real run in a new installation needs an admin's approval. (The approval is `NEW`.)
- **RET-008** [PLAN] Records under legal hold stay.
- **RET-009** [NEW] An admin can shorten a category. Making one longer than six months needs the privacy right, a written reason and step-up.
- **RET-010** [NEW] Backups are deleted by their own schedule (BKP-006). The privacy page states it.
