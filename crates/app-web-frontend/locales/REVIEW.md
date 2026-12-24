# What still has to be reviewed by people

For reviewers and for the operator. Nothing of this is shown on the pages.

All translations were written by AI translators from the en-US source with `GLOSSARY.md` as their rule and were read a
second time in samples, and in full where money and privacy are concerned. That does not replace a native speaker or a
lawyer. Until somebody signs a cell below, treat the language as awaiting review.

## 1. Native speakers

Write name and date into the cell when an area is reviewed. A later change of a text opens its area again.

| Area (file) | pt-PT | es-ES | fr-FR | de-DE | it-IT |
|---|---|---|---|---|---|
| shell, public, errors | awaiting | awaiting | awaiting | awaiting | awaiting |
| gameplay | awaiting | awaiting | awaiting | awaiting | awaiting |
| social (messages, chat, alliance, market, notices) | awaiting | awaiting | awaiting | awaiting | awaiting |
| commerce (shop, orders, payments) | awaiting | awaiting | awaiting | awaiting | awaiting |
| account (login, two-step login, privacy) | awaiting | awaiting | awaiting | awaiting | awaiting |
| ads, assistant (consent) | awaiting | awaiting | awaiting | awaiting | awaiting |
| refusals | awaiting | awaiting | awaiting | awaiting | awaiting |
| mail (emails and SMS) | awaiting | awaiting | awaiting | awaiting | awaiting |
| help pages and player guide (`help.json`, `../../game-guide/text`) | awaiting | awaiting | awaiting | awaiting | awaiting |
| admin site (`../../app-admin-web/locales`) | awaiting | awaiting | awaiting | awaiting | awaiting |

How to review: read the pages in the running game, not the files. Look for the names of ships, buildings and
technologies first (`GLOSSARY.md`), then for texts that sound translated. Placeholders in braces must stay.

## 2. Drafts that a lawyer has to check, in every language including en-US

| Texts | Keys |
|---|---|
| Terms of use and privacy policy: only a list of topics so far, the pages say that they are drafts | `public.draft.*`, `public.terms.*` |
| Registration: acceptance of the terms, age | `public.terms.accept`, `public.terms.age` |
| Purchase: terms of sale, immediate delivery and loss of the right to withdraw, age, the button that orders | `commerce.checkout.*`, `commerce.buy.*` |
| Refunds and disputes | `commerce.order_about.*`, `mail.*` about purchases |
| Consent to ads of other companies | `ads.consent.*`, `ads.why` |
| Consent to statistics and to offers | `account.privacy.analytics*`, `account.privacy.marketing*` |
| Rights to access, correction, restriction and erasure, and what is kept | the other `account.privacy.*`, `refusals.privacy_*` |
| Access for assistants and apps (MCP): data leaves the game, acting in the player's name | `assistant.*` |
| Moderation: bans and appeals | `public.appeal.*`, `shell.error.account_banned*` |
| Unsubscribing from emails and SMS | `mail.*` with `STOP` or an unsubscribe link |
| Admin site: retention, legal holds, consent versions | `configuration.retention.*`, `configuration.holds.*`, `configuration.ads.consent*`, `configuration.mcp.draft*` |

The order button and the declaration on the right to withdraw follow the usual wording of each country ("Zahlungspflichtig
bestellen", "Commander avec obligation de paiement"). They say a little more than the English source on purpose.

## 3. Decisions a reviewer may want to change

- The largest ship is called "Battle station" (`gameplay.unit.deathstar`), because the older name belongs to a film.
- French says "vous", the other languages say "tu", "tú" and "du".
