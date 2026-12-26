# Universus verification on 26 December 2026

## Load and conservation

**The million-request trial did not pass reconciliation.** It is diagnostic evidence for OPS-014 and REL-004. Do not treat it as acceptance or as a production capacity estimate.

The runner used the public game protocol against two local API gateways, a realtime gateway and two scheduler workers. PostgreSQL 16.16 ran in Docker on a 4 GiB memory filesystem with fsync off, 128 MiB shared buffers and 100 connections. The Windows host had two Xeon Gold 6138 processors and about 288 GiB of RAM. The load process saw 40 logical processors. Independent builds and browser journeys also used the host. The game used 5× speed, a fleet speed multiplier of 100, raised request limits and disabled new player protection.

The local development binaries were built while changes were in progress. Their hashes identify the tested executables more precisely than the later production revision. The test did not contact production accounts or payment services.

| Component | SHA-256 |
| --- | --- |
| API gateway | `ce64ac02b8e6e531e307732ee8ab53880e7455e655688c2ae5d6c0c6b346f14a` |
| Realtime gateway | `4331a45be0d036dc427542c8eb32af69fe1fa277e1927844fbfd6d7237c29b0e` |
| Scheduler | `f4672da4988bd68c0a8dd26482f39b5b4bb3ecbcac814c0a0ba649697e90de2c` |
| Original load runner | `09a17487bf87e85bc3b14cc2197d93c23497366750ff741d1c08dc9be501ee3d` |
| Original local report | `69a8d32349c448f408fe56cc312fe2f5c335f80235be2a47241eeeb3f4c0efd7` |

### Reproducing the workload

Run with a dedicated database harness and an empty output directory. The load runner creates its own disposable database. Use the runner built from `tests/load/Cargo.toml` and a directory with both gateways, the scheduler and auth-keygen.

```sh
universus-load --bins "$BINS" --out "$OUT" --players 3000 --active 160 --sockets 40 \
  --history 10 --seconds 43200 --pause-ms 400 --gateways 2 --schedulers 2 \
  --actions 1000000 --prove on
```

| Measurement | Original trial |
| --- | ---: |
| Requests, including intentional races and reads | 1,000,181 |
| Completed | 680,776 |
| Refused by game rules or limits | 319,405 |
| Unanswered or classified as failed by the runner | 0 |
| Confirmed orders | 213,134 |
| Duration of measured play | 4,921.307 s |
| Mean throughput | 203.23 requests/s |
| Median / p95 / p99 latency | 407 / 1,315 / 2,079 ms |
| Lost sockets / database deadlocks | 0 / 0 |
| Arrivals p99 / returns p99 delay | 6.51 / 6.74 s |
| Resource / ship exceptions | 14 / 14 |

At the closing check 98 fleets were still flying and none was overdue. Some jobs exceeded the five-second lateness target. The test counted responses separately from economic correctness. It did not run the planted fault check because reconciliation failed.

### Investigation

The original report kept 12 examples of each exception. All 12 pairs share transaction IDs. Each shows one lost Deathstar and a moon debit with no corresponding fleet stock increase. The other two examples in each category are unavailable. In transaction 773440 the moon lost 50,000 metal, 50,000 crystal and 122,500 deuterium. The single ship was lost after battle. The game records that later loss separately from combat losses. The ship cannot carry away the loot.

The revised ledger in `tests/load/src/ledger.sql` checks the destruction report, mission, targeted moon, survivors and exact same-transaction debit. A report alone cannot excuse unrelated losses. Ten cases in `tests/load/tests/moon_ledger.rs` passed against PostgreSQL, including a mismatched debit and an extra loss. The runner now retains up to 64 examples per category. Specialist ship updates on planets and moons have separate probes. A fresh million-request trial with successful reconciliation and planted fault detection is still required.

### Follow-up with the revised ledger

On the same host and game executables the revised runner used the same options with `--actions 220000`. The report recorded 220,225 requests in 1,232.79 seconds, with 166,851 completed, 53,374 refused and no unanswered requests. The ledger reconciled 64,995 confirmed orders. The runner detected all nine deliberately inserted faults after reconciliation. No socket was lost. Median latency was 502 ms, p95 was 1,665 ms and p99 was 2,609 ms.

The game accepted 98 destruction missions. No battle reached the subsequent moon destruction roll. The ten isolated trigger cases provide direct evidence for that path. The smaller trial alone cannot establish conservation at one million requests.

| Component | SHA-256 |
| --- | --- |
| Revised runner | `88217f317eea12041da7b94565a5db69c3872e8d76639858c025b09afca9dcc4` |
| Follow-up report | `145ea6aa0bc466d123a50f317358572042b954b037febc981b3436956030998a` |

## Browser journey

One clean two-shard setup passed 33 of 34 steps. The restart segment checked 22 services and passed 69 assertions. The point-in-time recovery segment passed 13 checks. The outstanding step moved a universe containing an alliance and a transport. The destination database and renewed logins were checked, but the test stopped waiting at 05:33:28 UTC for a ship scheduled to return at 05:35:14 UTC. After the subsequent recovery exercise the transport was complete, with 5,000 metal launched, zero remaining and the alliance present. This observation does not turn the failed step into a pass.

The updated journey compares the destination schedule with the original launch and waits using the destination database clock. Run `node --test tests/e2e/return-time.test.mjs` to check the timing logic. Two clean full journeys in succession remain required for REL-003 and TST-007.
