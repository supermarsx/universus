# Reporting a security issue

[Send a private vulnerability report](https://github.com/supermarsx/universus/security/advisories/new) to the Universus maintainers. Use this channel for suspected vulnerabilities in the game, administration tools, infrastructure templates, releases or dependencies. Keep reports, samples and details of unfixed issues out of public issues, discussions and pull requests.

For account recovery, a disputed payment or suspected cheating on a particular server, contact that server's operator privately. The repository maintainers may have no access to the server.

## What to include

- The affected component, commit or release and deployment mode. For a browser issue, include the browser version.
- What you expected, what happened and who could be affected.
- Minimal steps from a disposable local installation you control. Use synthetic players and a test payment provider.
- A redacted error message or screenshot if it helps. Replace private addresses and the entire admin URL with placeholders.

Never send credentials, session cookies, backup keys, authentication links, challenge responses, player records or full configuration dumps. If a secret was exposed, revoke or rotate it immediately and notify its owner privately. Deleting a post alone does not invalidate a secret.

## Scope and handling

Test only systems and data you have explicit permission to use. Stop if you encounter someone else's data. Do not retain it, disrupt service or test against public games.

The current `main` branch is the target for fixes. Older revisions have no guaranteed backport schedule. Maintainers should acknowledge the report privately, assess affected versions, coordinate a fix and regression test, and agree on disclosure timing with the reporter. Publish mitigations and upgrade instructions without player data. Ask before crediting a reporter by name.
