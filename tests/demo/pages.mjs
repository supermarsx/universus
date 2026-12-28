// The disposable services must stay up while building the static files.
import { mkdtempSync, rmSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';

const scratch = mkdtempSync(join(tmpdir(), 'universus-demo-'));
process.env.DEMO_RAW = scratch;
try {
  await import('./capture.mjs');
  await import('../../scripts/demo/full/build.mjs');
} finally {
  rmSync(scratch, {recursive:true, force:true});
}
