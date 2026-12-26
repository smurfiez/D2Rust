# Early Classic encounter: implementation contract

This is an implementation contract for the next playable Sorceress increment, not a claim of completed Act I or full-game behavior.

## Reference and rules

Reference evidence is read only from build `20261224.1`, commit `b9cdbd537`. The pinned kit archive for this inspection is `/Users/smurf/games/d2-survivors-web/extracted/desktop/dist/replay-kit/modules.json.gz` (raw file SHA-256 `b317035255d16a886050fce964310a0ff930fe4efed8d4fea0e7f31f2c708d4f`). Numeric source evidence is the ignored local snapshot at `.local/imports/classic-sorceress-a1-0-2m/snapshot`, beside its separately bound `provenance.json`. D2/D2R media never enters canonical content or the public repository.

Relevant evidence modules include `player.ts`, `config.ts`, `input.ts`, `Game.ts`, `upgrades.ts`, `skills.ts`, `classes/sorceress.ts`, `effects.ts`, `bestiary.ts`, `enemies.ts`, `combat.ts`, `pickups.ts`, `chill.ts`, `defense.ts` and `stage.ts`. These are behavioral evidence only: implement typed Rust from scratch, never invoke the source runtime or claim JavaScript world/state-byte parity.

## Numeric rule decision

Authoritative coordinates, direction vectors and angular rotations use new bounded fixed-point primitives in `d2s-model`; the integer Q16.16 wire representation already defined by `d2s-client-api` is presentation transport. Simulation must not use `f64::sin_cos`, engine `atan2`, wall-clock values or nondeterministic animation interpolation for world state. Position arithmetic, normalization, integer square root and angular lookup/rounding must have owned deterministic algorithms plus native and WASM vectors.

This is a deliberate new-engine numeric rule, not JavaScript `fdlibm` emulation and not a promise of bit-for-bit source coordinate agreement. Simulation-facing semantics (range, collision, facing, speed, projectile half steps, cooldown carry) must remain visible in fixtures and be checked against source facts. World-facing presentation is stable position plus a continuous direction vector, not a sim-owned 8-way sprite cardinal or an animation-only coordinate.

## Initial ordinary encounter scope

The bounded starting hero has no equipment, passives, ranks, Cain gifts or other meta-run bonuses. This is the explicit offline fresh-run scope, not the source's fully populated `makePlayer` after a saved account's power-ups. A later source-backed starting-load profile may change defense, cast rate and display stats only after those systems are modeled.

- Hero starts at `(0,0)`, facing `(1,0)`, at level 1, 0 XP, 0 run gold. Normal Sorceress life is `80/80` from the verified class attributes (`Str 10`, `Dex 25`, `Vit 10`, `Energy 35`).
- Movement is `150` world units/sec at 30 Hz, exactly `5` per full-speed cardinal tick. Diagonals normalize rather than moving faster. Actor body radius is `12`, pickup radius `70`, and there is no acceleration or forced turn smoothing.
- Keyboard direction and click/hold commands use a deterministic normalized vector. Click-to-walk stops with residual distance strictly less than `6` world units; it never snaps to the clicked point. Zero movement preserves position and previous facing.
- Gamepad analog magnitude is distinct from keyboard normalization: reduced-stick input must retain its proportional step length (half-stick east: `2.5` world units per tick), not silently normalize to the full `5`. These are separate typed intents; a reduced analog vector may not be routed through a keyboard-only normalizer. Status-derived movement-speed modifiers are outside the initial normal-base profile.
- Source ordinary Act-I open-field motion is `x += dx*speed*dt`, `y += dy*speed*dt`. No default hero-vs-monster separation exists; monster-vs-monster/scenery separation is a separate evidence-backed rule. Camp/wall/prop collision is unsupported in this increment.
- First hand is offered at the end of tick 1: Fire Bolt, Charged Bolt, Ice Bolt in that order, one gameplay draw per one-candidate tree. A pick is between-tick/play-state legal, adds that skill at level 1 with ready cooldown, returns to Playing without advancing the tick, and is not a mana purchase. Life/UI revisions rise if and only if visible UI screen content changes.

## Ordinary actor facts (pending typed importer verification)

The two initial encounter definitions are build-matched `monster-catalog.json` rows through `monsters.fallen1` and `monsters.zombie1`, with animation timings from `timings.json` under `looks[frozenmonster]`.

| Logical key | Life | Radius | Walk/chase | A1/A2 damage | XP | Other evidenced facts |
| --- | ---: | ---: | ---: | ---: | ---: | --- |
| `fallen1` | 10 | 11 | 90 / 90 | 4.5 / 4.5 | 1 | HP 1–4; damage 1–2; cold effect −50; group 2–3, party 2–3; melee swing 50% |
| `zombie1` | 38 | 11 | 34 / 62 | 6 / 7.5 | 2 | HP 7–12; A1 1–3, A2 2–3; cold effect −50; poison resistance 50; group 1–2; always swings |

Normal `LIFE_PER_HP=4`, `DAMAGE_PER_D2=3`, `EXP_PER_XP=18`, `RADIUS_PER_SIZE=5.5`, radius `max(8,size*5.5)` **without rounding** (so size 3 is 16.5), walk speed `20+14*velocity_min`, chase speed `20+14*velocity_max`. Ordinary actors marked `stationary` have walk and chase speed 0. The source uses a one-based melee-odds mapping: `Fallen` maps to `aip[2]=50%`; the Zombie mapping falls back to 100%. Current size-2 Fallen and Zombie therefore have radius 11, with no integer rounding implied for other actor sizes. For the first staged ordinary encounter, `fallen1` uses its evidenced single-leader group override; subsequent packs and full director selection are not implied by it.

Timing facts include fractions and integer event frames, not just integer seconds:

- Fallen A1: 10 frames at 25 FPS, event frame 7; A2: 15 frames at 25 FPS, event frame 8.
- Zombie A1 and A2: 16 frames at 25 FPS, event frame 9.
- Sorceress NU/RN uses 16 directions. RN stride is 12.7 world units per loop; SC is a presentation `0.4`-second action, not a projectile/cooldown gate.
- Chilled actors' speed uses `1 + cold_effect/100` (`0.5` for these rows), with the chill expiry before actor movement in the tick phase.

The real metadata importer must verify these inputs, hashes, bounds and source build parts; no guessed stats, missing default frames or loose duplicate-key JSON parsing is accepted. Normal only; Nightmare/Hell are not being lumped into this table. Ordinary spawn director, full roster, props, scheduled uniques and in-window bosses remain future typed work, not silently omitted mechanics.

## Targeting and skills

Ordinary damaging skills acquire the nearest live, non-breakable, non-skipped, non-element-immune target with strict `distance² < 450²`. Equal distances retain stable entity/order identity. Actors spawn from this bounded encounter fixture at explicit coordinates or inferred positions; the complete source director is not silently approximated.

A cast originates at the hero point and aims at the target at cast time. Target acquisition is independent from facing animation. Starting at the normal beginning does **not** force a tick-2 cast: the source's initial offscreen spawn ring is normally beyond the target range, and this project's full director isn't ready yet. Tests either move toward real spawned/staged enemies or use an explicitly declared scenario position tick.

| Opening skill | Damage | Cooldown | Projectile |
| --- | ---: | ---: | --- |
| Fire Bolt | 21 fire | 0.85 s | speed 420, life 1.4 s, radius 5, first hit removes |
| Charged Bolt | 11 lightning per spark | 1.36 s | 5 sparks, speed 252, radius 4, life 2.744 s, fan ±0.6 rad; per-spark jitter uses named gameplay draws |
| Ice Bolt | 18 cold | 1.2 s | speed 320, life 1.4 s, radius 5, pierces once, then expires on second distinct hit; chill 1.2 s |

The existing generic cooldown algorithm applies one deterministic tick decrement, preserves the overshoot capped at a tick, then installs a successful base recharge. Ordinary Sorceress casts do not deduct from the class's level-1 display maximum mana of 35. Showing that mana displays a resource maximum, not an invented spell-cost pool; Energy Shield and later expenditures remain unimplemented.

Projectile creation runs in the skills phase before projectile updates in the same tick. At 30 Hz, each moves in two half steps, running the `<= (projectile radius + target radius)²` collision after each half move; lifetimes are integer bounded time units and expire before motion. Per-projectile hit identity sets are stable and deduplicated. Dead or breakable targets are not hit. New random draws are only consumed by the named gameplay mechanisms that need them; no accidental per-entity/style draws.

The authoritative deterministic angle, jitter, damage timing and fractional-time precision policy must be documented before committing exact projectile paths. Presentation may interpolate but no interpolation result can feed back to simulation.

## Ordered play-step pipeline

The executable implementation should expose/test phases, not delegate their order to Bevy scheduling:

1. Command intent, hero movement, facing and animation clocks.
2. Encounter actor updates in stable ID order: cooldown/timers, chase/walk, attack selection and contact/event-frame hit checks.
3. Hostile projectiles (unsupported until implemented explicitly).
4. Hero skills and casting, then presentation cast-action selection (no gameplay gate).
5. Friendly projectile movement/collision, damage and kill processing.
6. Stable-FIFO timers whose same-phase new entries defer to a later tick.
7. Pickups and XP/level accounting.
8. Stable removal/compaction and UI offer/resume/death state evaluation at end of tick.

At ordinary range for these two actors, melee charges require distance <= `11+12+6=29`; event-frame setback allowance is a future typed rule for the complete combat phase. Hero cards/level-up pause do not advance ticks, timers or RNG. Saving and UI publication happen only after all authoritative phases succeed; failure remains a complete, typed rollback, not a half-applied world change.

## Visible limitations in this increment

Unless implemented separately and covered: full spawn director and its RNG sequence, the rest of the Blood Moor roster, unique/boss scheduling, scenery/wall collision, actor separation and offscreen relocation, enemy attack-mode animation/damage timing, armor/hit rolls, monster/potion/gold/item drops, nonopening level-ups, equipment/meta-run save progression, storage/menus, pathfinding, other classes/acts and full effects remain unsupported. They must be explicit unsupported outcomes, not invented defaults.

A `synthetic` test fixture or precise encounter scenario should remain explicitly labelled synthetic. Source-derived behavior tests do not claim a legacy replay hash, compatibility service, first public game release or platform certification.
