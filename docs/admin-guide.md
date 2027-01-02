# Admin guide

For the staff of a game. How to make the first administrator and find the address of the site is in [Installing](server-admin/install.md#first-administrator). Moderators find their daily work in the [moderator guide](moderator-guide/README.md).

## Optional universe rules

Set a server default in **Game settings** or override it in the universe editor. Reset an override to follow the server again. Existing universes start without the following additions.

| Setting | What players see |
| --- | --- |
| Player classes | A permanent choice on Overview. Collectors improve mining, energy and Crawlers. Generals improve fleet slots, speed, shipyard speed and Reaper salvage. Discoverers improve research, expedition capacity and finds. |
| Alliance classes | The founder chooses Trader for mining, Warrior for shipyard speed or Researcher for research speed. Membership determines who receives the bonus. |
| Honor and bandit standings | Battles against players can change honor. Configure the score ratio, per-battle limit and bandit threshold before opening these boards. |
| Scrap merchant | Shipyard and Defenses offer a preview before selling stationed units. The initial return rate is 35%. Storage must fit the whole return. |
| Auctioneer | Marketplace opens a metal auction every hour. Every bid costs its full amount. At the hour, the highest bidder receives one hour of 20% faster research. |
| Expedition outcomes | Set positive odds for recovered ships or black holes to introduce them. Keep the total at 100%. The exploration time bonus starts at zero. |

Disabling classes suspends their effects and keeps selections. A later change of the rules does not recalculate past production. Auction prizes already scheduled remain valid if an administrator closes bidding.

For additional newcomer protection, configure a truce in hours, a second score tier and its ratio, or an inactive-target exception in days. Zero hours, points or days leaves that extension inactive. Existing protection still applies.

## Storage notifications

Metal, crystal and deuterium have separate warnings at 90% and 100%. A direct jump to full generates only the full warning. Spending below 95% rearms the full warning. Spending below 85% rearms both. Players can change the two alerts in notification settings. The scheduler looks for due planets every 15 seconds by default, including while players are offline. Set `STORAGE_ALERT_INTERVAL_SECS` to change this interval.

## Player-site scanner protection

Open **Security / scanner protection** in server settings. Review the counts for path probes, scanner user agents, requests without browser identity, temporary blocks and denials. Counts start again whenever the player web process starts. They count requests and blocks, so a single visitor can account for several events.

Start with **Monitor only** when adding a comma-separated list of scanner identifiers. Use specific names of 5–64 characters. A matching browser string alone cannot establish that a player is automating gameplay. Check normal signups, mobile browsers and your monitoring service before enforcing a new rule.

**Sensitive file probes** checks nested paths for exposed repositories, credentials and diagnostic files. It defaults on. **Automated login and signup** is off by default. It checks common scripting and headless browser identifiers only on sign-in and signup submissions. It contributes to the scanner agent count. These checks cover the player web process. Keep gateway rate limits in place for clients connecting directly to the API.

During enforcement, path and agent matches receive HTTP 429 with a retry delay. Malformed requests receive HTTP 400 and count toward the same temporary block threshold. By default three matches from the same public address in 90 seconds trigger a ten-minute block. If the web process sees only a private proxy address, matching requests are still rejected but that address is never quarantined. Review the trusted proxy settings if repeated matches never produce a block. Changing scanner rules clears temporary blocks when the web process picks up the new settings, normally within 30 seconds.

## Weekly play hours

In **Universes**, set **Weekly play hours** in the creation wizard or edit an existing universe. Without a schedule, access stays open all week. Use the same time zone for everyone in a universe. A local zone such as Europe/Lisbon follows daylight saving changes. Choose UTC for fixed times.

Add up to 32 windows. Select the days on which each window starts. For example, set Monday to Friday from 12:00 to 14:00 and 19:00 to 23:00, then add a separate weekend window. Friday 22:00 to 02:00 ends on Saturday. Use 00:00 to 24:00 for a full day. Overlapping windows count once.

- **Access only** blocks player sign-in and gameplay between windows. Existing sessions cannot issue game orders, and bots cannot take turns. Production, orders and flights continue, so attacks can land while players cannot react.
- **Pause gameplay** counts only open time for production, construction, research, shipbuilding, flights and missiles. This is the fairer choice for players who work the same hours. An order due exactly at closing resumes at the next opening. Editing a schedule changes the remaining time on active orders and flights. Account security, billing, vacation dates, scheduled events and season dates still follow real time.

Players can check the schedule before joining. Registration follows the universe’s own admission rules. A player registering outside hours can sign in when the universe opens. Staff can still use Admin.

## Universe announcements

Open **Game → Player notices**, choose a universe and edit its public announcement. Each publication appears in **Announcements** on the player sidebar. That page also has a **Rules** tab for the current universe. Players can mark individual items or all displayed items read. Read status stays with the account across devices.

The feed keeps the latest 100 public announcements, including previous wording after an edit. Clearing the announcement retracts the entire bulletin history. Only publish information intended for every player in that universe. Active event messages are restricted to eligible recipients. Maintenance, merge and signup notices appear while configured.

## Browser notifications

In **Game settings → Notifications**, search for **Browser notifications**. Each universe inherits the global values until you set an override. You can turn browser alerts off, hide the Overview invitation, forbid previews, set a minimum priority from 1 to 5 and set a minimum interval from 0 to 3,600 seconds. Disabling the invitation still lets players opt in from Settings. Re-enabling a policy restores personal choices.

Players can use **Settings → Notifications** to grant permission on this device, send a test, change previews and sound, choose background-only delivery, and select a stricter priority or interval. Use the switches above a section to change one channel for just that section. The switches at the top affect all sections. Mandatory in-game alerts remain on. Select both the in-game and browser columns for the desired types. New accounts start with browser alerts off. The Overview invitation offers incoming attacks when no types are selected. Players who previously enabled browser alerts keep their selection.

Keep a signed-in tab open on HTTPS. Alerts use the live game connection. Closing every game tab stops delivery. Intervals apply per open page and skipped alerts remain in the inbox. Browser or operating system settings can block or silence delivery. Staff viewing a player cannot grant permission or receive their alerts.

## Queue timing

In **Settings → Gameplay**, **High-precision queue checks** (`gameplay.precise_queue_timing`) is off by default. The standard interval is 250 ms. When enabled, choose 10–250 ms (`gameplay.queue_interval_ms`, default 25 ms) for building, research and shipyard checks. Each universe can inherit or override either setting independently. A 10 ms interval targets 100 checks per second, compared with 4 at 250 ms. During active polling each full pass restarts the shorter checks. For example, 100 ms schedules two additional checks in each 250 ms window for about 12 checks per second including the full passes. Check database load before enabling it broadly. These intervals are targets, so load can delay processing. Order durations and costs are unchanged.

Set the global default or pin one universe to a value. Resetting that universe restores inheritance. Temporary events cannot change these settings.

### Queue wakeups and live updates

Each long-running scheduler keeps one dedicated PostgreSQL connection per shard for orders and another for fleet and missile changes when those jobs are enabled. The realtime gateway and bot API each keep one extra connection per shard. Bot workers share the API listener over authenticated HTTP and periodically recheck deadlines even when no signal arrives. Allow for these sessions in the database connection budget. Use direct PostgreSQL connections or session pooling for `LISTEN`.

The order worker reuses its scheduling buffers across claims. It reads deadlines against the database clock and can skip empty checks for up to one second. A committed queue change wakes it sooner. Active checks respect the timing settings above. Pending recovery work keeps regular checks running. If the listener disconnects, the worker falls back to timed checks and reconnects automatically.

Fleets and interplanetary missiles share a worker wakeup. Launches, recalls, changed arrivals and retries trigger a fresh check. The worker groups changes within a 25 ms window and reconciles idle shards at least once per second while it holds a job. If the listener disconnects, checks resume every 250 ms. Database locks and mission ordering still decide which impact resolves first. Queue precision settings apply to construction, research and shipyards only.

The realtime gateway batches wakeups for up to 50 ms and continues reading its journal on the configured timer. A notification carries no player data. The journal cursor and normal access checks still determine which changes reach each socket.

## Temporary universe rules

Open **Universes → Manage events** for the universe, choose **Player events**, open the event creation page and expand **Temporary rules**. Choose a start and either a deadline or an open-ended run, then select up to 32 settings. See [activation conditions and overall speed](shop-grants-and-events.md#activation-conditions) for player thresholds, persistent milestones and recurring UTC hours. Choose the entire universe as the audience. Targeted events can offer rewards and messages only.

For a foundry weekend, set production to 2× and construction time to 0.5×. These replace the usual values. A universe with 1.5× production will run at 2× during the event. A separate event may change fleet fuel use at the same time. Two enabled schedules cannot overlap on the same setting.

Players see the changes in the event and announcement feed. Production follows the actual active intervals even for offline players. Existing orders keep their booked prices and durations. Disabling, cancelling or reaching the end restores the latest saved settings, including edits made during the event. Re-enabling a preset resumes it for the remaining time only.

Staff need event and rule management permissions for the affected categories. Published season rules are protected. Structural settings such as map dimensions and linked moon diameter limits stay in permanent configuration.

## Rewards and seasonal dates

In **Gameplay**, choose the daily check-in amount and the extra season bonus. Players claim on **Achievements** once per UTC date. Set extra dates as a comma-separated list such as `2027-01-01,2027-02-14`. A date inside a season earns the bonus once. Check universe overrides before changing the server default.

Gift code validity applies to newly issued and replacement codes. The default is 30 days. Changing it leaves outstanding codes alone. If a code expires, the buyer can issue a replacement for the same unclaimed order. A successful claim closes that order.

## Signing in

You sign in with the account you play with. The site also asks for the code of your authenticator app. Someone who may manage staff approves your second factor once, or gives you a code from the server.

- The session ends after 15 minutes without use, and after 8 hours in any case.
- For 30 minutes after verification you can reopen Admin in the same session. Activity does not extend this window. Locking ends reuse. Sensitive changes still check for fresh verification.
- Do not pass on the address of the site, and do not bookmark it on shared machines. If somebody may know it, replace it on the page "Security".
- Everything you do is in the audit log under your name, and so is opening personal data. Write reasons that a stranger can understand; the player may get to read some of them.
- A local administrator with an active global administrator or Superadmin role can edit their own gameplay from Players. A warning identifies your account. The same action permissions, reasons, identity checks and approvals apply to changes in either direction. Role changes, sanctions and payment disputes remain separate from gameplay edits.

## Reviewing a player

**Last seen** records sign-in or recent input in the game. A visible tab reports keyboard, pointer, click or wheel activity at most once every 30 seconds. The record contains a timestamp only. An idle tab, session renewal, queue completion and an administrator viewing the account do not count as player input. Existing sessions start with their sign-in time because older request records cannot distinguish input from polling. Online status requires a valid session active within five minutes. Session usage and account inactivity policies still use their own clocks.

Check the universe and player number before taking action. The row beneath the name shows account status, staff roles and the badges the player chose to display. **Player actions** groups the controls available to you by account access, moderation and payments.

**Verifications** is available to staff who may open personal data. It shows the current email and phone verification dates, authenticator enrollment and latest passkey enrollment. These dates describe setup. They do not establish when someone last used a factor. A verified contact with no historical timestamp shows **Date unavailable**. For a manual email verification, a superadmin must confirm control of the current address independently and record the reason.

Under **Players → Colonies**, select **Edit planet** on the planet you want to change. Check its coordinates and owner. You can correct its name, type, diameter, base building fields and minimum and maximum temperatures. Give a reason the player can read. The server checks the current values before saving, so if another staff member has edited the planet, reopen it and review their changes. Relocation, resource adjustments, units and construction have separate controls and checks.

Use **Research** to correct a technology level. Choosing zero removes that research. Check the current level and the intended result before confirming. Corrections wait until the research queue is clear. A reduction can also be refused if fleets or production are active, or if the new astrophysics level would leave the player with too many colonies.

For a construction order, match the world name and coordinates before choosing a building. Queueing work uses the player's resources and queue limits. Cancelling follows the gameplay refund rules. Changing a completed building's level is a separate action.

## Pages

You see only the pages that your roles allow.

| Page | For |
| --- | --- |
| **Start** | |
| Overview | Players, orders that are late, open cases, state of the services |
| **People** | |
| Players | Find somebody by name, number or email. Holdings, sessions, history; ban, mute, warn, adjust, move a planet, look at the game as this player |
| Repairs | Fleets that are stuck and orders that failed: try again, send home, pay back |
| **Safety** | |
| Reports | What players reported: take a case and decide it. The game tells the reporter |
| Anti-cheat | Cases with evidence and history; confirm or dismiss findings |
| Appeals | Appeals against bans. Whoever banned does not decide |
| Chat log | Public chat; alliance chat only through a case |
| Approvals | Review and confirm requests from staff assistants |
| Privacy | Requests for data, corrections, restrictions and erasure; legal holds |
| Audit log | Who did what and when; export as CSV |
| **Game** | |
| Game settings | Every value of the game, with bounds, history and "Use default" |
| Universes | Create, open, maintain, close and merge |
| Achievements | Every achievement with its badge and reward; switch it on or off, change points and reward |
| Seasons | The seasons of each universe; create one or cancel it |
| Score checks | What the nightly recount of the scores found; read only |
| Bots | Create bots, pause them, choose how they play |
| **Business** | |
| Payments | Orders, refunds, differences to the providers, the seller, real or test payments |
| Shop | Items, prices, sales, codes, cosmetics and the Matrix |
| Ads | Places, campaigns, networks, consent in numbers |
| **System** | |
| Operation | What waits, what is late and what failed on every server; read only |
| Incidents | What the public status page says; report, change and end an incident |
| Statistics | Registrations, active players, who comes back, use of the game; figures about fewer than 5 people are not shown. With several database servers: one of them or all together; servers that do not answer are named |
| Email and SMS | State of both channels, and what may be sent |
| Assistants | The MCP servers, their rules, and tokens of staff |
| Cheating rules | Thresholds and actions of the rules; trial mode |
| Servers | Databases, their health, moving a universe, applying new steps |
| Staff and roles | Who holds which role, for which universes and until when; own roles |
| Retention | How long records stay, and the approval of their deletion |
| Undelivered messages | Emails and SMS that were given up: send again |
| Security | Address of the site, allowed networks, your second factor |

## Roles

The built-in roles are protected. [The table](../specification/spec-accounts-admin.md#3-roles) says what each may do. They cannot be changed, only copied. Give the smallest role that is enough, with an end date for guests, and limited to the universes somebody looks after.

Keep at least **two Superadmins** so another person can review grants. The sole-admin exception applies only to eligible requests. The last Superadmin cannot be removed or erased.

## Player support and moderation

**Open a review from the game.** Keep an authenticated admin tab open in the same browser with the same account and universe. Use the player or public chat review shortcut in the game to open the matching view directly. If the admin tab has edits or an open dialog, select Open there when ready. Choose hidden, normal or highlighted shortcuts in Settings. Each review still requires the relevant permission.

**Recover access.** In Players, open the personal details of a verified primary account. A local Superadmin can request a password reset email or require a password change at the next login. Both queue a link for delivery to the verified address. The email worker must be configured. Wait five minutes between requests. Clearing the requirement leaves existing reset requests intact. Requiring a change leaves current sessions open. Staff never receive a copy of the reset link.

**Review a content report.** The Reports queue distinguishes a username, a bio, an entire player profile, an alliance name or tag, an alliance description and a planet or moon name. The game records the public text when the report arrives. Compare it with the current profile before acting. Reports about a chat line, private message or circular continue to use their own evidence rules.

**Moderate a public room.** In Chat log, select the universe and the global, trade or help room. Adjust the minimum interval between messages or clear messages through the last message you reviewed. Clearing hides the messages from players and preserves staff evidence. New arrivals stay visible. A player mute can cover one room or all channels.

**Player notices.** Open **Game → Player notices** and choose a universe. Select everyone in that universe or up to 100 eligible accounts. Publish to the announcement feed alone, pin a dismissible bar below the resources, or keep it pinned until staff withdraw it. Marking a notice as read leaves the bar in place. Dismissing a bar affects only that account. Withdraw old notices before reaching the limit of 20 active publications. These messages stay off the public signup page.

**Leaderboard visibility.** Staff with universe management permission can open a player in Players and choose Hide from leaderboard or Show on leaderboard. The change requires confirmation and a reason. Hiding removes that account from ordinary player rankings and universe position totals. Season standings omit the name while preserving scores, prize eligibility and placement. Alliance totals still include the account. Restoring visibility respects the normal rules for that universe, including the bot setting.

**Universe launches.** Set a public description and future opening time under Universes. Online worlds appear automatically on the intro page and in player announcements. Preregistration controls whether visitors can reserve a place. Rescheduling creates a fresh unread notice. Launching or removing the date retires it. The intro page refreshes each minute while visible and idle.

**Bot permissions.** Limit a single bot in Players or select several in Bots. Each permission limits the selected personality. Attackers and balanced bots scout public targets with probes and require their own report from the last 30 minutes revealing both ships and defenses. They weigh fuel, cargo and risk before launching. Defense includes evacuation. Trade, recycling, colonization and expeditions can each be disabled.

Alliance management, joining and shopping start off. Bots can accept invitations, apply to visibly bot-led recruiting alliances and manage applications as founders. Shopping requires a positive daily budget and allows one officer, booster or eligible common avatar or badge with unlimited stock per rolling 24 hours, funded by expedition finds after debits. Purchase restrictions still apply. Bots cannot make payments or send gifts.

Badge and avatar permissions start enabled. Existing explicit opt-outs are preserved. The achievement worker checks existing progress and restores missing earned badges without repeating payouts. Turn on daily claims separately for daily rewards and Follow the Signal. Shopping is independent and remains off until configured.

**Defend and evacuate.** A visible attack on a bot’s planet can wake it outside its regular hours. An extra turn becomes eligible 35–109 seconds after departure, provided the attack is still incoming and the bot has not already acted. The bot can try to evacuate ships or improve local defences. Fleet slots, fuel, travel times and the bot’s allowed missions still apply. The alert does not reveal the attacker’s fleet strength.

**Daily rewards and profiles.** In Bots, enable daily check-ins, earned badges or avatars separately on one bot or a selection. All three are off initially. Daily check-ins follow the universe amount and bonus calendar. The achievement option awards ordinary gameplay milestones from the bot’s own statistics, including earlier progress. Bots collect the configured rewards automatically and can show their three most recent public badges. They keep earned achievements after you pause or disable the option. Season prizes and paid milestones remain excluded. Avatars come from the bot’s inventory. Staff can grant an eligible unlimited avatar using the regular reviewed grant process. These options never authorize real-money payments.

**Trading styles.** Enable trading and choose Trader for frequent offers. Traders compare each colony's reserves, storage, production and next upgrade. Miners favor crystal, defensive bots favor metal, and expedition and attack fleets favor fuel. New trades require ships and a fleet slot. A bot can combine cargo ships from one colony. Incoming attacks suspend trading there.

**Market prices.** Bots compare all six resource pairs against the 3 metal to 2 crystal to 1 deuterium reference. They weigh competing offers, supply and reverse demand in their universe. They compare the last 24 hours of accepted prices with the preceding 24 hours. Each window needs at least three distinct buyers and three distinct sellers. The sample covers up to 2,048 listings per window. Each bot also reviews up to 256 of its own listings for sales, expiries and cancellations in the past seven days. Unsold stock encourages smaller lots and lower margins.

**Costs and limits.** Before accepting, bots calculate fuel for their payment fleet. A new seller estimates fuel from the median visible route, using the farthest route when there are no other offers. The server still reserves fuel for the longest route. Asking prices cover the estimated fuel and fee and stay within the universe price limit and a 25% premium cap. A bot skips a sale if these limits leave no viable price.

**Repricing.** A bot can change its asking price after 30 minutes if the change is at least 1% and more than five minutes remain. Repricing keeps the goods, ships and fuel in escrow and preserves the original expiry. The old listing ID becomes invalid so a buyer must review the new price before accepting. Turn history records both amounts.

**Configure bots.** Open a bot from Players to use its roster controls, edit its username or rename its colonies. Selecting a schedule preset rolls new hours. The dice button rolls hours independently. In Game settings, turn on Show bots on the leaderboard to count bots in ordinary standings. Universes inherit the server setting until you override it. The default is off. Season prizes and achievement rarity still exclude bots.

## How to

**Find a player.** Open Players and type part of a username, paste an @name or enter an exact ID such as #123. Select a universe to narrow the results. Under More filters, choose a player or bot, account state and, with the right permissions, inactivity or an exact email address. Check the universe and ID before selecting accounts for a bulk action. Changing filters clears the selection.

**Ban somebody.** Players, open the player, "Ban", with a time and a reason the player will read. All windows close within seconds; the planets are protected and stand still. The player can appeal once. "Lift ban" also needs a reason.

**Look at the game as a player.** For questions of support. You can change nothing, messages and payments are hidden, it ends after 15 minutes, and the player is told.

**Maintenance.** Universes, choose one, write the notice in English at least, start. Nothing is lost: what became due follows when you end it.

**Change a value.** In Game settings, choose Global defaults or a universe. An inherited value follows changes to the global default on that database server. Set an override to keep a value fixed, even if it matches the current default. Reset an override to resume inheritance. Changes affect new orders and flights. Production changes apply from the time of the change, including while players are offline.

**Set up navigation and quick start.** In Game settings, choose Global defaults or a universe and open **Navigation and quick start**. Each switch inherits independently until you override it. Reset a universe override to follow the global value again.

- **Enable the quick start guide** (`navigation.quick_start_enabled`) lets players start or replay the tour from Settings. Turning it off also disables automatic offers.
- **Offer the guide on first login** (`navigation.quick_start_automatic`) lets new players take or skip the tour. Both switches default to on. Existing players can replay the guide without receiving an automatic prompt. To offer the tour only on demand, leave the guide enabled and turn off this second switch.
- **Allow keyboard navigation** lets players opt in to shortcuts in Settings. Shortcuts start off for each player. Edit **Default shortcut keys** to choose the bindings for players who follow the defaults. Leave a key unassigned to remove a shortcut.
- **Allow collapsible desktop sidebar** (`navigation.sidebar_enabled`) defaults to on. Players start with a fixed sidebar and can choose manual or automatic collapse in Settings. In **Settings → Appearance → Sidebar items**, players can hide links, reorder them within each section, or restore defaults. Settings stays accessible. The full mobile menu follows these choices. Turning the option off hides the controls, restores the standard menu and fixes the sidebar in place. Turning it back on restores each player's choice. Each universe inherits the global policy until you override it.

**Configure alliance combat.** In Game settings, choose Global defaults or a universe and open Alliance Combat System (ACS). Staff need the combat settings permission. Turning off ACS blocks new groups, invitations, joins, defensive missions and depot extensions. Fleets already launched continue and can be recalled. Separate switches control joint attacks, allied defense and participation by pact partners.

| ACS limit | Default | Allowed range |
|---|---:|---:|
| Players per new attack group, including the leader | 5 | 2–16 |
| Invitations per group | 32 | 1–32 |
| Delay a joining fleet can add, as a share of remaining flight time | 30% | 0–100% |
| Defending fleets at one planet, including those on the way | 15 | 1–15 |
| Stay including depot extensions, in seconds | 172,800 | 60–172,800 |
| Deuterium supplied per depot level per hour | 10,000 | 0–1,000,000,000 |

Set depot supply to zero to disable extensions. Use **Use global value** to remove a universe override.

**Vacation availability.** Vacation mode starts enabled. Turn it off globally or override it in a universe. The published rules show the effective choice. Disabling it cancels pending starts, including those waiting for attacks. Players already away retain protection and can return under the usual rules.

**Delay vacation during attacks.** In Game settings, open Vacation mode globally or for a universe. The incoming attack window defaults to 60 minutes. Set it to zero to disable the delay. The maximum wait defaults to 360 minutes. Both immediate and scheduled starts wait until there are no imminent attacks or the original deadline arrives. Further attacks cannot extend the deadline. The player's own fleets and the minimum vacation length still apply.

**Control building demolition.** Under Game settings, choose Global defaults or a universe, then open Buildings. Building demolition (`buildings.demolition_enabled`) starts on. A demolition occupies the construction queue on a planet or moon and removes one level when the timer ends. Players pay no resources and recover none of the original construction cost. Choose “Use global value” to remove a universe override or “Use default” to turn the global setting back on.

Switching demolition off blocks new orders immediately. If it is still off when an existing order finishes, the order fails and the building keeps its level. In Repairs, “Building demolition” identifies these orders. The number beside a failed order is the intended remaining level. Zero means the player wanted to remove the last level. There is no refund action for a demolition.

**Check the session timer.** The bottom bar shows the time remaining before the earlier of the idle timeout and the fixed session limit. Other admin tabs can send updates over a live connection. If an editor is open, finish the edit before refreshing the view.

**Review your own request.** On a single database server, a sole administrator with no other approver can confirm their own assistant requests and pending grants. Open the request, review its effects and confirm your identity when asked. The decision is logged. A second administrator or approver ends this exception. Player erasure still requires independent approval.

**Merge two universes.** Announce it, put both into maintenance, and read the dry run, which lists every planet that moves and every name that changes. It cannot be undone once it has begun to switch. Two universes on different database servers cannot merge: the page says so and offers to move one first.

**Move a universe to another server.** Servers, "Move a universe". The check comes first and names everything that is in the way; while there is something, nothing starts and no player notices anything. You can cancel until the universe is being handed over. After that the page says that it is too late.

**Several servers.** The lists show the players, cases and requests of all of them. If one does not answer, the page names it, because its entries are missing. Your rights count for the universes they were given for, wherever those are; you need no account there.

**Answer a privacy request.** Privacy. Each request has a date under "Answer by"; begin with those marked "Overdue", then the nearest date. Erasure needs a second person. A legal hold stops erasure and deletion, needs a reason, and should end some day.

**Name new bots.** Open Bots, choose the universe and set the batch size. Each row pairs a username with the bot’s home planet. Enter the names you want, use the dice to try suggestions or leave individual fields empty for the server to choose. The server keeps an exact username as entered and adds the visible [BOT] label only when enabled. Usernames must be unique, with 3 to 32 ASCII letters, numbers, underscores or hyphens. Staff titles are reserved.

**Rename a bot or colony.** Open the bot’s settings. Match each world by its coordinates. Edit a single name or generate suggestions for several, then review the changes before saving. Planet names can contain up to 32 characters. Other colonies keep their names unless you change them.

**View a bot’s game.** A Superadmin or Super Game Master with the right to view players in that universe can open the view from an active or paused bot’s row. Give a reason and confirm your identity. The audited view is read-only and expires after 15 minutes. To see the actions a bot chose and why, open its turn history.

**Approve the removal of bots.** Privacy, "Removal of bots", at the end of the page. With several database servers, choose one first; each has a list of its own. Read the list, then approve all of it with one reason; one person is enough. What arrived after you opened the page is not included, and what could not be approved is named with the cause.

**Tell players about an incident.** Incidents, "Report an incident". Title and description are public and appear in your words, so write them in a language most players read, without names and without anything about the servers. You see a preview before you confirm. Set the state to "Resolved" when it is over; it stays on the status page for 30 days.

**End the access of a player's assistants.** On the page of the player, "Assistants", with a reason, for example after a lost device. The player can allow them again. Needs the right to manage security.

**Allow the deletion of old records.** Retention shows how many there are of each kind. Nothing is deleted before somebody approves it, and that approval is for every following day as well. Set the time for payment records only after advice.

**Require two-factor authentication for purchases.** In global game settings, open Economy and enable "Require two-factor authentication (2FA) for purchases" (`auth.require_2fa_for_purchases`). It is off by default. Changing it also requires permission to manage security. Players must have verified their current second factor in the session they use to start or resume checkout, spend Dark Matter, send or accept gifts, activate premium effects or equip paid cosmetics. The rule applies even with a full discount. Players can still browse, decline gifts, remove cosmetics and check or cancel orders. Existing effects continue and payments already made still settle.

**Check a paid gift.** Open the order under Payments. The buyer paid for the pack. For a direct gift, the recipient gets the Dark Matter when the payment settles. A code gift shows zero credited until another player redeems it. The details then show the recipient, redemption time and current credit. Staff with permission to read players can see names alongside account numbers.

**Set the redemption deadline.** Edit “Gift code validity (days)” in global or universe gameplay settings. New codes last 30 days by default, configurable from 1 to 3,650 days. Each replacement uses the current setting. Changing it leaves earlier deadlines intact, including older codes issued without a deadline. An expired code cannot be redeemed, but the buyer can replace it.

Only the buyer can generate a replacement code for a fully paid, unclaimed pack. Generating one invalidates the previous code. Staff cannot read codes or redirect gifts. Never ask a player to send a code in a ticket.

**Refund a purchase.** Open the order under Payments and choose "Refund". The provider returns the money to the payer. The corresponding Dark Matter comes out of the account that received it, including a gift recipient. If it was spent, that account owes it. A refund invalidates an unclaimed code. Change a balance by hand only when the payment page shows no order for it.

**Give Dark Matter.** On the page of the player, with a reason. What goes above your limit for 24 hours waits for approval under Payments, "Dark Matter from staff". A superadmin sets the limit under Security. Only Superadmins can give to themselves. Grants to other household members are blocked.

**Give an achievement, badge or reward.** On the page of the player, "Achievement or reward", with a reason. Finance and superadmin can. The rules are those for Dark Matter; besides, some accounts cannot receive gifts at the moment, for example banned ones. Only staff who may read about privacy requests are told the cause. A correction or refund of Dark Matter stays possible.

**Change an achievement.** Achievements, "Change". It counts for everybody who earns it from then on. More Dark Matter as a reward requires approval by someone who may both manage achievements and give Dark Matter.

**Create a season.** Seasons, choose the universe, "New season". It cannot be changed afterwards, only cancelled; then nobody gets a reward. The rewards of all places together count towards your limit for 24 hours; above it the season waits like an achievement does. Whoever created it gets no reward from it.

**Look at a score check.** Score checks. Every night the scores are counted again from what players own. A difference is a fault in the game: nothing is corrected, so report it.

**Change a price in real money.** Only finance and superadmin can. Whoever set a price cannot buy for it, and neither can their household.

**Try a cheating rule.** Put it on trial, wait some days, and read what it would have done. Rules about gifts, trades and arranged battles can never ban by themselves.

## Scheduled rules and expeditions

In Game settings, choose Gameplay and open **Multiplier schedule**. You can set a server default or edit a universe separately. A local empty schedule disables the global steps. Reset the override to inherit them again. Published seasons retain the schedule they started with.

Each multiplier follows one measure. Choose whole days since launch or an individual player’s economy, military, research or total points. The highest threshold reached sets the absolute multiplier. Below the first threshold the normal rule applies. A player who loses points can move back to an earlier tier. A temporary event takes priority for the keys it changes. Already paid orders keep their quotes.

For example, set production to 3× on day zero, 2× on day seven and 1× on day fourteen. For faster research early on, set research time to 0.5× at zero research points and 1× at 5,000. The editor supports up to 64 steps across production, individual resources, construction time and cost, and research time and cost.

When scheduling a player event, set its announcement time before the start to publish an advance notice. The event opens for claims and rule changes at its start. Leave the announcement time empty to keep the existing overview preview and publish the feed item only at launch.

In Ships, edit **Expedition Outcomes**. Whole percentages must total 100. Set a chance to zero to disable it. Resource limits apply after the Pathfinder bonus and free cargo space can reduce the haul further. Pirate and alien strength settings control fleet size separately from encounter odds. The planner and public rules show the effective universe settings.
