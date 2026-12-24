# Privacy

You decide what happens with the data of your players, so the law asks you, not the authors of the game. This chapter says what the game does for it and what stays with you. It is no legal advice.

## Your part

| Duty | Where |
| --- | --- |
| Write a privacy policy and terms, with legal advice | `PRIVACY_POLICY_URL`, `TERMS_URL`, and their versions `PRIVACY_POLICY_VERSION`, `TERMS_VERSION` |
| Decide the minimum age | `MINIMUM_AGE` |
| Name the companies that get data: mail, SMS, payments, sign-in, check against programs, ads, assistants, language model | Your policy. Each one is off until you [switch it on](providers.md) |
| Answer requests in time | Admin site, "Privacy" |
| Approve the deletion of old records | Admin site, "Retention" |
| Keep the server, `.env` and the backups to yourself | [Secret files](keys.md#secret-files), [Backups](backups.md) |

The page "Privacy" of a player lists which data is kept, why, and for how long. It is made from the program's own inventory, so it is right without your help.

## Requests of players

Players ask on the page "Privacy" of the game; staff answer on the page "Privacy" of the admin site.

| Request | What happens |
| --- | --- |
| A copy of the data | Encrypted, 7 days to fetch, through a link that is valid for 15 minutes |
| Correction | Staff decide, with a reason |
| Restriction | The account can sign in for privacy only, until it is lifted |
| Erasure | Waits 14 days, in which the player can withdraw it. Then **two different people** approve it |

Every request has a date in the column "Answer by", and a late one is marked "Overdue" and raises the alert PrivacyRequestsOverdue. The time limit is fixed when the request is made; staff set it, one month unless changed and three at most. Ask your adviser which one is right for you.

A **legal hold** stops erasure and deletion for one account. It needs a reason and a date for looking at it again.

Nobody can decide about their own account.

## How long records stay

Records are deleted after six months, but only once staff have looked at the counts on the page "Retention" and approved it. That approval is for every following day as well. Records of payments have no time set: until staff enter one, after advice, they are never deleted.

Backups go by `BACKUP_KEEP_DAYS` (30). Erased people are in them for that long, and the privacy page says so. After a [restore](backups.md#restoring) they are erased again.

## Exports and their keys

The privacy worker makes exports, erasures and the daily deletion. An export is never stored in plain text: it is encrypted with AES-256-GCM, a random nonce of 96 bits and the authenticated envelope version `v1`.

`PRIVACY_EXPORT_KEYRING_JSON` holds the keys, for example `{"v1:2026-06":"<old key>","v1:2026-07":"<active key>"}`, and `PRIVACY_EXPORT_ACTIVE_KEY_ID` names the one in use. A missing or malformed value stops the work instead of going on without encryption. The API gateway needs the same values, for encrypted requests to correct something; Compose gives them to both. [How to replace a key](keys.md#replacing).

`AUTH_SESSION_DIGEST_KEY` and `PRIVACY_REQUEST_IP_PEPPER` have at least 32 random bytes each. Never use either as an export key or a key for messages.

**A second privacy worker** needs a `PRIVACY_WORKER_ID` of its own. Jobs are claimed with a lease in the database, so another worker takes over after a crash; two with the same id weaken that. Keep `PRIVACY_WORKER_CLAIM_TIMEOUT_SECS` and `PRIVACY_WORKER_JOB_TIMEOUT_SECS` below `PRIVACY_WORKER_LEASE_SECS`, so that a job that takes too long can be noted for another try before its lease ends.

Port 3010 serves, inside the network only, `/health` (the process runs) and `/ready` (the schema is right and the database answers).
