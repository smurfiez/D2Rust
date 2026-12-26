import assert from 'node:assert/strict';
import { execFileSync, spawnSync } from 'node:child_process';
import { mkdirSync, mkdtempSync, rmSync, symlinkSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { dirname, join } from 'node:path';
import { fileURLToPath } from 'node:url';
import test from 'node:test';

const checker = fileURLToPath(new URL('./check-assets.mjs', import.meta.url));

function fixture(t) {
  const root = mkdtempSync(join(tmpdir(), 'd2rust-assets-'));
  t.after(() => rmSync(root, { recursive: true, force: true }));
  const git = (...args) => execFileSync('git', args, { cwd: root });
  git('init', '-q');
  git('config', 'user.email', 'test@example.invalid');
  git('config', 'user.name', 'D2Rust test');
  return { root, git };
}

function run(root, cwd = root) {
  return spawnSync(process.execPath, [checker], { cwd, encoding: 'utf8' });
}

test('safe text and statistical JSON pass from any working directory', (t) => {
  const { root, git } = fixture(t);
  writeFileSync(join(root, 'stats.json'), '{"str":30}\n');
  writeFileSync(join(root, 'README.md'), 'safe\n');
  mkdirSync(join(root, 'nested'));
  git('add', 'stats.json', 'README.md');
  const result = run(root, join(root, 'nested'));
  assert.equal(result.status, 0, result.stderr);
  assert.match(result.stdout, /2 tracked files/);
});

test('common sprites, models, archives, fonts and D2 formats are rejected', (t) => {
  const { root, git } = fixture(t);
  for (const name of ['atlas.png', 'photo.JPG', 'hero.glb', 'bank.wav', 'font.woff2', 'raw.mpq', 'anim.dc6', 'tile.dt1', 'pack.7z', 'video.mp4']) {
    writeFileSync(join(root, name), 'not actually a media file, but forbidden by provenance policy');
  }
  git('add', '.');
  const result = run(root);
  assert.equal(result.status, 1, result.stdout);
  for (const name of ['atlas.png', 'photo.JPG', 'hero.glb', 'bank.wav', 'font.woff2', 'raw.mpq', 'anim.dc6', 'tile.dt1', 'pack.7z', 'video.mp4']) {
    assert.match(result.stderr, new RegExp(`${name.replace('.', '\\.')}`));
  }
});

test('known binary signatures cannot be hidden with text filenames', (t) => {
  const { root, git } = fixture(t);
  writeFileSync(join(root, 'not-image.txt'), Buffer.from('89504e470d0a1a0a0d0a', 'hex'));
  writeFileSync(join(root, 'not-model.json'), Buffer.from('glTF\u0002\u0000\u0000\u0000', 'latin1'));
  writeFileSync(join(root, 'not-archive.txt'), Buffer.from('PK\u0003\u0004', 'latin1'));
  writeFileSync(join(root, 'not-7zip.txt'), Buffer.from('377abcaf271c', 'hex'));
  writeFileSync(join(root, 'not-audio.txt'), 'fLaC');
  writeFileSync(join(root, 'not-binary.txt'), Buffer.from('7f454c46', 'hex'));
  writeFileSync(join(root, 'not-texture.txt'), 'DDS ');
  writeFileSync(join(root, 'not-video.txt'), Buffer.from('00000018667479706d703432', 'hex'));
  writeFileSync(join(root, 'cinematic.bik'), 'not real media');
  writeFileSync(join(root, 'game.smk'), 'not real media');
  git('add', '.');
  const result = run(root);
  assert.equal(result.status, 1);
  assert.match(result.stderr, /not-image\.txt: PNG binary/);
  assert.match(result.stderr, /not-model\.json: GLB binary/);
  assert.match(result.stderr, /not-archive\.txt: ZIP archive/);
  assert.match(result.stderr, /not-7zip\.txt: 7-Zip archive/);
  assert.match(result.stderr, /not-audio\.txt: FLAC audio/);
  assert.match(result.stderr, /not-binary\.txt: ELF executable/);
  assert.match(result.stderr, /not-texture\.txt: DDS texture/);
  assert.match(result.stderr, /not-video\.txt: MP4\/video container/);
  assert.match(result.stderr, /cinematic\.bik/);
  assert.match(result.stderr, /game\.smk/);
});

test('root or nested ignored directories and symlinks are rejected', (t) => {
  const { root, git } = fixture(t);
  mkdirSync(join(root, 'crates', 'example', 'assets'), { recursive: true });
  mkdirSync(join(root, 'assets'));
  writeFileSync(join(root, 'assets', 'local.json'), '{}');
  writeFileSync(join(root, 'crates', 'example', 'assets', 'generated.bin'), 'generated');
  writeFileSync(join(root, 'target.txt'), 'safe');
  try { symlinkSync(join(root, 'target.txt'), join(root, 'shortcut.md')); } catch { /* privileged FS */ }
  git('add', '.');
  const result = run(root);
  assert.equal(result.status, 1);
  assert.match(result.stderr, /generated\/local-only directory/);
  if (result.stderr.includes('shortcut.md')) assert.match(result.stderr, /symlink/);
});
