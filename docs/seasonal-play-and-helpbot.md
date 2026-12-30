# Seasonal play and HelpBot

## Choose a universe

Open **Lobby** in the game navigation or the top bar. On smaller screens the shortcut is in the account menu. Search by universe or linked player name, filter for permanent or seasonal play, then open **Universe rules** on a card to check its speed, schedule and settings.

On a single-shard installation, eligible verified accounts can **Join universe** or **Pre-register**. Choose a player name, enter an invitation if needed and confirm the current terms and age requirement. Registration limits and approval still apply. Pre-registration reserves a place until launch. **Achievements → Seasons** also lists seasonal universes.

Each universe has its own home planet, starting resources and progress. Your account can have one linked player per universe, all using the same login. Choose **Play as** to switch this browser, then **Return home** on the home account card to switch back. When you have more than one character, use **Open on login** to choose a universe or select **Lobby** to decide each time. If your preferred universe is unavailable the lobby stays open.

A paid season pass uses the seasonal balance only. A server policy that requires a separately enrolled purchase factor can prevent a linked player from buying a pass. Use free admission when this policy is active.

**Season prize transfers** in **Game settings** starts off. A global default applies until the source universe overrides it. This option allows one transfer of an eligible awarded prize between verified players in different universes on the same shard. It does not open inventory or balance transfers. Prepare the destination from the receiving account, then enter the winning account in the same browser and confirm within ten minutes. A change to the source universe settings invalidates a prepared transfer.

## Connect a guide lookup provider

HelpBot starts disabled. Configure the API gateway with one of these provider settings.

* Set `HELPBOT_LLM_PROVIDER=generic` for a chat completions endpoint. Set `HELPBOT_LLM_MODEL` and `HELPBOT_LLM_ENDPOINT` to the model identifier and full POST URL. The endpoint must support JSON object responses.
* Set `HELPBOT_LLM_PROVIDER=anthropic` for the built-in Messages adapter.
* Use `HELPBOT_LLM_API_KEY` or `HELPBOT_LLM_API_KEY_FILE`. A file must be mounted read-only and readable inside the gateway container. Keep credentials outside version control.
* The timeout defaults to 15 seconds. Only set `HELPBOT_LLM_ALLOW_PRIVATE=true` for a trusted private endpoint. Keep the provider off until you have reviewed its handling of player questions.

Recreate the API gateway after changing its environment. In **Game settings**, choose global defaults or one universe, search for **HelpBot** and enable it. Changes here apply to the next request. Turn off the switch to stop new questions. An unavailable or unconfigured provider leaves normal chat available.

In **Help**, use the **@HelpBot** button or type `@helpbot How do I upgrade my laboratory?`. The question and up to 16 candidate passages from the translated player guide go to the configured model. It can select one passage or abstain. The server returns the original text with a chapter link. The game sends no chat history, player identity or administrative material. A player can still type private information, so remind players to keep questions about game rules. Answers and questions stay out of public chat history.

The default limit is six questions per player per rolling hour, with 350 characters per question. Admins can choose 1–60 and 50–800 respectively. A minimum ten-second pause applies, or the channel’s longer pause. An admitted request counts even if the provider times out or has no answer. The game retains at most 60 admission timestamps per account for this limit. Old timestamps are discarded on the next admission.

## Universe overrides

Choose a universe in **Game settings** and use **Use global value** to restore inheritance. An explicit local value stays pinned when the global value changes. The marketplace locks fees and durations when each listing is created. Alliance costs, member caps and daily treasury limits apply to subsequent actions. Chat filtering, chat appearance defaults, bot participation and bot raid limits also follow the selected universe. The global bot switch can stop all universes. Shared identity and server security, legal documents, account inactivity, service rate limits and map geometry remain server-wide.
