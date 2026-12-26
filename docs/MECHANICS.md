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
