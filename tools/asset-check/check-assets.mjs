#!/usr/bin/env node
// Validate tracked files against the local-assets policy. No third-party dependencies.
import { execFileSync } from 'node:child_process';
import { closeSync, lstatSync, openSync, readSync } from 'node:fs';
import { extname, resolve } from 'node:path';

const repoRoot = execFileSync('git', ['rev-parse', '--show-toplevel'], {
  cwd: process.cwd(), encoding: 'utf8',
}).trim();
const forbiddenExtensions = new Map();
for (const [label, extensions] of Object.entries({
  images: ['.png', '.jpg', '.jpeg', '.webp', '.gif', '.avif', '.bmp', '.dds', '.tga', '.tif', '.tiff', '.ico', '.icns', '.ktx', '.ktx2', '.basis'],
  models: ['.glb', '.gltf', '.gr2', '.fbx', '.obj', '.dae'],
  effects: ['.pkfx', '.particles'],
  archives: ['.zip', '.7z', '.rar', '.tar', '.tgz', '.gz', '.xz', '.bz2', '.pak', '.opfs', '.casc', '.mpq'],
  audio: ['.m4a', '.wav', '.mp3', '.ogg', '.flac', '.aac', '.opus'],
  video: ['.mp4', '.webm', '.mov', '.mkv', '.bik', '.smk'],
  fonts: ['.otf', '.ttf', '.woff', '.woff2', '.fnt'],
  diabloArt: ['.dc6', '.dcc', '.dc7', '.dt1', '.ds1', '.cof', '.ani'],
  binaries: ['.wasm', '.exe', '.dll', '.so', '.dylib'],
})) {
  for (const extension of extensions) forbiddenExtensions.set(extension, label);
}

const tracked = execFileSync('git', ['ls-files', '-z'], { cwd: repoRoot, encoding: 'utf8' })
  .split('\0').filter(Boolean);
const errors = [];

function binaryLabel(bytes, length) {
  const hex = (start, end) => bytes.subarray(start, end).toString('hex');
  const text = (start, end) => bytes.subarray(start, end).toString('latin1');
  if (length >= 8 && hex(0, 8) === '89504e470d0a1a0a') return 'PNG binary';
  if (length >= 3 && hex(0, 3) === 'ffd8ff') return 'JPEG binary';
  if (length >= 6 && ['GIF87a', 'GIF89a'].includes(text(0, 6))) return 'GIF binary';
  if (length >= 4 && text(0, 4) === 'glTF') return 'GLB binary';
  if (length >= 4 && ['PK\u0003\u0004', 'PK\u0005\u0006', 'PK\u0007\u0008'].includes(text(0, 4))) return 'ZIP archive';
  if (length >= 4 && text(0, 4) === 'fLaC') return 'FLAC audio';
  if (length >= 4 && text(0, 4) === 'DDS ') return 'DDS texture';
  if (length >= 4 && hex(0, 4) === '7f454c46') return 'ELF executable';
  if (length >= 12 && text(4, 8) === 'ftyp') return 'MP4/video container';
  if (length >= 6 && hex(0, 6) === '377abcaf271c') return '7-Zip archive';
  if (length >= 4 && text(0, 4).startsWith('MPQ')) return 'MPQ archive';
  if (length >= 12 && text(0, 4) === 'RIFF' && ['WAVE', 'WEBP'].includes(text(8, 12))) return 'media binary';
  if (length >= 4 && text(0, 4) === 'OggS') return 'audio binary';
  return null;
}

for (const path of tracked) {
  const lower = path.toLowerCase();
  if (/(^|\/)(assets|artifacts|\.local)(\/|$)/.test(lower)) {
    errors.push(`${path}: generated/local-only directory is tracked`);
  }
  const label = forbiddenExtensions.get(extname(lower));
  if (label) errors.push(`${path}: ${label} is forbidden in Git`);
  let stat;
  try {
    stat = lstatSync(resolve(repoRoot, path));
    if (stat.isSymbolicLink()) {
      errors.push(`${path}: symlink could expose local game assets`);
      continue;
    }
    if (!stat.isFile()) continue;
    if (stat.size > 10 * 1024 * 1024) errors.push(`${path}: exceeds 10 MiB review limit`);
    const header = Buffer.alloc(16);
    const fd = openSync(resolve(repoRoot, path), 'r');
    let length;
    try { length = readSync(fd, header, 0, header.length, 0); } finally { closeSync(fd); }
    const found = length && binaryLabel(header, length);
    if (found) errors.push(`${path}: ${found} is forbidden in Git, regardless of filename`);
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
