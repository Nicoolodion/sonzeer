#!/usr/bin/env node
// Keep the vendored OpenAPI document and generated TypeScript in lockstep with
// the server. `--check` exits non-zero on drift.

import { execFileSync } from 'node:child_process';
import { copyFileSync, readFileSync, unlinkSync, writeFileSync } from 'node:fs';
import { dirname, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';

const here = dirname(fileURLToPath(import.meta.url));
const root = resolve(here, '..');
const serverDoc = resolve(root, '..', 'Server', 'docs', 'openapi.json');
const vendored = resolve(root, 'openapi.json');
const schema = resolve(root, 'src', 'lib', 'api', 'schema.d.ts');
const check = process.argv.includes('--check');

const server = readFileSync(serverDoc, 'utf8');
const current = readFileSync(vendored, 'utf8');

if (check) {
  if (server !== current) {
    console.error('openapi.json is out of date with Server/docs/openapi.json');
    process.exit(1);
  }
  const temp = resolve(root, '.openapi-check.d.ts');
  execFileSync('pnpm', ['exec', 'openapi-typescript', vendored, '-o', temp], {
    cwd: root,
    stdio: 'inherit'
  });
  const generated = readFileSync(temp, 'utf8');
  unlinkSync(temp);
  if (generated !== readFileSync(schema, 'utf8')) {
    console.error('schema.d.ts is out of date; run `pnpm gen:api`');
    process.exit(1);
  }
  console.log('OpenAPI contract is in sync');
} else {
  copyFileSync(serverDoc, vendored);
  writeFileSync(vendored, server);
  execFileSync('pnpm', ['gen:api'], { cwd: root, stdio: 'inherit' });
  console.log('OpenAPI synced and types regenerated');
}
