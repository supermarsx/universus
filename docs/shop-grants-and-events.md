# Shop gifts and timed events

## Give one shop item

Open the recipient in Admin → Players and select **Gift a shop item**. Check their account number, universe, item, normal duration and any destination planet. Record the support ticket or reason. Officers, boosters, resource packs and paid cosmetics use the active catalogue. A resource pack requires one of the player's planets.

The requester needs refund permission and a recent staff sign-in. The picker also uses payment or shop catalogue read access. An operator with approval rights reviews the request under Payments. The usual sole-admin exception still needs a separate approval. Requests expire after seven days. The requester and reviewer cannot benefit themselves or members of their households.

A pending request reserves no stock and changes no player balance. Approval rechecks the grant against the catalogue and the recipient's eligibility. If the item changed, decline the old request and create another. Staff gifts cannot be refunded as purchases. The grant log records the catalogue value in Dark Matter for review. The recipient pays nothing and gets a notification.

Only one staff gift of a particular item per player is allowed in 24 hours, across staff members. Resource packs share the ordinary purchase cooldown. Universe restrictions, Matrix prerequisites, effect limits and remaining stock still apply.

## Limit an avatar edition

Edit the avatar under the shop's cosmetics. Leave the cap empty for unlimited availability. A cap applies across the universes in that database. Separate databases count independently. Check the issued count before setting the cap. A purchase, award or approved gift consumes a copy. Removing ownership does not restore stock.

## Schedule and pause an event

In Admin → Seasons → Player events, select the universe and open the event creation page. Use the date and time pickers to schedule the start in UTC. Choose a duration, set a specific end date and time, or leave the event open until staff pause or cancel it. A fixed window can last up to 30 days. Choose the audience and optional reward. Clear **Enable on schedule** to save an inactive event. Activate it when ready. Reward approvals apply when enabling an event. The schedule continues while disabled. Re-enabling preserves the original end and every previous claim. Cancellation is permanent. Use a new event for another run.

### Selected players

Staff with access to player search can mix IDs and mentions in the audience field. For example, enter `42, @Nova, #73`. Type `@` and at least two characters to see suggestions from the selected universe. Choose with the arrow keys and Enter, or click a suggestion. You can also paste complete mentions.

Review resolves exact usernames and shows their IDs. If a name is missing or ambiguous, enter the numeric ID instead. A player can appear only once, including when a mention and an ID refer to the same person. Confirmation and approval use the IDs you reviewed. Without player search permission, use numeric IDs.

### Activation conditions

Leave conditions empty to run continuously within the event window. Add up to eight conditions and choose whether **all** or **any** must match. The start and end always apply.

For example, to double production on busy evenings, set the overall multiplier to 2× and enable only production. Choose **all** and add two conditions.

1. Population of at least 100.
2. UTC hour from 18 to 21.

This runs from 18:00 to 22:00 UTC while the population is at least 100. To cover midnight, use **any** with two UTC hour conditions, such as a minimum of 22 and a maximum of 5 on separate rows.

Each score condition counts its own matching players. Ten players meeting a research threshold and ten meeting a military threshold can be different groups. The option to stay active once reached applies to the combined result. Leave it off for recurring hours.

- **Population** counts human accounts in this universe, excluding deleted accounts and bots.
- **Points** counts players whose total, economy, research or military score is within the selected range. A player with no recorded score counts as zero. For example, set research to a minimum of 5,000 and the required players to 20.
- **First milestone** uses one required player and the option to stay active once reached. The event stays unlocked if the score falls later, even after a pause. This activates the event for its configured audience. It does not award a prize exclusively to the first player.
- **UTC hour** uses inclusive hours. A range of 18 to 21 runs from 18:00 until 22:00 UTC each day. Leave the milestone option off for recurring windows.

The scheduler checks enabled events every 10 seconds by default, using the latest stored scores. A threshold crossed and reversed between checks can be missed. If the scheduler stops, the last sampled condition persists until the next check or the scheduled end. A preview may appear before the start. Players can only claim a reward while the event is active and only once across all activations.

### Overall speed

In gameplay settings, choose the server default or select a universe to override it. Overall speed defaults to 1× and accepts 0.1× to 100× with up to three decimal places. Production, construction, research and fleet speed each have an independent switch, enabled by default.

For example, at 2× overall speed a 1.5× production setting yields 3× production. A 60-minute research order takes 30 minutes. Turn off fleet scaling to keep flight speed unchanged. Existing speed limits still apply. Costs are unchanged.

An event can override the factor or any switch for the whole universe. The event replaces each selected setting after scheduled changes. It never multiplies two overall factors together. Pausing or ending it restores the underlying settings. Enabled events reserve their selected keys for the full window, including time spent waiting for a condition. Pause an open-ended event before scheduling another override for the same key.

## Player controls

In Messages → Muted players, change who may send new private messages and replies. Select **Nobody** to keep game notifications without player DMs. Muting a player changes future contact and chat visibility. It does not erase existing correspondence.

A shop shortfall uses the validated price. The suggested pack opens the ordinary checkout. Payment and the item purchase each need confirmation. In the same tab, use the return link after credit arrives and reapply any promo code. No item or discount is reserved during checkout.
