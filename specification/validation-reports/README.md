# Historical validation reports

These reports are kept as a record. **Do not use them as evidence that something works.** An audit of the project in December 2026 found:

- The cutover validation script did not check exit codes. It wrote PASS even when a step failed.
- The "1M action benchmark" describes itself as a simple loop inside the workspace, not as game actions. The program in the repository no longer contains such a loop or a checksum, so the result cannot be reproduced.
- The database adapter tests reported success when Docker was missing, without testing anything. The adapters they describe never ran the game.
- The rollout report checked names in files, not running services.

Current evidence comes from tests against a real PostgreSQL, as described in [test-scenarios.md](../test-scenarios.md).
