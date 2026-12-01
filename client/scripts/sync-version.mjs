#!/usr/bin/env node
// One app version in package.json drives tauri.conf.json and both Cargo
// manifests. `--check` verifies they agree.

import { readFileSync, writeFileSync } from 'node:fs';
import { dirname, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';

const here = dirname(fileURLToPath(import.meta.url));
const root = resolve(here, '..');
const check = process.argv.includes('--check');

const pkgPath = resolve(root, 'package.json');
const version = JSON.parse(readFileSync(pkgPath, 'utf8')).version;

const tauriPath = resolve(root, 'src-tauri', 'tauri.conf.json');
const tauri = JSON.parse(readFileSync(tauriPath, 'utf8'));
const manifests = [resolve(root, 'src-tauri', 'Cargo.toml'), resolve(root, 'core', 'Cargo.toml')];

if (check) {
  const problems = [];
  if (tauri.version !== version)
    problems.push(`tauri.conf.json is ${tauri.version}, expected ${version}`);
  for (const manifest of manifests) {
    const text = readFileSync(manifest, 'utf8');
    const match = /^version = "([^"]+)"/m.exec(text);
    if (!match || match[1] !== version)
      problems.push(`${manifest} is ${match?.[1] ?? 'missing'}, expected ${version}`);
  }
  if (problems.length > 0) {
    console.error(problems.join('\n'));
    process.exit(1);
  }
  console.log(`Version ${version} is consistent`);
} else {
  tauri.version = version;
  writeFileSync(tauriPath, `${JSON.stringify(tauri, null, 2)}\n`);
  for (const manifest of manifests) {
    const text = readFileSync(manifest, 'utf8').replace(
      /^version = "[^"]+"/m,
      `version = "${version}"`
    );
    writeFileSync(manifest, text);
  }
  console.log(`Synced version ${version}`);
}
