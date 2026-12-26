// Test helpers: self-contained synthetic semantic wiki pages so unit tests do
// not depend on machine-local reference repositories or commit any reference bytes.
import { mkdirSync, mkdtempSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { dirname, join } from 'node:path';
import { ARTIFACTS_DIR_REAL } from '../lib/paths.mjs';
import { sha256Hex } from '../lib/hash.mjs';
import { REFERENCE_PIN } from '../lib/pin.mjs';

export const WIKI_URIS = Object.freeze({
  attributes: 'd2-survivors-web/extracted/desktop/dist/web/wiki/attributes/index.html',
  skillSystems: 'd2-survivors-web/extracted/desktop/dist/web/wiki/skill-systems/index.html',
  aRun: 'd2-survivors-web/extracted/desktop/dist/web/wiki/a-run/index.html',
});

export function tempDir(prefix = 'd2rust-test-') {
  return mkdtempSync(join(tmpdir(), prefix));
}

export function cleanupDir(path) {
  rmSync(path, { recursive: true, force: true });
}

export function makeArtifactsOutPath(name = 'out.json') {
  mkdirSync(ARTIFACTS_DIR_REAL, { recursive: true });
  const dir = mkdtempSync(join(ARTIFACTS_DIR_REAL, 'test-'));
  return { dir, outPath: join(dir, name), cleanup: () => rmSync(dir, { recursive: true, force: true }) };
}

function buildFooter(build = REFERENCE_PIN.build, commit = REFERENCE_PIN.commit) {
  return `<p class="wiki-build quiet"><span data-in="en">From the game’s code as of build</span> ${build} ·${commit}.</p>`;
}

export function syntheticWikiPages({ build = REFERENCE_PIN.build, commit = REFERENCE_PIN.commit } = {}) {
  const attributes = `<!doctype html><html><body><article>
<section id="classes">
<div><table><thead><tr>
<th><span data-in="en">Class</span><span data-in="ko" lang="ko">직업</span></th>
<th><span data-in="en">Strength</span><span data-in="ko" lang="ko">힘</span></th>
<th><span data-in="en">Dexterity</span><span data-in="ko" lang="ko">민첩</span></th>
<th><span data-in="en">Vitality</span><span data-in="ko" lang="ko">활력</span></th>
<th><span data-in="en">Energy</span><span data-in="ko" lang="ko">에너지</span></th>
<th><span data-in="en">AUTO STATS at first</span></th>
</tr></thead><tbody>
<tr><td><span data-in="en">Amazon</span><span data-in="ko" lang="ko">아마존</span></td><td>20</td><td>25</td><td>20</td><td>15</td><td><span data-in="en">Dexterity</span></td></tr>
<tr><td><span data-in="en">Barbarian</span><span data-in="ko" lang="ko">야만용사</span></td><td>30</td><td>20</td><td>25</td><td>10</td><td><span data-in="en">Strength</span><span data-in="ko" lang="ko">힘</span></td></tr>
</tbody></table></div>
<div><table><thead><tr>
<th><span data-in="en">Class</span></th>
<th><span data-in="en">Life at level 1</span></th>
<th><span data-in="en">Life a level</span></th>
<th><span data-in="en">Life a point of Vitality</span></th>
<th><span data-in="en">Mana at level 1</span></th>
<th><span data-in="en">Mana a level</span></th>
<th><span data-in="en">Mana a point of Energy</span></th>
</tr></thead><tbody>
<tr><td><span data-in="en">Amazon</span></td><td>100</td><td>4</td><td>6</td><td>15</td><td>1.5</td><td>1.5</td></tr>
<tr><td><span data-in="en">Barbarian</span></td><td>110</td><td>4</td><td>8</td><td>10</td><td>1</td><td>1</td></tr>
</tbody></table></div>
</section>
${buildFooter(build, commit)}
</article></body></html>`;

  const skillSystems = `<!doctype html><html><body><article>
<section id="first-card">
<h2><span data-in="en">The first card</span><span data-in="ko" lang="ko">첫 카드</span></h2>
<ul class="wiki-rules">
<li><span data-in="en">A new run starts with no skill, as a Diablo II character starts with no skill point spent. Its first card comes at once: one card for each of your class’s three trees.</span><span data-in="ko" lang="ko">새 판은 기술 없이 시작합니다.</span></li>
</ul>
</section>
${buildFooter(build, commit)}
</article></body></html>`;

  const aRun = `<!doctype html><html><body><article>
<section id="level-ups">
<h2><span data-in="en">Level-ups and cards</span><span data-in="ko" lang="ko">레벨 업과 카드</span></h2>
<ul class="wiki-rules">
<li><span data-in="en">A new hero’s first run starts at level 1 with no skill, only Diablo II’s Attack with your class’s starting weapon, which takes no slot. Your first card comes at once: one first skill of each tree.</span><span data-in="ko" lang="ko">새 영웅의 첫 판은 1레벨에 기술 없이 시작합니다.</span></li>
</ul>
</section>
${buildFooter(build, commit)}
</article></body></html>`;

  return {
    [WIKI_URIS.attributes]: attributes,
    [WIKI_URIS.skillSystems]: skillSystems,
    [WIKI_URIS.aRun]: aRun,
  };
}

export function writeSyntheticReference(root, pages = syntheticWikiPages()) {
  const sources = {};
  for (const [uri, html] of Object.entries(pages)) {
    const filePath = join(root, ...uri.split('/'));
    mkdirSync(dirname(filePath), { recursive: true });
    writeFileSync(filePath, html, 'utf8');
    const buffer = Buffer.from(html, 'utf8');
    sources[uri] = { uri, filePath, html, sha256: sha256Hex(buffer), bytes: buffer.length };
  }
  return {
    attributes: sources[WIKI_URIS.attributes],
    skillSystems: sources[WIKI_URIS.skillSystems],
    aRun: sources[WIKI_URIS.aRun],
  };
}

export function sourceSpec(id, source, extra = {}) {
  return {
    id,
    kind: 'wiki-html',
    uri: source.uri,
    sha256: source.sha256,
    bytes: source.bytes,
    ...extra,
  };
}

export function stockProbeSource(stampPath, stampSha, stampBytes, id = 'stock.local') {
  return {
    id,
    kind: 'stock-table',
    stamp_uri: 'desktop-stamp.json',
    sha256: stampSha,
    bytes: stampBytes,
  };
}

export function defaultRecordSpecs() {
  return [
    {
      id: 'barbarian.base_attributes',
      type: 'class.base_attributes',
      extractor: 'wiki.class_table.attributes',
      sources: ['wiki.attributes'],
      args: { class_id: 'barbarian' },
    },
    {
      id: 'barbarian.starting_life',
      type: 'class.starting_life',
      extractor: 'wiki.class_table.starting_life',
      sources: ['wiki.attributes'],
      args: { class_id: 'barbarian' },
    },
    {
      id: 'run.first_hand',
      type: 'run.first_hand',
      extractor: 'wiki.run.first_hand',
      sources: ['wiki.skill-systems', 'wiki.a-run'],
      args: { class_id: 'barbarian' },
    },
    {
      id: 'run.initial_skills',
      type: 'run.initial_skills',
      extractor: 'wiki.run.initial_skills',
      sources: ['wiki.skill-systems', 'wiki.a-run'],
      args: { class_id: 'barbarian' },
    },
  ];
}

export function makeInputSpec(sources, {
  records = defaultRecordSpecs(),
  mode = 'normalize',
  reference = REFERENCE_PIN,
  requireBuildMatch = true,
  description = 'Synthetic Gate 0 content input spec for tests.',
} = {}) {
  return {
    schema: 'd2rust.content-input/1',
    mode,
    description,
    reference,
    require_build_match: requireBuildMatch,
    sources,
    records,
  };
}

export function canonicalSources(sources) {
  return [
    sourceSpec('wiki.attributes', sources.attributes),
    sourceSpec('wiki.skill-systems', sources.skillSystems),
    sourceSpec('wiki.a-run', sources.aRun),
  ];
}

export function writeJson(path, value) {
  mkdirSync(dirname(path), { recursive: true });
  writeFileSync(path, `${JSON.stringify(value, null, 2)}\n`, 'utf8');
  return path;
}
