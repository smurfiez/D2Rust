#!/usr/bin/env node
// Validate tracked files against the local-assets policy. No third-party dependencies.
import { execFileSync } from 'node:child_process';
import { lstatSync } from 'node:fs';
import { resolve } from 'node:path';

const forbidden = new Map([
  ['.glb', 'D2R/model binary'],
  ['.gltf', 'model scene'],
  ['.pkfx', 'effect binary'],
  ['.particles', 'effect binary'],
  ['.casc', 'game archive'],
  ['.mpq', 'game archive'],
  ['.m4a', 'audio asset'],
  ['.wav', 'audio asset'],
  ['.mp3', 'audio asset'],
  ['.ogg', 'audio asset'],
  ['.opfs', 'browser storage pack'],
  ['.zip', 'asset pack'],
]);

const root = resolve(process.cwd());
const tracked = execFileSync('git', ['ls-files', '-z'], { cwd: root, encoding: 'utf8' })
  .split('\0').filter(Boolean);
const errors = [];

for (const path of tracked) {
  const lower = path.toLowerCase();
  for (const [extension, label] of forbidden) {
    if (lower.endsWith(extension)) errors.push(`${path}: ${label} is forbidden in Git`);
  }
  if (lower.startsWith('assets/') || lower.startsWith('.local/') || lower.startsWith('artifacts/')) {
    errors.push(`${path}: generated/local-only directory is tracked`);
  }
  try {
    const stat = lstatSync(resolve(root, path));
    if (stat.isSymbolicLink()) errors.push(`${path}: symlink could expose local game assets`);
    if (stat.size > 10 * 1024 * 1024) errors.push(`${path}: exceeds 10 MiB review limit`);
  } catch (error) {
    errors.push(`${path}: could not inspect (${error.code ?? error.message})`);
  }
}

if (errors.length) {
  console.error(errors.join('\n'));
  process.exitCode = 1;
} else {
  console.log(`asset-policy OK (${tracked.length} tracked files inspected)`);
}
