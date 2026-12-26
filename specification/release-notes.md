# Universus release candidate, December 2026

This build is under verification. The final release gate is open.

## Changes for players and staff

- Individual universes can announce a launch, accept advance registrations, require invitations, and send new accounts for staff approval. Existing players keep access. Registration controls are separate from the launch date.
- Staff can set minimum account ages for trading, chat and attacks. Existing universes start with no delay. Inactivity review starts off and never deletes accounts.
- The 104 new career milestones use existing player statistics. Qualifying players can earn previously reached ranks. Odd ranks give profile badges. Even ranks temporarily improve construction, research or shipyard speed. No new milestone mints currency.
- Staff can plan bot activity before confirming a batch. Adding a group still requires a reason. No bots are added by the upgrade.

## Checks still requiring people

- Native speakers should review the six languages, including signup decisions, approval messages, role names and legal text.
- For each enabled payment gateway, the operator must separately authorize and verify a live payment, callback, ledger entry and refund before opening paid sales. No live payment is part of this verification.
- Have the operator and legal reviewer confirm the legal identity, contact and registry details, terms, privacy, cookie classifications and consent defaults, analytics, data retention and export, withdrawal and refund rights, complaints links and notices for minors in each market. Publishing configuration fields does not establish compliance.
- A human screen-reader, keyboard and colour-vision review of the principal journeys has no recorded acceptance. Follow the [accessibility checklist](spec-i18n-a11y.md#developer-and-release-checklist) and record results against the build.
- Record the two consecutive clean two-shard journeys with service restarts and the million-action load run with accounting reconciliation before marking this candidate qualified. See the [traceability index](requirement-tests.md) for all remaining gaps.
