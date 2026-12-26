// Helpers for semantic fixture tests: build synthetic canonical content and a
// matching draft fixture bound by content hash and evidence hashes.
import { mkdirSync, mkdtempSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { canonicalize } from '../../content-import/lib/canonical-json.mjs';
import { normalizeContent } from '../../content-import/lib/normalize.mjs';
import { REFERENCE_PIN } from '../../content-import/lib/pin.mjs';
import { ARTIFACTS_DIR_REAL } from '../../content-import/lib/paths.mjs';
import {
  canonicalSources,
  cleanupDir,
  makeInputSpec,
  tempDir,
  writeJson,
  writeSyntheticReference,
} from '../../content-import/test/helpers.mjs';

export { cleanupDir, tempDir };

export function makeArtifactsOut(name = 'manifest.json') {
  mkdirSync(ARTIFACTS_DIR_REAL, { recursive: true });
  const dir = mkdtempSync(join(ARTIFACTS_DIR_REAL, 'test-'));
  return { dir, outPath: join(dir, name), cleanup: () => rmSync(dir, { recursive: true, force: true }) };
}

export async function buildSyntheticContent(t) {
  const refRoot = tempDir('d2rust-fix-ref-');
  const inputDir = tempDir('d2rust-fix-input-');
  const out = makeArtifactsOut('manifest.json');
  t.after(() => {
    cleanupDir(refRoot);
    cleanupDir(inputDir);
    out.cleanup();
  });
  const sources = writeSyntheticReference(refRoot);
  const inputPath = join(inputDir, 'input.json');
  writeJson(inputPath, makeInputSpec(canonicalSources(sources)));
  const { manifest } = await normalizeContent({
    inputPath,
    outPath: out.outPath,
    referenceRoot: refRoot,
  });
  return { refRoot, sources, manifest };
}

export function makeFixture(sources, manifest) {
  return {
    schema: 'd2rust.semantic-fixture/1',
    fixture_id: 'barbarian-fresh-start',
    status: 'draft',
    description: 'Synthetic fixture for validator tests.',
    reference: { ...REFERENCE_PIN },
    content: {
      schema: 'd2rust.content/1',
      content_hash: manifest.content_hash,
      record_ids: manifest.records.map((record) => record.id),
    },
    initial_state: {
      class_id: 'barbarian',
      attributes: { strength: 30, dexterity: 20, vitality: 25, energy: 10 },
      max_life: 110,
      learned_skills: [],
      first_hand: { card_count: 3, one_per_tree: true, tree_count: 3 },
    },
    seed_streams: [
      { name: 'first_hand.offers', seed: null, draws_asserted: false },
    ],
    commands: [],
    expected_outcomes: [
      {
        id: 'barbarian.attributes.visible',
        surface: 'visible',
        target: 'player.attributes',
        op: 'equals',
        value: { strength: 30, dexterity: 20, vitality: 25, energy: 10 },
        evidence: ['wiki.attributes.starting_attributes'],
      },
      {
        id: 'barbarian.max_life.mechanic',
        surface: 'mechanic',
        target: 'player.max_life',
        op: 'equals',
        value: 110,
        evidence: ['wiki.attributes.starting_life'],
      },
    ],
    evidence: [
      {
        id: 'wiki.attributes.starting_attributes',
        path: sources.attributes.uri,
        sha256: sources.attributes.sha256,
        bytes: sources.attributes.bytes,
        claim: 'Barbarian starting attributes are 30/20/25/10.',
        quote: 'Barbarian 야만용사 30 20 25 10 Strength 힘',
      },
      {
        id: 'wiki.attributes.starting_life',
        path: sources.attributes.uri,
        sha256: sources.attributes.sha256,
        bytes: sources.attributes.bytes,
        claim: 'Barbarian maximum life at level 1 is 110.',
        quote: 'Barbarian 110 4 8 10 1 1',
      },
      {
        id: 'wiki.skill-systems.first-card',
        path: sources.skillSystems.uri,
        sha256: sources.skillSystems.sha256,
        bytes: sources.skillSystems.bytes,
        claim: 'A new run starts with no skill and offers one card per tree.',
        quote: 'A new run starts with no skill, as a Diablo II character starts with no skill point spent. Its first card comes at once: one card for each of your class’s three trees.',
      },
      {
        id: 'wiki.a-run.level-ups',
        path: sources.aRun.uri,
        sha256: sources.aRun.sha256,
        bytes: sources.aRun.bytes,
        claim: 'A new hero starts at level 1 with no skill, one first skill per tree.',
        quote: 'A new hero’s first run starts at level 1 with no skill, only Diablo II’s Attack with your class’s starting weapon, which takes no slot. Your first card comes at once: one first skill of each tree.',
      },
    ],
    not_asserted: [
      { topic: 'player.mana', reason: 'No mana value is asserted.' },
      { topic: 'starter_weapon.item_id', reason: 'No starter weapon id is asserted.' },
      { topic: 'first_hand.exact_offered_cards', reason: 'No exact offered cards are asserted.' },
      { topic: 'rng.exact_draws', reason: 'No RNG draw outcome is asserted.' },
    ],
  };
}

export function writeFixtureTemp(t, fixture) {
  const dir = tempDir('d2rust-fixture-');
  t.after(() => cleanupDir(dir));
  const path = join(dir, 'fixture.json');
  mkdirSync(dir, { recursive: true });
  writeFileSync(path, `${canonicalize(fixture)}\n`, 'utf8');
  return path;
}
