# Mechanics inventory

Status: Gate 0 inventory in progress. Nothing on this page is a behavior-completeness claim.

The behavior reference is D2 Survivors `20261224.1` (`b9cdbd537`), especially its module bundle and `docs/game-inventory/` in the read-only browser-port repository. Category order below is a dependency order for a typed Rust design, not an instruction to transliterate JavaScript files.

| Cluster | Systems to inventory | Initial dependency |
|---|---|---|
| Foundation | Tick semantics, entity/command identity, RNG, numeric conventions, save schemas | None |
| Content | Classes, skills, monsters, item bases/affixes, acts and mode metadata | Foundation |
| Player/core | Attributes, equipment-derived stats, mana/life, movement, progression | Content |
| Combat | Targeting, projectiles, damage, resistance, status and proc ordering | Player/core |
| World | Director, spawning, AI, elites/bosses, scenery, pickups, portals and areas | Combat |
| Items/meta | Item rolls, inventory/stash, crafting, redraft, mercenaries and quests | Player/core |
| Classes | Eight classes, skill trees, evolutions, passives, summons and gear hooks | Combat + items |
| Campaign | Acts I–V, difficulty, act bosses, portals, Cow and Tristram | World + classes |
| Endgame | Terror, Siege/Infernal Siege, Ubers/Pandemonium, Training Ground, Tools | Campaign |
| Presentation | Classic sprites/audio/UI, typesafe UI commands, optional later D2R | Read-only snapshots only |
| Verification | D2Rust versioned recordings/checkpoints and native replay | Stable sim, later |

## Vertical-slice selection

The class and run segment are selected only after the Gate 0 dependency survey. Existing legacy-replay coverage does not determine this choice. Candidate selection must account for the fewest complete behavior dependencies, readable reference evidence and a meaningful native+web smoke target.

## Evidence classes

- **Observed rule:** supported by reference code/data/wiki and linked source evidence.
- **Measured behavior:** supported by a reproducible current-game fixture or probe.
- **Inferred:** not allowed in a claimed complete implementation; resolve before implementation.
- **Unsupported:** explicit visible boundary with rejection/fallback behavior defined.

Adding a system to this inventory does not approve approximation. Exact expectations go into reviewed semantic fixtures before integration.

## Current clusters to implement

No production cluster has started yet. Gate 1 will create the core/foundation APIs after Gate 0 accepts its baseline.

## Gate 2 slice decision

**Character:** Sorceress. **Mode/difficulty:** offline Classic, Normal Act I. **First checkpoint:** 0:00–2:00 (Blood Moor → Cold Plains boundary). **Completion requirement:** extend the same class/save through Andariel and the act portal before the gate can count as a complete run.

Why this slice:

- The opening hand is one damaging spell per Sorceress tree: Fire Bolt, Charged Bolt and Ice Bolt. This avoids weapon mastery, dual wield, melee reach, shapeshifting, summons, auras and charge-up state in the initial path.
- Early spells avoid weapon-damage scaling and spell crit/deadly-strike rules. The shared Attack fallback still needs a bounded starter-weapon model, but it is not the Sorceress's main damage path.
- Blood Moor and Cold Plains exercise first cards, later level-up cards if reached, auto-recharge/projectiles/elemental damage, monster AI, champions/super uniques, area transition, `/players` 1→2, shrines/chests/barrels/pickups and save/resume. The initial director has no extra per-second spawns for 60 s and no ranged monster for 30 s, limiting the earliest case.
- Defer Blood Raven onward, later Act I zones/super uniques and Andariel's special logic until the first 0:00–2:00 seam is stable. Andariel, boss weaken/fall, field lull and the portal are explicit follow-up requirements for the gate, not omitted bugs.

Evidence for selection: `d2-survivors-web/work/deminified/web/assets/itemArt-B-9yAROa.js` (first-level skill table, class definitions and Act I plan), `saveTransfer-CFljVEc5.js` (card draws), `Game-BTyeHgYK.js` (runtime time/data loading), and pin-matching pages under `extracted/desktop/dist/web/wiki/`. Per-skill pages expose the current pin footer; older general inventory/doc summarization is background, not proof of exact current numbers.

## Slice dependency tickets

- **F:** fixed-tick cadence/boundary semantics (not assumed yet), named seeded streams, stable ordered commands and save/content versions.
- **C:** Sorceress/trees/reachable skill/passive curves; Blood Moor and Cold Plains pools; required normal monster definitions and elite event tables; typed starter equipment/minimal drop content.
- **P:** level-1 attributes/life/energy, movement/collision/pickup radius, potion belt, XP/level/death and run persistence.
- **A:** three first cards, three-card level-ups, hand-input guard, reroll/skip/banish, slots/caps, FCR/Warmth, no-target/no-cast and the 1.5 s Attack-fallback rule.
- **K:** elemental damage/resistance, projectile collision/pierce/fan/random paths, normal enemy melee/ranged attacks, chill/freeze and any actually reachable area/elite modifiers. Card pool extent is measured by actual reference behavior before declaring the 0:00–2:00 scope.
- **W:** Blood Moor 0:00, Cold Plains 1:00, `/players` step at 1:30, first act's gentle field, ring/unique/champion events, first-area AI (including the Fallen Shaman raise), shrines/scenery/chests/pickups/potions, and only the itemization those events can actually produce.
- **V:** Classic sprites/missiles/HUD/level-up/input/save/death and basic options on native and web; the platform command menus used during the 0:00–2:00 scenario.
- **Deferred but required for full gate:** reach/mechanics for the remaining Normal Act I zones, regular/super uniques, Andariel and act transition.

## Open mechanic probes before Gate 1 writer wave

- **Resolved cadence:** `TICK = 1/30` in `/src/game/config.ts`, with host frame cap `MAX_FRAME = 1/5`. Preserve tick-indexed scheduling and host pause/catch-up boundaries; do not assume 60 Hz or use renderer frame rate as the tick.
- **Still open:** validate the cooldown/timer phase fixtures and overshoot rules described in `docs/DETERMINISM.md`; measure current-game level/card reach by 0:00 and 2:00 checkpoints so Static Field, Inferno, Frost Nova/Ice Blast and subsequent skills/evolutions are included only when truly reachable.
- Acquire a build-matched permitted content snapshot through fresh re-import into `.local/imports/`; do not silently use the default local `2026.1217.1` data as `20261224.1`.
- Distinguish item content actually required for early potential drops/chests from explicitly deferred systems. Do not delete drops to avoid item code; that would alter gameplay.

These open probes are input-design tasks, not permission to approximate missing mechanics during implementation.
