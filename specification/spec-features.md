# Features

Part of the [specification](spec.md). Tags are explained in [section 2 there](spec.md#2-how-to-read-a-requirement). The test of each requirement is in [requirement-tests.md](requirement-tests.md). Where the program does less than a requirement, [section 8 of spec.md](spec.md#8-where-the-program-differs) says so.

## 1. Alliances

- **ALL-001** [OLD, CODE] A player without an alliance can found one with a unique name (3 to 50 characters) and tag (2 to 8 letters or digits), for the crystal cost in the settings (default 50,000). Both are unique within the universe. (The name length is `NEW`.)
- **ALL-002** [PLAN] Two simultaneous foundations with one tag give one alliance. The other is refused and pays nothing.
- **ALL-003** [OLD] Players apply with a message. Members with the right accept or refuse. An alliance can also invite, or close applications. An application has up to 1,000 characters. A player has at most 5 open ones, an alliance at most 100 open invitations, which end after 7 days. After a refusal the same pair waits 24 hours. A new member starts as recruit. (The numbers are `NEW`.)
- **ALL-004** [CODE] An alliance has at most the number of members in the settings (default 100), checked when a member is accepted.
- **ALL-005** [D13, CODE] Ranks are fixed: founder, leader, officer, member, recruit. The founder can change what each rank below leader may do. Rights: manage members, manage ranks, declare war, manage diplomacy, manage resources, send announcements, view treasury, withdraw resources, manage territory, kick members. Founder and leaders have all of them. At first officers may manage members, send announcements, view the treasury and manage territory; members and recruits have none. Nothing uses "manage resources" and "manage territory" yet, so the site does not offer them. (The first settings are `NEW`.)
- **ALL-006** [PLAN] A member without the right gets 403. Nobody can act on a member of equal or higher rank, or grant a right they lack.
- **ALL-007** [PLAN] Leaving or being kicked ends membership, chat access and protection from attacks by former allies at once.
- **ALL-008** [OLD] Diplomacy between alliances: neutral, pact, war. A pact needs acceptance by both; war is declared by one and both are told. An offer ends after 7 days. Either side can end a pact at once. A pact forbids attacks and allows fighting together, and must end before war is declared. A declaration has up to 500 characters. (The last four sentences are `NEW`.)
- **ALL-009** [NEW] A war ends by agreement or after 30 days. The alliance that destroyed more score value wins; a tie is a draw. The result is stored and counts for ACH-010. Missiles count too. If an alliance is disbanded, its wars are decided at that moment. Only members who joined before the war share in the win.
- **ALL-010** [OLD] A circular reaches every member's inbox once, also of members who blocked the sender. Subject up to 100 characters, text up to 5,000, one a minute per alliance. (The limits are `NEW`.)
- **ALL-011** [OLD] The founder can transfer the role, and must do so before leaving unless they are the last member. The founder can disband the alliance after typing its tag. The old founder becomes a leader. When an alliance ends, its treasury is shared equally among the first planets of its members. (The last two sentences are `NEW`.)
- **ALL-012** [NEW] If the founder's account is deleted or banned for good, the longest-serving member of the highest rank becomes founder.
- **ALL-013** [OLD] The alliance page shows description, logo, members, ranks, scores and online status. Description text is escaped, with a small safe markup. A logo is chosen from presets or uploaded as a checked PNG or WebP of at most 256 KB and 1,024 pixels a side, which the server encodes again. The description has up to 5,000 characters; only the founder and leaders change the page. Only members see who is online, which means active in the last 15 minutes. (Limits and the last sentence are `NEW`.)
- **ALL-014** [NEW] The treasury holds donated resources. It lies at position 16 of the system where the founder lived at the foundation, never moves and cannot be attacked. Every member may deposit; withdrawing needs the right. Both travel by transport fleet and are listed for members with the right to view it. A deposit counts when it arrives; a withdrawal leaves the stock when it is ordered. If the player leaves, loses the right or recalls the fleet, a deposit flies home and a withdrawal is given back. All resources together, a player can bring 5,000,000 and take 1,000,000 in 24 hours; both are settings (`alliance.treasury_daily_deposit`, `alliance.treasury_daily_withdrawal`). Nothing moves during vacation.

## 2. Messages and blocks

- **MSG-001** [OLD, PLAN] Players can send private messages: subject up to 100 characters, body 1 to 5,000. At most 10 a minute (`messages.per_minute`). The sender needs a verified email address, and the recipient is in the same universe. Characters that reorder or hide text are refused. (Limits and conditions are `NEW`.)
- **MSG-002** [PLAN] A message reaches only its recipient, survives a restart, and is stored once even if the same send is retried.
- **MSG-003** [OLD] Inbox and outbox are paged, show unread counts, and separate player, battle, espionage, alliance and system messages.
- **MSG-004** [PLAN] Deleting a message hides it from the person who deletes it only.
- **MSG-005** [PLAN] A blocked sender gets the same answer as for a name that does not exist. A block covers chat, messages, or everything; "everything" also covers trades in either direction, gifts, and invitations to joint attacks and alliances. It does not prevent attacks and does not stop circulars of the alliance. Writing to somebody you blocked yourself is refused with that reason. A player can block 500 others. (All but the first rule are `NEW`.)
- **MSG-006** [D16] A moderator can read a private message only after its recipient reported it. The report contains the message and up to five earlier ones of the conversation, and opening it is audited. (The five messages are `NEW`.)
- **MSG-007** [PLAN] A player can report a message, a chat line, a name or an alliance text, with a reason. Reporting again the same item adds to the same case. There are six reasons, a note has up to 500 characters, and a player can report 20 times an hour. (The numbers are `NEW`.)
- **MSG-008** [OLD] Player text is always shown escaped. No HTML, script or remote image from a player is ever rendered.
- **MSG-009** [OLD, UD17] Messages are deleted by the retention rules (RET-002).

## 3. Chat

- **CHT-001** [OLD, PLAN] There is a global channel per universe and one channel per alliance. Lines are stored and arrive live.
- **CHT-002** [CODE, NEW] Trade and help channels follow the same rules. Limits: global 500 characters and one line per 3 s; trade 500 and 5 s; alliance 1,000 and 2 s; help 500 and 5 s. A player can try 30 times a minute (`chat.attempts_per_minute`). A line has no line breaks. Without a verified email address a player reads but does not send.
- **CHT-003** [PLAN] Opening a channel loads the last 50 lines, and older lines on request. (50 is `NEW`.)
- **CHT-004** [PLAN] A player who is not a member cannot read or subscribe to alliance chat. A leaving member stops receiving at once.
- **CHT-005** [OLD, PLAN] An admin-managed keyword filter hides, refuses or reports a line. `chat.blocked_words` holds a list per language, and all lists apply to every line. Only whole words count; case and accents do not matter. `chat.filter_action` is `refuse` (the default), `hide` (a star for each letter) or `report` (the line is sent and a case is opened). (All but the first sentence are `NEW`.)
- **CHT-006** [OLD, PLAN] A moderator can delete a line and mute a player for a time or for good, with a reason. A deleted line disappears from open windows. A muted player can read but not send, and sees why and until when. A mute covers one channel or all, and a new one replaces the old. A deleted line stays stored until the retention rules remove it. (The last two sentences are `NEW`.)
- **CHT-007** [PLAN] An expired mute ends by itself.
- **CHT-008** [PLAN] A block hides the blocked player's lines from the blocker.
- **CHT-009** [PLAN] If live delivery is lost, the client reloads missed lines after reconnecting, in order and without duplicates.
- **CHT-010** [OLD] Moderators can search the global, trade and help logs. An alliance log opens only through a report: staff see the reported line and the five before it, and opening it is recorded. (The second sentence is `NEW`.)

## 4. Notifications

- **NOT-001** [CODE] Types: fleet arrived, fleet returned, under attack, combat report, espionage report, espionage detected, building complete, research complete, shipyard complete, order failed, private message, alliance invite, alliance message, alliance application, alliance membership, alliance diplomacy, joint attack invitation, trade offer (also a listing that was accepted, ended or was cancelled), trade complete, purchase receipt, purchase notice, achievement unlocked, system announcement, universe merged, staff action, security notice, privacy notice, verification reminder. Security and privacy notices go by email only; nothing creates them inside the game.
- **NOT-002** [PLAN] A notification is stored, survives a restart, is delivered live to open windows, and is marked read once in all of them.
- **NOT-003** [D12] A player can switch each type on or off per channel: in game, sound, browser alert, email, SMS. Types are grouped into fleet and combat, construction, alliance, trade, and system. A player can also set the lowest priority (1 to 5) for a type. A type that is off in the game but on by email is still mailed. (The last two sentences are `NEW`.)
- **NOT-004** [PLAN] A type switched off is not delivered on that channel. These cannot be switched off, by players or staff: security notice (password, sign-in method, ban), privacy notice, staff action, universe merged, purchase receipt, verification reminder. Staff can switch off any other type for a channel. (The list and the last sentence are `NEW`.)
- **NOT-005** [D12, OLD] Browser alerts and sound start off and are requested only when the player switches them on.
- **NOT-006** [PLAN] Email and SMS follow DLV-001 to DLV-010.
- **NOT-007** [NEW] Ten or more notifications of one type within a minute are shown as one summary.
- **NOT-008** [NEW] A notification is stored as an event and its values, never as a sentence. The page, the email and the SMS write the text when it is read, in the language of the reader; a live message says only that there is something new. Only what a person has written, such as an announcement, is stored as text. Notifications from before keep their text.

## 5. Email and SMS delivery

- **DLV-001** [UD9, PLAN] Email and SMS are written to an outbox in the same transaction as their cause, and sent by a worker. If a notice cannot be queued, that alone is undone and logged; the cause goes on. (The second sentence is `NEW`.)
- **DLV-002** [CODE] States: pending, leased, retry, sent, dead, suppressed. A lease lasts 90 s; a worker claims up to 8 jobs at a time (`EMAIL_WORKER_CLAIM_LIMIT`, `SMS_WORKER_CLAIM_LIMIT`, at most 100). A job is tried up to 10 times and ends after 72 hours, a notice after 24 hours or when the fleet it warns of has arrived, a receipt after 7 days. (The numbers are `NEW`.)
- **DLV-003** [PLAN] An attempt is counted when sending starts. A slow provider must not turn an unsent job into a dead one.
- **DLV-004** [CODE] Each job has an idempotency key. One password-reset request delivers one email. If the answer of the mail server is lost, the email is sent again with the same Message-ID. An SMS whose result is unknown is not sent again. (The last two sentences are `NEW`.)
- **DLV-005** [PLAN] Consent, preferences and block lists are checked again just before sending. A refused job becomes suppressed.
- **DLV-006** [PLAN] Default policy: security messages by email always; purchase receipts by email; attack alerts only with consent; nothing by SMS without a verified number and consent. The policy is a setting. Receipts need no consent, other notices about purchases do. SMS is off until staff turn it on with the allowed country prefixes, a price per part, and limits per day and month for a player and in total. Only the attack alert may go by SMS. (The last three sentences are `NEW`.)
- **DLV-007** [PLAN] A phone number is verified by a six-digit code, valid 10 minutes, with 5 tries. Consent can be withdrawn on the account page and by replying STOP, if the provider signed the reply. A player can ask for 3 codes an hour and 5 a day, and one number gets at most 3 a day. The code itself is not stored. (The numbers and STOP are `NEW`.)
- **DLV-008** [PLAN] Messages are written in the player's language and render in all six.
- **DLV-009** [PLAN] Staff can requeue a dead job once, and the action is audited. Destination and text never appear in logs or audit.
- **DLV-010** [PLAN] Without provider credentials the channel is off and says so in admin. No message is reported as sent that was not handed to a provider.

## 6. Rankings and profile

- **RNK-001** [OLD, CODE] A player earns 1 point per 1,000 resources spent on finished buildings, research, ships and defences. Categories: total, economy, research, military.
- **RNK-002** [D14] Destroyed units and lost planets or moons lower the score by the points they gave.
- **RNK-003** [PLAN] Score and rank change right after a completion or battle.
- **RNK-004** [OLD] The alliance score is the sum of its members' scores. All members count, also one who is not ranked.
- **RNK-005** [OLD, PLAN] Rankings are per universe, paged, 50 per page, with name, alliance and score, and jump to the player's own row. Equal scores are ordered by who reached the score first. (Page size and order are `NEW`.) Rankings name players, so they are for signed-in players only. (`NEW`)
- **RNK-006** [PLAN] PostgreSQL is the source; the cache holds a copy. With the cache stopped, the same ranking is served. The cache holds only an order. PostgreSQL checks each time whether that order is still current, and supplies names and scores.
- **RNK-007** [PLAN] A daily snapshot allows a chart of score and rank for the last six months. It stores no names. A row also shows the rank of the day before.
- **RNK-008** [D23] Bots, staff accounts and accounts banned for good are not ranked. Nor are accounts that are erased, waiting for erasure, deleted or restricted (GDPR). A ban with an end and a vacation change nothing; a vacation is shown. (The second and third sentence are `NEW`.)
- **RNK-009** [OLD, NEW] A profile shows name, alliance, scores, badges and worn cosmetics. It shows no email, address, sign-in time or location of colonies. Players of the same universe can open it. An account that is erased, waiting for erasure, deleted or restricted has none. (`NEW`)
- **RNK-010** [PLAN] A nightly check recalculates scores and reports any difference to staff. It corrects nothing. Finished orders count at what they cost, and units at their price: on planets and moons, in fleets, in missiles in flight, and reserved for a trade. The ship that founded a colony is used up, not destroyed, and keeps its points. (`NEW`)

## 7. Achievements

- **ACH-001** [UD9, CODE] A catalogue lists achievements with a stable key, category (combat, economy, exploration, social, special), tier (bronze, silver, gold, platinum), points, condition, reward and whether it is secret.
- **ACH-002** [PLAN] Progress comes only from stored game events. A client cannot report progress.
- **ACH-003** [PLAN] Each achievement is earned once per account, however often the event repeats or is delivered again.
- **ACH-004** [PLAN] Earning it, its reward and its notification are saved together. Dark Matter rewards are written to the ledger as earned.
- **ACH-005** [CODE] Counted statistics: fleets sent, metal, crystal and deuterium produced, victories, successful espionage, colonies, moons, highest building level, alliance wars won. Added by S4 (`NEW`): completed expeditions, expeditions of 48 hours, victories as defender, highest research level, units built, completed trades, alliances joined, places among the first three of a season. Fleets that the game sends for a trade or the alliance treasury do not count as sent. Production counts from the release of this feature on.
- **ACH-006** [PLAN] The page shows earned and open achievements with progress, tier, points and date. A secret one shows only "Secret" until it is earned.
- **ACH-007** [CODE] Badges are awarded with achievements. A player can choose up to three to show on the profile. (Three is `NEW`.)
- **ACH-008** [CODE] A ladder is a season with start, end, ranking rule and rewards. Admins create seasons, each for one universe and one score category. The rule is the score won since the start (the default) or the score at the end; rewards are Dark Matter by rank, in up to 10 steps down to rank 1,000 with at most 50,000 each. A season lasts at most 366 days and can be cancelled. (The rules are `NEW`.) A season whose dates have passed is closed and is not shown as running.
- **ACH-009** [NEW] When a season ends, its ranking is frozen and rewards are paid once. An erased player keeps the place without a name. After a universe merge a season goes on in the target universe.
- **ACH-010** [CODE] Initial catalogue: the table below. Every entry must have a test that earns it.
- **ACH-011** [PLAN] An admin can switch an entry on or off and change points and reward. Changes do not take away what was earned. An achievement, a badge or a reward given by staff follows ACT-020, ACT-021 and ACT-024. (The last sentence is `NEW`.)
- **ACH-012** [NEW] "Secret expedition" had no trigger. It is earned by completing an expedition with a hold time of 48 hours, the longest there is.
- **ACH-013** [PLAN] Names and descriptions are translated.
- **ACH-014** [NEW] When an entry is added, past stored events within the retention period count towards it.

The first catalogue had five entries. S4 completed it to 32 (`NEW`): it kept the keys, tiers, points and conditions of the five, set the missing rewards, linked the badge "warlord", and corrected the text of `alliance_diplomat`, which spoke of diplomacy while its condition counts wars won.

Dark Matter by tier: bronze 100, silver 300, gold 1,000, platinum 2,500. Exceptions: `first_fleet` keeps its 500, and `million_metal`, `battle_hardened` and `season_podium` give what the table says.

| Key | Category | Tier | Points | Condition | Reward |
| --- | --- | --- | --- | --- | --- |
| first_fleet | exploration | bronze | 10 | Send a fleet | 500 Dark Matter, badge "cadet" |
| fleet_commander | exploration | silver | 25 | Send 100 fleets | 300 Dark Matter |
| fleet_admiral | exploration | gold | 50 | Send 1,000 fleets | 1,000 Dark Matter, badge "admiral" |
| first_colony | exploration | bronze | 10 | Found a colony | 100 Dark Matter |
| star_empire | exploration | gold | 50 | Found eight colonies | 1,000 Dark Matter, badge "pioneer" |
| moonrise | exploration | silver | 25 | Gain a moon | 300 Dark Matter, badge "moonwalker" |
| pathfinder | exploration | bronze | 10 | Complete an expedition | 100 Dark Matter |
| deep_space_veteran | exploration | silver | 25 | Complete 50 expeditions | 300 Dark Matter |
| secret_expedition | exploration | platinum, secret | 100 | Complete an expedition that holds for 48 hours | 2,500 Dark Matter, badge "voyager" |
| eyes_in_the_dark | exploration | bronze | 10 | Obtain an espionage report | 100 Dark Matter |
| spymaster | exploration | silver | 25 | Obtain 100 espionage reports | 300 Dark Matter, badge "spymaster" |
| million_metal | economy | silver | 25 | Produce one million metal | badge "industrialist" |
| crystal_cutter | economy | silver | 25 | Produce one million crystal | 300 Dark Matter |
| deuterium_refiner | economy | silver | 25 | Produce 500,000 deuterium | 300 Dark Matter |
| metal_empire | economy | gold | 50 | Produce 100 million metal | 1,000 Dark Matter, badge "magnate" |
| foundations | economy | bronze | 10 | Raise a building to level 5 | 100 Dark Matter |
| architect | economy | silver | 25 | Raise a building to level 15 | 300 Dark Matter, badge "architect" |
| megastructure | economy | gold | 50 | Raise a building to level 30 | 1,000 Dark Matter |
| apprentice | economy | bronze | 10 | Reach level 3 in a technology | 100 Dark Matter |
| scholar | economy | silver | 25 | Reach level 10 in a technology | 300 Dark Matter, badge "scholar" |
| shipwright | economy | bronze | 10 | Build 100 ships or defences | 100 Dark Matter |
| arsenal | economy | gold | 50 | Build 10,000 ships or defences | 1,000 Dark Matter |
| first_trade | economy | bronze | 10 | Complete a trade | 100 Dark Matter |
| merchant | economy | silver | 25 | Complete 50 trades | 300 Dark Matter, badge "merchant" |
| first_victory | combat | bronze | 10 | Win a battle | 100 Dark Matter |
| iron_wall | combat | silver | 25 | Win ten battles as the defender | 300 Dark Matter, badge "guardian" |
| battle_hardened | combat | gold | 50 | Win 100 battles | metal production +20% for 7 days, badge "warlord" |
| conqueror | combat | platinum | 100 | Win 1,000 battles | 2,500 Dark Matter, badge "conqueror" |
| alliance_member | social | bronze | 10 | Join or found an alliance | 100 Dark Matter |
| first_war_won | social | bronze | 15 | Win an alliance war | 100 Dark Matter |
| alliance_diplomat | social | silver | 30 | Win ten alliance wars | 300 Dark Matter, badge "diplomat" |
| season_podium | special | gold | 50 | Finish a season among the first three | badge "laureate" |

## 8. Marketplace

- **MKT-001** [UD10] A trade completes by delivery: goods travel in fleets, and nobody receives anything before the fleet arrives.
- **MKT-002** [PLAN] A listing offers one resource and amount for another resource and amount, from a named planet, in the seller's universe.
- **MKT-003** [PLAN] On listing, the goods, the cargo ships and the fuel are reserved and cannot be used for anything else. Listing goods or ships one lacks is refused. The fuel is reserved for the farthest place in the universe, and what is not needed comes back at acceptance. Only small and large cargo ships carry trades. The seller needs a verified email address, and no hostile fleet may be on its way to the planet. (The last three sentences are `NEW`.)
- **MKT-004** [D21] The buyer reserves payment, ships and fuel in the same way when accepting. Acceptance launches both deliveries at once, each with its owner's cargo ships, under the normal flight rules. The buyer needs a free fleet slot, the seller does not. (The last sentence is `NEW`.)
- **MKT-005** [D21] Trade fleets cannot be attacked, scanned for cargo or recalled, and return empty after unloading.
- **MKT-006** [PLAN] The trade is complete when both fleets have arrived. Goods delivered by the first are usable at once.
- **MKT-007** [PLAN] Fifty simultaneous acceptances give one trade; the others are refused and lose nothing.
- **MKT-008** [PLAN] A listing ends by cancel (before acceptance only) or expiry (default 48 hours; `marketplace.listing_duration_hours`, 1 to 720), and everything reserved is returned. It also ends when the seller is banned, when it cannot be delivered, and when universes are merged. If the planet is lost, goods on their way go to the first planet or back to the sender. A planet with an open trade cannot be abandoned. (The last three sentences are `NEW`.)
- **MKT-009** [CODE, PLAN] The fee (default 10% of the goods sold, paid by the seller) is a setting. It is shown before listing, comes on top of the goods, is rounded down and fixed when listed. At acceptance it is removed from the game; a listing that ends without a trade returns it. (Rounding and return are `NEW`.)
- **MKT-010** [CODE] The reference ratio metal : crystal : deuterium is 3 : 2 : 1. A listing that differs by more than a factor in the settings is refused. (The bound is `NEW`; default 2.)
- **MKT-011** [PLAN] Apart from the fee and the fuel, the total of every resource is the same before and after completion, cancel, expiry and a restart in the middle.
- **MKT-012** [PLAN] Both sides see running deliveries with arrival times, and their trade history.
- **MKT-013** [PLAN, NEW] Trade is refused in vacation, between a player and themselves, and with a blocked player. A player may have 10 open listings and create 20 an hour, cancelled ones included; both are settings. Listings of a seller in vacation are hidden. A player who is banned has listings cancelled; deliveries under way finish.

## 9. Payments

Tax, invoices, consumer refund rights, permitted countries and minimum age need **legal advice** (OPEN-D). This section describes product behaviour and claims no compliance.

- **PAY-001** [UD8, CC] Players can buy Dark Matter through Stripe, PayPal, Adyen or Mollie, behind one interface.
- **PAY-002** [CC] A gateway without complete credentials is off, is not offered, and says so in admin. With all gateways off, the shop explains that purchases are not available.
- **PAY-003** [CC, OPEN-D] Live mode also needs an explicit financial retention setting, the legal seller details with a contact, the allowed countries, the minimum age, the version of the terms, and `PAYMENTS_LIVE_ENABLED`. If one is missing, live checkout is refused.
- **PAY-004** [PLAN] Checkout happens on the gateway's page or its own embedded fields. Card data never reaches the Universus servers.
- **PAY-005** [PLAN] The server sets price and currency from the catalogue. A price sent by the client is ignored.
- **PAY-006** [OLD, PLAN] Dark Matter is credited only on a verified confirmation from the gateway, never because the browser returned to the site.
- **PAY-007** [PLAN] Every change of balance is an entry in an append-only ledger with reason, amount, reference and whether it was bought or earned. The balance always equals the sum of the entries.
- **PAY-008** [PLAN] One notice delivered ten times credits once. Notices that arrive in the wrong order lead to the same final state.
- **PAY-009** [PLAN] A notice with a changed body, a wrong key or an old timestamp is refused and logged without its secrets. The oldest accepted is 5 minutes for Stripe, 3 days and 1 hour for PayPal and 31 days for Adyen, because each repeats its notices for a different time. A repeated id is answered with success and changes nothing, so that the gateway stops repeating it. Mollie does not sign: the server asks Mollie for the state, and an unknown id does nothing. (The times are `NEW`.)
- **PAY-010** [PLAN] Two simultaneous purchases with funds for one give one success.
- **PAY-011** [D22] A refund or dispute removes the credited amount. If it was spent, the balance becomes negative. This blocks spending, not play, and the next purchase pays the debt first. A partial refund takes its share. A dispute takes the amount while it is open and gives it back if it is won. (All after the first two sentences is `NEW`.)
- **PAY-012** [PLAN] Order states: created, pending, paid, failed, cancelled, expired, partly refunded, refunded, disputed, chargeback won, chargeback lost. The review by staff is kept apart: none, waiting, approved, refused. The player sees their orders and states.
- **PAY-013** [PLAN] A reconciliation job compares orders with each gateway daily, completes confirmed orders whose notice was lost, and reports every other difference. It looks back 180 days. An open order is also checked by itself, after 10, 20 and 40 minutes and so on up to every 12 hours, for 35 days. (The times are `NEW`.)
- **PAY-014** [PLAN] Orders carry their universe and shard, so a notice reaches the right account.
- **PAY-015** [PLAN] Refunds start in admin, need the finance right and a fresh second factor, and are audited.
- **PAY-016** [OLD, NEW] Purchase limits per day and month are settings, and an order above a set amount waits for staff review. Defaults: 100 US dollars in 24 hours, 500 in 30 days, review above 100. An order counts as long as it can still be paid. A checkout page is valid for 2 hours. If a late payment arrives after its code or sale piece was given back, it is credited at the regular price and marked for staff.
- **PAY-017** [PLAN] No secret, card number or full gateway response appears in logs, errors or audit.
- **PAY-018** [PLAN] For each gateway, pay, fail, cancel, refund and dispute must pass against a local fake. Live checks need the user's sandbox accounts and are reported as not done until then.
- **PAY-019** [CODE] Initial packs in US dollars: 500 for 2.99, 2,500 for 9.99, 6,500 for 19.99, 15,000 for 39.99. Prices are editable per currency, by finance and superadmin only (ACT-022).
- **PAY-020** [OPEN-D, NEW] The buyer sees the seller, the full price with tax, the terms and the consent to immediate delivery before paying, and gets a receipt by email. The wording needs legal advice.

## 10. Premium effects

- **PRM-001** [OLD] Dark Matter buys resource packs, boosters, officers, cosmetics and ad-free play. All of it is bought through the ledger. Ad-free play costs 2,000 for 720 hours. (The price is `NEW`.)
- **PRM-002** [CODE] Boosters (factor, hours, price): production 1.1, 24, 500; 1.2, 72, 1,200; 1.3, 168, 3,000. Research speed 1.25, 48, 1,000; 1.5, 24, 2,000. Building speed 1.2, 48, 1,000. Fleet speed 1.3, 24, 800. Resource protection 1.5, 72, 1,500. Resource packs (metal / crystal / deuterium, price): 50,000 / 30,000 / 10,000 for 1,000; 300,000 / 150,000 / 75,000 for 5,000; 1,000,000 / 500,000 / 250,000 for 15,000.
- **PRM-003** [PLAN] A booster takes effect at purchase and ends exactly at its time, including in the lazy resource calculation. A 20% booster raises production by 20%.
- **PRM-004** [CODE, NEW] Officers cost 5,000 for 7 days. Commander: two more building orders per planet than the queue of BLD-003 has for everybody. Waiting orders start and are charged one after another. Admiral: two more fleet slots and 5% fewer ship losses, unless the whole fleet is lost. Engineer: 10% more energy and defence. Geologist: 10% more mine output. Technocrat: 25% faster research.
- **PRM-005** [NEW] Buying a running effect again extends it. Two boosters of one kind do not add up; the stronger one counts. Officers are a group of their own and add to boosters. An effect ends at most 365 days from now.
- **PRM-006** [PLAN] A purchase that cannot take effect is refused and costs nothing.
- **PRM-007** [OLD] Prices, effects and durations are settings. A change does not affect effects already bought.
- **PRM-008** [NEW] Resource packs are limited to one of each per day, so that they stay a convenience (GEN-011).
- **PRM-009** [NEW] A player can give a booster or an officer, but no resource pack, to a player of the same universe who is verified and not banned. The price is paid when the gift is sent. The other player accepts or declines it within 14 days; otherwise the price comes back. A sender has at most 10 open gifts. If one of the two blocked the other for everything, the answer is the same as for an unknown name.

## 11. Cosmetics, promotions, sales and Matrix

- **COS-001** [UD9, CODE] Cosmetics: ship skins, building skins, themes, decorations, badges and avatars, each with a rarity. They never change game values.
- **COS-002** [PLAN] A player owns a cosmetic once and can wear one per kind. Other players see it.
- **COS-003** [PLAN] Buying an owned cosmetic is refused.
- **COS-004** [PLAN] A promotion code gives a percentage or fixed discount, a cosmetic, a booster or Dark Matter (at most 100,000), for the shop or for a payment, with a time window (at most 732 days), a total limit and a limit per player (default 1). It makes something free only if staff allow that, and never a payment. (The numbers and the last sentence are `NEW`.)
- **COS-005** [PLAN] An expired, used-up, already used or unsuitable code is refused and says which. A code that is unknown, switched off or not open yet gets one and the same answer, so that nobody can find codes by trying. (The second sentence is `NEW`.) A single-use code redeemed by 50 players at once works once.
- **COS-006** [NEW] After 10 codes within an hour that did not work, a player's further codes are refused, right ones too. The number is a setting (1 to 100).
- **COS-007** [PLAN] A sale has a price, a window and optional stock. The sale price applies only inside the window, checked at purchase by server time. Stock never goes below zero.
- **COS-008** [NEW] One code or one sale price applies per purchase, whichever is lower. They do not add up.
- **COS-009** [CODE, PLAN] The Matrix is a loyalty track with levels 1 to 10. Points come from play and from purchases. Each level unlocks catalogue items. Points per source, thresholds and items are settings. Defaults: 10 points for each day with a visit, 5 per 1,000 points of the highest score, 1 per 100 Dark Matter spent; levels at 10, 50, 120, 250, 450, 700, 1,000, 1,400, 1,900 and 2,500 points. (The defaults are `NEW`.)
- **COS-010** [NEW] Matrix rewards are cosmetics and small conveniences only (GEN-011). Every level must be reachable by play alone.
- **COS-011** [PLAN] A refund removes the points and items it gave, if they can be identified. Staff can refund cosmetics, but not boosters. The use of the code or sale piece comes back. (The last two sentences are `NEW`.)
- **COS-012** [NEW] The shop has no paid random boxes. Any such feature needs legal advice first.

## 12. Advertising

Consent wording, age limits and network contracts need **legal advice** (OPEN-D).

- **ADS-001** [UD6] Ads are managed in admin: placements, campaigns, network slots, schedules, frequency limits and targeting. Changes work without a restart.
- **ADS-002** [OLD, NEW] Placements: sidebar, page footer, overview card, and rankings page. No ad appears on login, account, privacy, checkout, battle, fleet launch or admin pages. The pages that may show ads are overview, buildings, research, shipyard, rankings and alliance.
- **ADS-003** [PLAN] House campaigns show the operator's own image and link and need no third party.
- **ADS-004** [CC, OPEN-D] Network slots are off by default and need the provider's data, an admin's decision and the player's consent.
- **ADS-005** [CC, PLAN] Without consent, or after it is withdrawn, the browser makes no request to a third party. Withdrawal works on the next page at the latest.
- **ADS-006** [PLAN] Consent is asked without a preselected answer. Refusing takes no more steps than accepting. The answer is stored with time, version and purpose, and can be changed on the account page. The player confirms an age of 18 (a setting, up to 21). Consent is valid for 12 months; a new network, host or age asks again. After a refusal the question does not come back by itself. (The last three sentences are `NEW`.)
- **ADS-007** [PLAN] Targeting uses language and page only. No player id, name, email or game data is sent to a network.
- **ADS-008** [PLAN] An ad runs in a sandboxed frame. A hostile creative cannot run script in the page, read cookies or cover the game.
- **ADS-009** [PLAN] A campaign follows its schedule and its limit per player and day.
- **ADS-010** [OLD] Ads load after the page and never delay it. A failed or blocked ad leaves an empty space and no error.
- **ADS-011** [OLD, PLAN] Players with ad-free play see no ads and cause no ad request. It is sold for Dark Matter; whether a real-money purchase also gives it is a setting, on by default. Ads return when all payments were refunded. (The setting is `NEW`.)
- **ADS-012** [PLAN] Admin shows impressions and clicks per campaign and day, as totals without player ids. A click counts once for a view that the same player had at the same place within the last hour, and at most three times in 24 hours for one player and campaign. All others are counted apart, as refused, and are no error for the player. Which player saw which house ad is kept for this for 26 hours. (The rules for clicks are `NEW`.)
- **ADS-013** [NEW] Ads are labelled as advertising in the player's language and do not imitate game controls.
- **ADS-014** [OLD] Rewarded ads are not part of this specification. The old text only suggested considering them, and no decision was made.

## 13. Bots

- **BOT-001** [UD9, PLAN] Computer players build, research, trade, defend and raid through the same functions, costs and limits as people.
- **BOT-002** [CODE] Personalities include aggressive, defensive, trader, explorer, miner and balanced. Traders act more frequently on public market offers, adjusting lot sizes and prices to competing offers, spare cargo space, planet stocks and planned spending. All styles reject exchange rates below reference value for the bot before fees.
- **BOT-003** [PLAN] An admin sets the number per universe, personality, difficulty, active hours and actions per hour. All bots can be paused at once, within one minute, also those of one universe or a single one. Up to 50 can be made at a time. Difficulty is 1 to 10 (default 5); a bot is active 1 to 24 hours from a chosen hour in UTC (default 24) and acts 1 to 30 times an hour (default 6). (The numbers are `NEW`.)
- **BOT-004** [D23] Staff may choose whether to display each bot mark. Ordinary rankings exclude bots unless enabled by the server or universe. Every bot name ends in " [BOT]", which no person can choose. Staff may supply one nickname per new bot, with automatic suggestions for unused slots. Names must be unique within the batch regardless of case, start with a letter and use 3 to 16 ASCII letters, digits or underscores. Staff titles are reserved. The server adds a short unique suffix before the mark. Existing bots keep their names.
- **BOT-005** [PLAN] A bot performs only legal, affordable actions. After several simulated days its planet has developed.
- **BOT-006** [PLAN] The same state and seed give the same decisions. A restart continues the work.
- **BOT-007** [NEW] Raids require the bot’s own report on the current owner from the last 30 minutes with ships and defenses visible. Bots respect player protection, and one bot attacks the same player at most once a day. All bots together start at most 3 attacks and 3 espionage flights on one player in 24 hours (`bots.attacks_on_one_player_per_day`; 0 leaves people alone). A player can attack one bot 3 times (`bots.raids_per_bot_per_day`) and all bots 20 times (`bots.raids_by_player_per_day`) in 24 hours; 0 is no limit. A salvo of missiles counts as an attack.
- **BOT-008** [NEW] Bots do not chat or send private messages. Optional alliance permissions allow founding, receiving invitations, applying to publicly marked bot-led alliances and processing applications. Optional shopping permits one officer or booster per 24 hours within the configured budget from expedition-earned Dark Matter only. Bots cannot make payments or send gifts.
- **BOT-009** [NEW] Accounts of bots cannot sign in, and anti-cheat rules ignore them except as trade partners. One-sided trades with a bot are only a note for staff and never ban anybody by themselves.
- **BOT-010** [NEW] Removing bots from a universe follows the normal account deletion and leaves no fleets behind: their fleets come home first, and then one admin approves the deletion of all of them at once. The page shows how many removals wait and which ones; approved are exactly those that were shown and have not changed since, up to 500 at once, with a reason and a step-up. The server rejects unrelated requests. It also rejects the requester’s own removal unless the sole administrator exception in MCP-011 applies. Each refusal gives a reason. With several database servers the admin chooses one, and list, approval and removal are those of that server; a request that was shown on another server is refused, and then nothing of the approval happens. (All from "The page shows" on is `NEW`.)
- **BOT-011** [NEW] Three independent permissions let bots claim one daily check-in per UTC day under universe settings, earn ordinary gameplay achievements with their configured rewards and display public badges, and wear avatars they own. The achievement worker applies the same thresholds and multipliers to eligible progress. Pausing and re-enabling cannot repeat a payout. Badge and avatar permissions default on, daily claims default off. Bots can claim eligible Matrix rewards. Shopping requires a separate budget and permission and can include unlimited common badges and avatars. Staff-granted achievements, paid milestones and season prizes are excluded. Daily and achievement payments do not increase the expedition-funded shopping allowance.

## 14. Planet images

- **IMG-001** [UD5] Every planet and moon has its own rendered image from the planet engine, at a quality comparable to OGame. The art is original; no OGame image or layout is copied.
- **IMG-002** [PLAN] Families: rocky, moon, temperate, ocean, desert, ice, gas giant, ice giant, lava, sulfur, clouded, carbon, exotic, eyeball and city. The family follows position, temperature and seed.
- **IMG-003** [PLAN] Images: a globe at 64, 128, 256, 512 and 1,024 pixels, and two banners, seen from orbit and from the surface, of 1,280 x 480 and 1,920 x 720 pixels. The globe of 512 pixels and both banners exist by day and at night. Giants get a view above the clouds.
- **IMG-004** [PLAN] Every family is judged by eye from contact sheets: each size, day, quarter and crescent light, three seeds, on dark and light backgrounds.
- **IMG-005** [PLAN] Seven criteria are scored 1 to 5: relief strongest near the shadow line; natural coasts and borders with detail at several scales; an atmosphere that fades softly and suits the type; clouds with structure and shadow; sun glint on water only; a family recognisable at 64 pixels; variety between seeds without repetition, seams, pinched poles or bands.
- **IMG-006** [PLAN] It passes only if no score is under 4, for any family and size. The renderer's author and the verifiers score separately. Automatic tests alone never pass this item, and the final sheets are shown to the user.
- **IMG-007** [PLAN] The same planet always gives the same image. Two planets of one family look different.
- **IMG-008** [PLAN] Rings cast and receive shadows. Giants have flowing bands and storms.
- **IMG-009** [PLAN] The surface banner shows the state of construction in visible steps, after 1, 10, 40, 90 and 150 building levels on planets and 1, 3, 6, 10 and 15 on moons. Only the owner sees this banner. (The steps and the last sentence are `NEW`.)
- **IMG-010** [PLAN] A worker renders when somebody first looks at a planet and when a visible step has changed. Until then the page shows a base image of the family, or the planet as it looked before, and changes it without loading again.
- **IMG-011** [PLAN] Images are cached by seed, engine version, family and size. A cached request renders nothing. At most 2,048 MB are kept (`PLANET_IMAGES_MAX_MB`), and those not used for longest go first. At most 5,000 wait. (The numbers are `NEW`.)
- **IMG-012** [PLAN] Every image address returned by the server answers 200. Addresses are signed, long-lived, readable without login, and reveal no owner. The name in an address is encrypted, so neither the seed nor the construction can be read from it. A finished picture may be kept for a year, a stand-in is not stored by the browser. Browsers without WebP get a PNG. (All after "without login" is `NEW`.)
- **IMG-013** [PLAN] A changed address or an unlisted size is refused with 404 and does not start a render. A page can ask for up to 40 pictures at a time. (The number is `NEW`.)
- **IMG-014** [PLAN] With 4 threads a globe takes at most 3 s, a banner 10 s at 1,280 pixels and 15 s at 1,920. Measured: globes 0.4 and 2.4 s, from orbit 3.7 and 8.3 s, from the surface 5.5 and 11.1 s. Rendering must not slow game requests. (The numbers are `NEW`.)
- **IMG-015** [NEW] A failed render keeps the base image, is retried and is visible in monitoring.
- **IMG-016** [UD5] The overview shows the chosen planet from orbit. On the moons page, players can switch between orbit and surface with mouse, touch or keyboard. The tab remembers the moon view. Both pages announce the view and time of day and show sunrise, sunset and twilight in server time (UTC).
- **IMG-017** [UD5] By default, artwork follows the rotation of the selected world using server time. Planets have 20–30 hour days and moons have 36–96 hour days, with distinct offsets. Dawn and dusk each span 6% of a rotation. Appearance settings allow fixed day or night lighting in this browser. The footer keeps showing the actual local phase and UTC sunrise and sunset.
- **IMG-018** [UD5] A moon stands in the picture of its planet only if it exists, with its own globe, larger for a larger diameter. A moon shows its own planet. The engine draws no moon and no planet beside another; rings, stars, clouds and weather are nature and stay. A new moon appears and a destroyed one goes without a reload.
- **IMG-019** [UD5] Clouds drift, stars and city lights twinkle, water glints, molten rock glows, storms light up the clouds from within for two seconds and never flash. All of it stands still with reduced motion, the calm setting or saving of data, in a hidden tab, outside the visible part, and after "Pause animation". A picture that stands still shows the same things.
- **IMG-020** [UD5] What can be seen as an object in the picture is there in the game, and what is there in a noticeable amount can be seen. Each object is a link to its page and is named in the spoken text. Ships keep clear of the moon or planet in the sky where there is room, and what has the keyboard focus stands in front of everything else. It changes with the game, without a reload. An enemy fleet shows only what the list of fleets says already. Steps (from this amount → so many pieces):

| Steps | From → pieces |
| --- | --- |
| `scene:debris` | 300 → 3; 10,000 → 8; 100,000 → 16; 1,000,000 → 28; 10,000,000 → 44 |
| `scene:satellites` | 1 → 1; 5 → 2; 20 → 4; 100 → 7; 500 → 12 |
| `scene:units` | 1 → 1; 10 → 2; 100 → 3; 1,000 → 4 |

  Debris counts metal, crystal and deuterium together, and each resource has pieces by its share. The planet and its moon share one field. `units` holds for each kind of ship, defence and missile; of more than six kinds the six largest are shown. Seen from orbit: ships that stand there and fleets, from 300 seconds before they arrive to 300 seconds after they leave, and while they hold. Seen on the surface: the building and the ship being built now, defences, missiles, and on a moon its lunar base, phalanx and jump gate. In both: moon or planet, debris, solar satellites.
- **IMG-021** [NEW] Every kind of picture the server offers for a planet is used by a page.
- **IMG-022** [UD5] After a battle at a planet its picture shows smoke for 30 minutes and scorch marks for 6 hours, and the shield domes flicker for 10 seconds, softly and less than three times a second. It follows from the newest battle report the player may read, and is gone when that report is. (The numbers are `NEW`.)
- **IMG-023** [UD5] The place, hills and shore of a landscape follow from the planet's own fixed values. They stay the same through buildings, time of day and later improvements of the renderer.
- **IMG-024** [UD5] Every type of planet, and moons, are worlds of their own: land form, sky and haze, clouds and weather, rocks and plants, and the light of its star, on the ground and from orbit, by day, at dusk and at night. Two planets of one type still differ. Somebody who has not seen the list can name the type from the picture.
- **IMG-025** [UD5] A night has light of its own only from nature, such as lava, aurora, glowing sea life, lightning or stars. The only artificial light is that of what the player has built, on every type. Planets of the city type are the remains of an old, abandoned city, dark at night.
- **IMG-026** [UD5] Gas and ice giants have no ground. All buildings of the player stand on platforms above a sea of cloud, in the same steps of construction as elsewhere. Domes, defences, ships and debris are there too. Mines have a form that suits clouds, such as intakes and skimmers; their names and rules stay.
- **IMG-027** [UD5] A tidally locked world has no change of day and night: the settlement lies on the twilight border, the light stays, and the tooltip says why. Choosing day or night by hand still works.
- **IMG-028** [UD5] On a moon the sky is black by day and shadows are hard. Its planet stands large in the sky, in the phase that fits the hour.
- **IMG-029** [NEW] Every system has its own star of one of seven kinds: red dwarf, orange, yellow, yellow-white, white, blue-white, red giant. Universe, galaxy and system give kind, surface temperature and size, always the same and without being stored. It changes no number of the game: the temperature of a planet follows from its position (PLN-003), and the orbits are as wide as this star needs for that temperature.
- **IMG-030** [NEW] Both maps show the star of each system in its colour and size, the pictures of the planets and moons that are there, and debris in the share of its resources. Kind and temperature of the star and the distance of a chosen position are also written as text. The map does not tell the diameter of a foreign planet, because it would give away the number of its fields.
- **IMG-031** [NEW] Every ship, building, defence, missile and technology has its own original picture, modelled and lit by `game-object-visuals`. The pages for building, research, shipyard, defences, missiles and moons show it beside the name, as decoration for screen readers. A thing in the game's lists without a picture fails a test, and so does a picture of a thing the game does not know.
- **IMG-032** [NEW] Buildings are drawn in three stages, from level 1, 5 and 15. Buildings and defences are drawn by day and by night, and are laid over one of seven grounds: desert, green, ice, rock and lava by the family of the planet, the surface of a moon, or an orbit. The ground of a giant is ice.
- **IMG-033** [NEW] These pictures are the same for all players. They are drawn once into WebP files by `draw_objects files`, with the same bytes on every system and any number of threads. A digest of the model, the view and the engine beside the files shows which are out of date. Their address contains a digest of the whole set, so browsers keep them for good.
- **IMG-034** [NEW] At 48 pixels and below a thing has a design made for that size, on screens of every density: a clear outline and one feature that only it has. The large picture made small is never shown there. No two icons of one group (units, buildings, technologies, officers) are nearly the same picture: at 28 pixels they differ by at least 0.17 on a scale from 0 to 1, over all pixels where one of them shows something.
- **IMG-035** [NEW] The name of a building, technology, unit, officer or resource on its card or line opens one shared window with its picture, what it is, and the level, price and requirements of the card. The window shows the large picture; a thing without one shows its small design, no larger than it is sharp. Its picture is loaded only when the window opens.
- **IMG-037** [NEW] Every planet and moon has a type with a name that players understand, such as "Ocean world", in every language. It follows from the same archetype as the picture, and the server delivers it, so name and picture cannot disagree. The overview shows it as the first fact, with a tooltip that describes such a world and says that the type is only for looks. The list of colonies, the page of the moons and both forms of the system map show it as well. For a foreign place it tells no more than its picture. The player guide has one line for each type.

## 15. Pages and themes

- **UIX-001** [OLD, PLAN] Pages: overview, buildings, research, shipyard, defence, fleet, galaxy, reports, moon, alliance, messages, chat, marketplace, rankings, achievements, notifications, shop, account, privacy. Also missiles, vacation, simulator, player profile and Matrix; for alliances the treasury, depot, directory, wars, diplomacy and management; for accounts security, two-step sign-in, email, password, notices, appearance, phone, assistants; and without login the start page, sign-in, registration, new password, email confirmation, appeal, terms and privacy policy.
- **UIX-002** [PLAN] Every page shows real data, with a loading, an empty and an error state. An error state offers a retry and invents nothing.
- **UIX-003** [PLAN] A status message stays until the player closes it or acts again. A refresh does not move the focus or clear a form.
- **UIX-004** [OLD, PLAN] The galaxy has a list and a canvas map. Everything on the map is also available in the list and by keyboard.
- **UIX-005** [OLD] Countdowns follow server time and reach zero together with the event.
- **UIX-006** [OLD] When the connection is lost the page says "Reconnecting". During maintenance it shows the notice from the server.
- **UIX-007** [PLAN] An expired access token refreshes without notice. A revoked session leads to the login page and keeps no private data on screen.
- **UIX-008** [OLD] The last two versions of Chrome, Firefox, Safari and Edge are supported. (Two versions is `NEW`.)
- **UIX-009** [OLD, PLAN] Pages work from 320 pixels wide upwards.
- **UIX-010** [OLD] A player can choose a theme or enter custom CSS, up to 32 KB, which affects only their own view. Four themes are free, two must be owned. High contrast can be chosen too; for movement see UIX-027. (The size and the last two sentences are `NEW`.)
- **UIX-011** [OLD, PLAN] Custom CSS passes an allowlist of properties and is limited to the game area. `position: fixed`, `url()`, `@import`, and escaped forms of them are removed. So are attribute selectors, `:has()`, `attr()`, custom properties, sizes, transforms, negative margins, and every other at-rule or function that is not on the list. At most 300 rules. The player sees what was left out and why. (All after the second sentence is `NEW`.)
- **UIX-012** [NEW] Custom CSS never applies to account, checkout, consent or privacy pages, and a safe link turns it off.
- **UIX-013** [PLAN] A cancelled checkout returns to the page of the order, which says so and leads to the shop. Nothing is credited, and the order can still be paid or cancelled.
- **UIX-014** [OLD] Long lists are loaded in pages, and images only when needed.
- **UIX-015** [PLAN] Retrying a failed send stores one message.
- **UIX-016** [NEW] Actions that lose something (abandon, disband, delete, destroy) ask for confirmation and name what will be lost.
- **UIX-017** [NEW] A change between pages of the game loads no new document and no script; address, title, marked link, focus, back and forward work as with one. The first document brings the first answers with it. A new document is loaded after an update of the site, for a page with frames of advertisers, for the privacy page, and always while staff look at a player's pages.
- **UIX-018** [NEW] A page that was shown before appears at once with what was known, and is asked for again. An order given meanwhile waits for the new state and is not sent if what was pressed has changed. If the state cannot be renewed, the page says how old it is and sends nothing. Countdowns take the time that has passed into account.
- **UIX-019** [NEW] What is known of a player is kept only in the memory of the open page, never in storage of the browser or a shared cache. It is gone after signing out, a ban, a change of account or language, in every open window and with the back button too. Answers about sign-in, privacy, tokens, payments and phone numbers are never kept.
- **UIX-020** [NEW] The player site can be installed as an app, with name, description, icons, screenshots and shortcuts in the language of the player. Every page offers it where the browser allows it, and explains it on iPhone and iPad. The window of the app has a way back and leaves the edges of the screen free. The admin site and the view of staff on a player's pages cannot be installed.
- **UIX-021** [NEW] Without a connection an open page shows its last state and says how old it is, and any other address shows a page that says so in the language chosen last. No order waits to be sent later. The wanted page opens once there is a connection.
- **UIX-022** [NEW] A service worker keeps only files of the site, the page for the time without a connection and help pages without names. Pages, answers of the game, pictures of planets, sign-in and payments always come from the server. The site works without the worker, behind a password too, and the operator can take the worker out of every browser.
- **UIX-023** [NEW] An open page tells that there is a new version of the site, and loads it only when the player says so or goes to another page. Files of two versions are never mixed.
- **UIX-024** [CC, NEW] The main pages of the game begin with one shared header: the title as real text, the chosen planet with its coordinates, two to four true facts, and the main way on from the page if there is one. Its picture is that of the player's own planet or moon. The server writes the header with its full height, so nothing moves when picture and figures arrive. It asks the server for nothing by itself, and figures never stand beside the name of another planet. Words have a dark ground of their own on every picture, by day and night.
- **UIX-025** [CC, NEW] Buildings, research, shipyard, defences and missiles show the planet from the ground; fleet, galaxy, reports, simulator, alliance, marketplace, achievements, ranking and both shops from orbit. Each of them looks at a place of its own in that view, always the same one, so that a page is known by its picture. A page can have a scene of its own instead, which is part of the site and stands in the place of the planet view; the name, the coordinates and the figures stay those of the planet. Moons has its own scene. Each illustrated header follows the local clock or the chosen lighting override. The overview has the large picture in its contents instead. The leaderboard and notifications have their own pictures and figures without planet details. Messages, chat, profiles, vacation and the account have the title alone. A picture never shows a word for something that is not in it.
- **UIX-026** [CC, NEW] A player can have the header large, small or without a picture, on all devices. It is large at first, also where the device asks for less transparency: there the words stand on one solid colour beside the picture. High contrast, forced colours, print and a browser that saves data never have the picture, and then it is not fetched, either.
- **UIX-027** [NEW] One setting, "Animations", decides about everything that moves on the pages: as the device asks (at first), always, or reduced. "Always" and "reduced" hold on all devices of the player, whatever those ask for. Where a device has animations switched off and the player has not chosen yet, the overview and the page of the setting ask quietly whether to show them, until it is answered once. The choice is also remembered on the device for the pages without a session, in the functional cookie `universus_motion`; "as my device" removes it, and on a sign-in the account goes before it. Without a script nothing moves. Staff who look at a player's pages keep to their own device. A choice of the background or of the header never makes anything move.
- **UIX-028** [CC, NEW] Behind every page of the game is one quiet space in the colours of the theme: clouds, a distant band, stars and a far galaxy, faded, with nothing that looks as if it could be used. A plain colour stands there first. Cards are solid. Text that stands on space itself has a soft dark ground of its own and keeps the contrast of A11-005 in every theme. It stays in place while the page scrolls and is fetched once. A player can have it normal, weaker or not at all. At first the choice is left to the device: the ground is plain where the device asks for less transparency, and the page of the choice says that this is the reason. It is plain for a browser that saves data, too. "Normal" and "weaker" go before the wish of the device. High contrast, forced colours and print always have a plain ground. The admin site has light from one corner alone.
- **UIX-030** [NEW] The player guide is at `/help` without signing in, in all six languages. Each page of the game leads to its chapter, and every link leads to a chapter or section that exists. The same text is in `docs/player-guide` in English.
- **UIX-031** [NEW] Numbers and tables of the player guide come from the rules of the program. A value that an operator can change is marked as a setting with its shipped value. The guides tell players nothing about how the anti-cheat judges.
- **UIX-032** [NEW] All guides share one layout: sidebar, place on the page, previous and next, light or dark as the device asks, print. The search answers while typing and forgives missing accents and small typing errors. Sections with all words come first, then pages with all words, then those with most of them. If nothing fits, it says so and offers the nearest chapters. It loads its index only when opened, and works with the keyboard alone and with a screen reader. Without a script everything can still be read.
- **UIX-033** [NEW] The admin site shows the guide for moderators, for staff and for servers to those whose rights need it.
- **UIX-034** [NEW] The same guides can be built as plain files for any web server. They load nothing from another address. A broken link or a missing page stops the build.
- **UIX-035** [NEW] A message lies over the page and moves nothing on it. It never covers the control in use, a dialog or, at the end of the page, the last button. At most three are shown at once, one where there is little room, and the rest in one line that opens them; warnings, losses and refusals are shown before good news, also newer one. Good news goes by itself after some seconds, but not while the pointer or the focus is on it; everything else stays until the player closes it.
- **UIX-036** [NEW] A part of a page that was refused because of too many requests (SEC-009) says so and loads by itself once the time the server named is over, up to 4 seconds later so that several tabs do not ask at once. It takes no form away that is being filled in and does not move the focus. After four tries only the button to try again is left.
- **UIX-040** [NEW] Behind the pages for signing in, signing up and getting back into an account a planet, its moon and the stars move slowly. A still picture is there first, and the form never waits for the rest. Nothing blinks, and every text keeps its contrast at the brightest moment. It stands still in a hidden tab, with a low battery, with saved data, with more contrast, and where the device asks for less motion until the visitor starts it. A button pauses it, and only that click sets the cookie `universus_motion`, which keeps the choice on the device for a year. Without a graphics card it draws about eight times a second and rests after three minutes without input.
