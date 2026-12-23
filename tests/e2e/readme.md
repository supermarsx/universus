# The final journey

`node tests/e2e/run.mjs` proves TST-007 and REL-003: it starts the whole game from
nothing, plays the journey of `specification/test-scenarios.md`, section 2, through
both sites in Chrome, removes everything, and does it a second time.

Needed: Docker with Compose, Node 24, Chrome (or its path in `CHROME`), openssl (on
Windows that of Git). No packages and no real provider.

| File | What it is |
| --- | --- |
| `run.mjs` | The runs, the table at the end, the exit code |
| `stack.mjs`, `compose.yml` | The Compose project `universus-e2e` with two game databases |
| `imitations.mjs` | Mail, payment, text message and advertising providers; authentik is the real one |
| `browser.mjs`, `world.mjs` | Chrome; the people, their pages, the databases (only read), the mail |
| `steps/` | The journey. `steps/index.mjs` has the order |

Each step proves its result on the page, in the databases or in the mail. Nothing is
written into a database by hand. What cannot be reached that way is listed after the
table under "Not reached, and why". The run ends with 1 if a step failed or was not run.

| Variable | Default | |
| --- | --- | --- |
| `E2E_PROJECT` | `universus-e2e` | Compose project, and the start of all names. The run refuses to start if it exists |
| `E2E_PORT` | `24100` | The first of 17 ports on 127.0.0.1 |
| `E2E_WORK` | a temporary directory | Is emptied first. `results/` in it stays: pages and logs of failed steps |
| `E2E_PARALLEL` | `4` | How many images are built at once |

To work on a step: `--runs 1 --keep` leaves the stack, `--continue` goes on in it with
the steps that have not passed, `--only a,b` and `--until a` choose some of them.
