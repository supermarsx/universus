# Features

Part of the [specification](spec.md). Tags are explained in [section 2 there](spec.md#2-how-to-read-a-requirement). Everything here is target behaviour.

## 1. Alliances

- **ALL-001** [OLD, CODE] A player without an alliance can found one with a unique name (3 to 50 characters) and tag (2 to 8 letters or digits), for the crystal cost in the settings (default 50,000). (The name length is `NEW`.)
- **ALL-002** [PLAN] Two simultaneous foundations with one tag give one alliance. The other is refused and pays nothing.
- **ALL-003** [OLD] Players apply with a message. Members with the right accept or refuse. An alliance can also invite, or close applications.
- **ALL-004** [CODE] An alliance has at most the number of members in the settings (default 100), checked when a member is accepted.
- **ALL-005** [D13, CODE] Ranks are fixed: founder, leader, officer, member, recruit. The founder can change what each rank below leader may do. Rights: manage members, manage ranks, declare war, manage diplomacy, manage resources, send announcements, view treasury, withdraw resources, manage territory, kick members.
- **ALL-006** [PLAN] A member without the right gets 403. Nobody can act on a member of equal or higher rank, or grant a right they lack.
- **ALL-007** [PLAN] Leaving or being kicked ends membership, chat access and protection from attacks by former allies at once.
- **ALL-008** [OLD] Diplomacy between alliances: neutral, pact, war. A pact needs acceptance by both; war is declared by one and both are told.
- **ALL-009** [NEW] A war ends by agreement or after 30 days. The alliance that destroyed more score value wins; a tie is a draw. The result is stored and counts for ACH-010.
- **ALL-010** [OLD] A circular reaches every member's inbox once.
- **ALL-011** [OLD] The founder can transfer the role, and must do so before leaving unless they are the last member. The founder can disband the alliance after typing its tag.
- **ALL-012** [NEW] If the founder's account is deleted or banned for good, the longest-serving member of the highest rank becomes founder.
- **ALL-013** [OLD] The alliance page shows description, logo, members, ranks, scores and online status. Description text is escaped, with a small safe markup. A logo is chosen from presets or uploaded as a checked PNG or WebP of at most 256 KB. (Upload limits are `NEW`.)
- **ALL-014** [NEW] The treasury holds donated resources. Deposits and withdrawals travel by transport fleet and are listed for members with the right to view it. **No executor is assigned the treasury; the rights exist in the current code.**

## 2. Messages and blocks

- **MSG-001** [OLD, PLAN] Players can send private messages: subject up to 100 characters, body 1 to 5,000. (The limits are `NEW`.)
- **MSG-002** [PLAN] A message reaches only its recipient, survives a restart, and is stored once even if the same send is retried.
- **MSG-003** [OLD] Inbox and outbox are paged, show unread counts, and separate player, battle, espionage, alliance and system messages.
- **MSG-004** [PLAN] Deleting a message hides it from the person who deletes it only.
- **MSG-005** [PLAN] A blocked sender is refused with a neutral message. A block also covers trade offers addressed to the player and joint-attack invitations. It does not prevent attacks. (The last two rules are `NEW`.)
- **MSG-006** [D16] A moderator can read a private message only after its recipient reported it. The report contains the message and up to five earlier ones of the conversation, and opening it is audited. (The five messages are `NEW`.)
- **MSG-007** [PLAN] A player can report a message, a chat line, a name or an alliance text, with a reason. Reporting again the same item adds to the same case.
- **MSG-008** [OLD] Player text is always shown escaped. No HTML, script or remote image from a player is ever rendered.
- **MSG-009** [OLD, UD17] Messages are deleted by the retention rules (RET-002).

## 3. Chat

- **CHT-001** [OLD, PLAN] There is a global channel per universe and one channel per alliance. Lines are stored and arrive live.
- **CHT-002** [CODE, NEW] Trade and help channels follow the same rules. Limits: global 500 characters and one line per 3 s; trade 500 and 5 s; alliance 1,000 and 2 s; help 500 and 5 s.
- **CHT-003** [PLAN] Opening a channel loads the last 50 lines, and older lines on request. (50 is `NEW`.)
- **CHT-004** [PLAN] A player who is not a member cannot read or subscribe to alliance chat. A leaving member stops receiving at once.
- **CHT-005** [OLD, PLAN] An admin-managed keyword filter hides, refuses or reports a line. It works per language and ignores case and accents. (The last sentence is `NEW`.)
- **CHT-006** [OLD, PLAN] A moderator can delete a line and mute a player for a time or for good, with a reason. A deleted line disappears from open windows. A muted player can read but not send, and sees why and until when.
- **CHT-007** [PLAN] An expired mute ends by itself.
- **CHT-008** [PLAN] A block hides the blocked player's lines from the blocker.
- **CHT-009** [PLAN] If live delivery is lost, the client reloads missed lines after reconnecting, in order and without duplicates.
- **CHT-010** [OLD] Moderators can search the global, trade and help logs. Reading an alliance log needs a report about it. (The second sentence is `NEW`.)

## 4. Notifications

- **NOT-001** [CODE] Types: fleet arrived, fleet returned, under attack, combat report, building complete, research complete, alliance invite, alliance message, trade offer, trade complete, achievement unlocked, system announcement.
- **NOT-002** [PLAN] A notification is stored, survives a restart, is delivered live to open windows, and is marked read once in all of them.
- **NOT-003** [D12] A player can switch each type on or off per channel: in game, sound, browser alert, email, SMS. Types are grouped into fleet and combat, construction, alliance, trade, and system.
- **NOT-004** [PLAN] A type switched off is not delivered on that channel. Security notices (password, sign-in method, ban) cannot be switched off.
- **NOT-005** [D12, OLD] Browser alerts and sound start off and are requested only when the player switches them on.
- **NOT-006** [PLAN] Email and SMS follow DLV-001 to DLV-010.
- **NOT-007** [NEW] Ten or more notifications of one type within a minute are shown as one summary.

## 5. Email and SMS delivery

- **DLV-001** [UD9, PLAN] Email and SMS are written to an outbox in the same transaction as their cause, and sent by a worker.
- **DLV-002** [CODE] States: pending, leased, retry, sent, dead, suppressed. A lease lasts 90 s; a worker claims up to 20 jobs at a time (at most 100).
- **DLV-003** [PLAN] An attempt is counted when sending starts. A slow provider must not turn an unsent job into a dead one.
- **DLV-004** [CODE] Each job has an idempotency key. One password-reset request delivers one email.
- **DLV-005** [PLAN] Consent, preferences and block lists are checked again just before sending. A refused job becomes suppressed.
- **DLV-006** [PLAN] Default policy: security messages by email always; purchase receipts by email; attack alerts only with consent; nothing by SMS without a verified number and consent. The policy is a setting.
- **DLV-007** [PLAN] A phone number is verified by a six-digit code, valid 10 minutes, with 5 tries. Consent can be withdrawn on the account page and by replying STOP. (The numbers and STOP are `NEW`.)
- **DLV-008** [PLAN] Messages are written in the player's language and render in all six.
- **DLV-009** [PLAN] Staff can requeue a dead job once, and the action is audited. Destination and text never appear in logs or audit.
- **DLV-010** [PLAN] Without provider credentials the channel is off and says so in admin. No message is reported as sent that was not handed to a provider.

## 6. Rankings and profile

- **RNK-001** [OLD, CODE] A player earns 1 point per 1,000 resources spent on finished buildings, research, ships and defences. Categories: total, economy, research, military.
- **RNK-002** [D14] Destroyed units and lost planets or moons lower the score by the points they gave.
- **RNK-003** [PLAN] Score and rank change right after a completion or battle.
- **RNK-004** [OLD] The alliance score is the sum of its members' scores. All members count, also one who is not ranked.
- **RNK-005** [OLD, PLAN] Rankings are per universe, paged, 50 per page, with name, alliance and score, and jump to the player's own row. Equal scores are ordered by who reached the score first. (Page size and order are `NEW`.) Rankings name players, so they are for signed-in players only. (`NEW`)
- **RNK-006** [PLAN] PostgreSQL is the source; Redis holds a cache. With Redis stopped, the same ranking is served. The cache holds only an order. PostgreSQL checks each time whether that order is still current, and supplies names and scores.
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
- **ACH-008** [CODE] A ladder is a season with start, end, ranking rule and rewards. Admins create seasons, each for one universe and one score category. The rule is the score won since the start (the default) or the score at the end; rewards are Dark Matter by rank. (The rules are `NEW`.) A season whose dates have passed is closed and is not shown as running.
- **ACH-009** [NEW] When a season ends, its ranking is frozen and rewards are paid once. An erased player keeps the place without a name. After a universe merge a season goes on in the target universe.
- **ACH-010** [CODE] Initial catalogue: the table below. Every entry must have a test that earns it.
- **ACH-011** [PLAN] An admin can switch an entry on or off and change points and reward. Changes do not take away what was earned.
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
- **MKT-003** [PLAN] On listing, the goods, the cargo ships and the fuel are reserved and cannot be used for anything else. Listing goods or ships one lacks is refused.
- **MKT-004** [D21] The buyer reserves payment, ships and fuel in the same way when accepting. Acceptance launches both deliveries at once, each with its owner's cargo ships, under the normal flight rules.
- **MKT-005** [D21] Trade fleets cannot be attacked, scanned for cargo or recalled, and return empty after unloading.
- **MKT-006** [PLAN] The trade is complete when both fleets have arrived. Goods delivered by the first are usable at once.
- **MKT-007** [PLAN] Fifty simultaneous acceptances give one trade; the others are refused and lose nothing.
- **MKT-008** [PLAN] A listing ends by cancel (before acceptance only) or expiry (default 48 hours), and everything reserved is returned.
- **MKT-009** [CODE, PLAN] The fee (default 10% of the goods sold, paid by the seller) is a setting. It is shown before listing and is removed from the game.
- **MKT-010** [CODE] The reference ratio metal : crystal : deuterium is 3 : 2 : 1. A listing that differs by more than a factor in the settings is refused. (The bound is `NEW`; default 2.)
- **MKT-011** [PLAN] Apart from the fee and the fuel, the total of every resource is the same before and after completion, cancel, expiry and a restart in the middle.
- **MKT-012** [PLAN] Both sides see running deliveries with arrival times, and their trade history.
- **MKT-013** [PLAN, NEW] Trade is refused in vacation, between a player and themselves, and with a blocked player. A player may have 10 open listings and create 20 an hour. A player who is banned has listings cancelled; deliveries under way finish.

## 9. Payments

Tax, invoices, consumer refund rights, permitted countries and minimum age need **legal advice** (OPEN-D). This section describes product behaviour and claims no compliance.

- **PAY-001** [UD8, CC] Players can buy Dark Matter through Stripe, PayPal, Adyen or Mollie, behind one interface.
- **PAY-002** [CC] A gateway without complete credentials is off, is not offered, and says so in admin. With all gateways off, the shop explains that purchases are not available.
- **PAY-003** [CC, OPEN-D] Live mode also needs an explicit financial retention setting, the legal seller details, the allowed countries and the minimum age. If one is missing, live checkout is refused.
- **PAY-004** [PLAN] Checkout happens on the gateway's page or its own embedded fields. Card data never reaches the Universus servers.
- **PAY-005** [PLAN] The server sets price and currency from the catalogue. A price sent by the client is ignored.
- **PAY-006** [OLD, PLAN] Dark Matter is credited only on a verified confirmation from the gateway, never because the browser returned to the site.
- **PAY-007** [PLAN] Every change of balance is an entry in an append-only ledger with reason, amount, reference and whether it was bought or earned. The balance always equals the sum of the entries.
- **PAY-008** [PLAN] One notice delivered ten times credits once. Notices that arrive in the wrong order lead to the same final state.
- **PAY-009** [PLAN] A notice with a changed body, a wrong key, an old timestamp or a repeated id is refused and logged without its secrets.
- **PAY-010** [PLAN] Two simultaneous purchases with funds for one give one success.
- **PAY-011** [D22] A refund or dispute removes the credited amount. If it was spent, the balance becomes negative. This blocks spending, not play.
- **PAY-012** [PLAN] Order states: created, pending, paid, failed, cancelled, refunded, partly refunded, disputed. The player sees their orders and states.
- **PAY-013** [PLAN] A reconciliation job compares orders with each gateway daily, completes confirmed orders whose notice was lost, and reports every other difference.
- **PAY-014** [PLAN] Orders carry their universe and shard, so a notice reaches the right account.
- **PAY-015** [PLAN] Refunds start in admin, need the finance right and a fresh second factor, and are audited.
- **PAY-016** [OLD, NEW] Purchase limits per day and month are settings, and an order above a set amount waits for staff review.
- **PAY-017** [PLAN] No secret, card number or full gateway response appears in logs, errors or audit.
- **PAY-018** [PLAN] For each gateway, pay, fail, cancel, refund and dispute must pass against a local fake. Live checks need the user's sandbox accounts and are reported as not done until then.
- **PAY-019** [CODE] Initial packs in US dollars: 500 for 2.99, 2,500 for 9.99, 6,500 for 19.99, 15,000 for 39.99. Prices are editable per currency.
- **PAY-020** [OPEN-D, NEW] The buyer sees the seller, the full price with tax, the terms and the consent to immediate delivery before paying, and gets a receipt by email. The wording needs legal advice.

## 10. Premium effects

- **PRM-001** [OLD] Dark Matter buys resource packs, boosters, officers, cosmetics and ad-free play. All of it is bought through the ledger.
- **PRM-002** [CODE] Boosters (factor, hours, price): production 1.1, 24, 500; 1.2, 72, 1,200; 1.3, 168, 3,000. Research speed 1.25, 48, 1,000; 1.5, 24, 2,000. Building speed 1.2, 48, 1,000. Fleet speed 1.3, 24, 800. Resource protection 1.5, 72, 1,500. Resource packs (metal / crystal / deuterium, price): 50,000 / 30,000 / 10,000 for 1,000; 300,000 / 150,000 / 75,000 for 5,000; 1,000,000 / 500,000 / 250,000 for 15,000.
- **PRM-003** [PLAN] A booster takes effect at purchase and ends exactly at its time, including in the lazy resource calculation. A 20% booster raises production by 20%.
- **PRM-004** [CODE, NEW] Officers cost 5,000 for 7 days. Commander: two waiting building orders per planet, which start and are charged one after another. Admiral: two more fleet slots and 5% fewer ship losses. Engineer: 10% more energy and defence. Geologist: 10% more mine output. Technocrat: 25% faster research.
- **PRM-005** [NEW] Buying a running effect again extends it. Two boosters of one kind do not add up; the stronger one counts.
- **PRM-006** [PLAN] A purchase that cannot take effect is refused and costs nothing.
- **PRM-007** [OLD] Prices, effects and durations are settings. A change does not affect effects already bought.
- **PRM-008** [NEW] Resource packs are limited to one of each per day, so that they stay a convenience (GEN-011).

## 11. Cosmetics, promotions, sales and Matrix

- **COS-001** [UD9, CODE] Cosmetics: ship skins, building skins, themes, decorations, badges and avatars, each with a rarity. They never change game values.
- **COS-002** [PLAN] A player owns a cosmetic once and can wear one per kind. Other players see it.
- **COS-003** [PLAN] Buying an owned cosmetic is refused.
- **COS-004** [PLAN] A promotion code gives a percentage or fixed discount or an item, with a time window, a total limit and a limit per player (default 1).
- **COS-005** [PLAN] An unknown, expired or used-up code is refused and says which. A single-use code redeemed by 50 players at once works once.
- **COS-006** [NEW] Code attempts are limited to 10 per player an hour.
- **COS-007** [PLAN] A sale has a price, a window and optional stock. The sale price applies only inside the window, checked at purchase by server time. Stock never goes below zero.
- **COS-008** [NEW] One code or one sale price applies per purchase, whichever is lower. They do not add up.
- **COS-009** [CODE, PLAN] The Matrix is a loyalty track with levels 1 to 10. Points come from play and from purchases. Each level unlocks catalogue items. Points per source, thresholds and items are settings.
- **COS-010** [NEW] Matrix rewards are cosmetics and small conveniences only (GEN-011). Every level must be reachable by play alone.
- **COS-011** [PLAN] A refund removes the points and items it gave, if they can be identified.
- **COS-012** [NEW] The shop has no paid random boxes. Any such feature needs legal advice first.

## 12. Advertising

Consent wording, age limits and network contracts need **legal advice** (OPEN-D).

- **ADS-001** [UD6] Ads are managed in admin: placements, campaigns, network slots, schedules, frequency limits and targeting. Changes work without a restart.
- **ADS-002** [OLD, NEW] Placements: sidebar, page footer, overview card, and rankings page. No ad appears on login, account, privacy, checkout, battle, fleet launch or admin pages.
- **ADS-003** [PLAN] House campaigns show the operator's own image and link and need no third party.
- **ADS-004** [CC, OPEN-D] Network slots are off by default and need the provider's data, an admin's decision and the player's consent.
- **ADS-005** [CC, PLAN] Without consent, or after it is withdrawn, the browser makes no request to a third party. Withdrawal works on the next page at the latest.
- **ADS-006** [PLAN] Consent is asked without a preselected answer. Refusing takes no more steps than accepting. The answer is stored with time, version and purpose, and can be changed on the account page.
- **ADS-007** [PLAN] Targeting uses language and page only. No player id, name, email or game data is sent to a network.
- **ADS-008** [PLAN] An ad runs in a sandboxed frame. A hostile creative cannot run script in the page, read cookies or cover the game.
- **ADS-009** [PLAN] A campaign follows its schedule and its limit per player and day.
- **ADS-010** [OLD] Ads load after the page and never delay it. A failed or blocked ad leaves an empty space and no error.
- **ADS-011** [OLD, PLAN] Players with ad-free play see no ads and cause no ad request. It is sold for Dark Matter; whether a real-money purchase also gives it is a setting, on by default. (The setting is `NEW`.)
- **ADS-012** [PLAN] Admin shows impressions and clicks per campaign and day, as totals without player ids. A click counts once for a view that the same player had at the same place within the last hour, and at most three times in 24 hours for one player and campaign. All others are counted apart, as refused, and are no error for the player. Which player saw which house ad is kept for this for 26 hours. (The rules for clicks are `NEW`.)
- **ADS-013** [NEW] Ads are labelled as advertising in the player's language and do not imitate game controls.
- **ADS-014** [OLD] Rewarded ads are not part of this specification. The old text only suggested considering them, and no decision was made.

## 13. Bots

- **BOT-001** [UD9, PLAN] Computer players build, research, trade, defend and raid through the same functions, costs and limits as people.
- **BOT-002** [CODE] Personalities: aggressive, defensive, trader, explorer, miner, balanced.
- **BOT-003** [PLAN] An admin sets the number per universe, personality, difficulty, active hours and actions per hour. All bots can be paused at once, within one minute.
- **BOT-004** [D23] Bots carry a visible mark everywhere their name appears and are left out of rankings.
- **BOT-005** [PLAN] A bot performs only legal, affordable actions. After several simulated days its planet has developed.
- **BOT-006** [PLAN] The same state and seed give the same decisions. A restart continues the work.
- **BOT-007** [NEW] Bots respect player protection, and one bot attacks the same player at most once a day.
- **BOT-008** [NEW] Bots do not chat, send messages, join alliances with players, or buy anything.
- **BOT-009** [NEW] Accounts of bots cannot sign in, and anti-cheat rules ignore them except as trade partners.
- **BOT-010** [NEW] Removing bots from a universe follows the normal account deletion and leaves no fleets behind.
- **BOT-011** [NEW] Bots earn no achievements, badges or rewards, not from staff either, and are never the first to reach something. Their statistics go on. What bots had earned before this rule is taken back, and the Dark Matter is booked in the ledger as `achievement_taken_back`.

## 14. Planet images

- **IMG-001** [UD5] Every planet and moon has its own rendered image from the planet engine, at a quality comparable to OGame. The art is original; no OGame image or layout is copied.
- **IMG-002** [PLAN] Families: terrestrial, ocean, desert, ice, volcanic, toxic, carbon, city, rocky, gas giant, ice giant, and moons. The family follows position, temperature and seed.
- **IMG-003** [PLAN] Images: a globe at 64, 128, 256, 512 and 1,024 pixels, and a surface banner at 1,280 and 1,920 pixels wide. Giants get a view above the clouds.
- **IMG-004** [PLAN] Every family is judged by eye from contact sheets: each size, day, quarter and crescent light, three seeds, on dark and light backgrounds.
- **IMG-005** [PLAN] Seven criteria are scored 1 to 5: relief strongest near the shadow line; natural coasts and borders with detail at several scales; an atmosphere that fades softly and suits the type; clouds with structure and shadow; sun glint on water only; a family recognisable at 64 pixels; variety between seeds without repetition, seams, pinched poles or bands.
- **IMG-006** [PLAN] It passes only if no score is under 4, for any family and size. The renderer's author and the verifiers score separately. Automatic tests alone never pass this item, and the final sheets are shown to the user.
- **IMG-007** [PLAN] The same planet always gives the same image. Two planets of one family look different.
- **IMG-008** [PLAN] Rings cast and receive shadows. Giants have flowing bands and storms.
- **IMG-009** [PLAN] The surface banner shows the state of construction in visible steps.
- **IMG-010** [PLAN] A worker renders on colonisation and when a visible step changes. Until then the page shows a base image of the family.
- **IMG-011** [PLAN] Images are cached by seed, engine version, family and size. A cached request renders nothing.
- **IMG-012** [PLAN] Every image address returned by the server answers 200. Addresses are signed, long-lived, readable without login, and reveal no owner. (The last point is `NEW`.)
- **IMG-013** [PLAN] A changed address or an unlisted size is refused and does not start a render.
- **IMG-014** [PLAN] P3 measures and states the time from colonisation to own image. Rendering must not slow game requests.
- **IMG-015** [NEW] A failed render keeps the base image, is retried and is visible in monitoring.

## 15. Pages and themes

- **UIX-001** [OLD, PLAN] Pages: overview, buildings, research, shipyard, defence, fleet, galaxy, reports, moon, alliance, messages, chat, marketplace, rankings, achievements, notifications, shop, account, privacy.
- **UIX-002** [PLAN] Every page shows real data, with a loading, an empty and an error state. An error state offers a retry and invents nothing.
- **UIX-003** [PLAN] A status message stays until the player closes it or acts again. A refresh does not move the focus or clear a form.
- **UIX-004** [OLD, PLAN] The galaxy has a list and a canvas map. Everything on the map is also available in the list and by keyboard.
- **UIX-005** [OLD] Countdowns follow server time and reach zero together with the event.
- **UIX-006** [OLD] When the connection is lost the page says "Reconnecting". During maintenance it shows the notice from the server.
- **UIX-007** [PLAN] An expired access token refreshes without notice. A revoked session leads to the login page and keeps no private data on screen.
- **UIX-008** [OLD] The last two versions of Chrome, Firefox, Safari and Edge are supported. (Two versions is `NEW`.)
- **UIX-009** [OLD, PLAN] Pages work from 320 pixels wide upwards.
- **UIX-010** [OLD] A player can choose a theme or enter custom CSS, up to 32 KB, which affects only their own view. (The size is `NEW`.)
- **UIX-011** [OLD, PLAN] Custom CSS passes an allowlist of properties and is limited to the game area. `position: fixed`, `url()`, `@import`, and escaped forms of them are removed.
- **UIX-012** [NEW] Custom CSS never applies to account, checkout, consent or privacy pages, and a safe link turns it off.
- **UIX-013** [PLAN] A canceled checkout returns to the shop and changes nothing.
- **UIX-014** [OLD] Long lists are loaded in pages, and images only when needed.
- **UIX-015** [PLAN] Retrying a failed send stores one message.
- **UIX-016** [NEW] Actions that lose something (abandon, disband, delete, destroy) ask for confirmation and name what will be lost.
