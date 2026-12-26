//! Deterministic wrapping-32 RNG evidence from `/src/game/simRandom.ts`.
//!
//! This is implemented from the recorded source behavior (not by importing legacy code):
//!
//! - `SimRandom` uses mulberry32 with wrapping 32-bit state arithmetic:
//!   `state = (state + 0x6d2b79f5) >>> 0`, then the usual multiply/xor finalizer.
//! - `mix` is murmur3's fmix32 finalizer.
//! - `apart(salt)` derives a separate seed from the original run seed and the salt without
//!   touching the main stream: `new SimRandom(mix(seed ^ mix(salt)))`.
//! - `actBegan(act, given)` reseeds the main stream from the run seed (or `given`), `act`, and how
//!   many times that act has begun before, using the recorded nested mix.
//!
//! Named streams track their name, seed, current state and draw count for reproducible cases.
//! Item save ids use salt `0x1d5eed`; Shattered Light uses salt `5951975` (`0x5ad1e7`). The
//! Shattered Light apart source consumes one `roll_seed` draw at construction (draw count 1) to
//! produce the persisted plan seed (`Game.newWorld` `world.light`), which is distinct from the
//! apart source's own derived seed. Cosmetic randomness is separate and is never part of
//! authoritative state.

use std::collections::BTreeMap;
use std::fmt;

use serde::de::Error as DeError;
use serde::{Deserialize, Deserializer, Serialize, Serializer};

use crate::ids::MAX_SAFE_INTEGER;

/// Item save-id stream salt (`ID_SALT` in `/src/game/simRandom.ts`, `1924845` / `0x1d5eed`).
pub const ITEM_ID_SALT: u32 = 0x001d_5eed;

/// Shattered Light seed stream salt (`0x5ad1e7` in `/src/game/Game.ts`, decimal `5951975`).
pub const SHATTERED_LIGHT_SALT: u32 = 5_951_975;

/// Roll a 32-bit seed from one draw, matching `rollSeed` in `/src/game/shards.ts`:
/// `Math.floor(random() * 2**32) >>> 0`. Consumes exactly one draw from `random`.
///
/// In the reference, `Game.newWorld` does `light: rollSeed(random.apart(0x5ad1e7))`: the apart
/// generator is created from the run seed and salt, then immediately consumed once to produce the
/// persisted Shattered Light plan seed. The apart source's own derived seed is therefore not the
/// final light seed.
pub fn roll_seed(random: &mut SimRandom) -> u32 {
    // raw / 2^32 * 2^32 is exact in binary64 for every 32-bit raw value, so this is identical
    // to `Math.floor(random() * 2 ** 32) >>> 0` with no rounding difference.
    (random.next_f64() * 4_294_967_296.0).floor() as u32
}

/// Named authoritative stream identity.
#[derive(Copy, Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum StreamId {
    /// Ordinary gameplay (`simRandom()` in the reference).
    Gameplay,
    /// Item save ids (`idRandom()`), salted apart from the run's numbers.
    ItemIds,
    /// Shattered Light's seed, salted apart from ordinary gameplay.
    ShatteredLight,
}

impl StreamId {
    pub const ALL: [StreamId; 3] = [
        StreamId::Gameplay,
        StreamId::ItemIds,
        StreamId::ShatteredLight,
    ];

    pub const fn name(self) -> &'static str {
        match self {
            StreamId::Gameplay => "gameplay",
            StreamId::ItemIds => "item_id",
            StreamId::ShatteredLight => "shattered_light",
        }
    }

    /// Salt used by `apart` for a derived stream; gameplay is the root stream and has none.
    pub const fn salt(self) -> Option<u32> {
        match self {
            StreamId::Gameplay => None,
            StreamId::ItemIds => Some(ITEM_ID_SALT),
            StreamId::ShatteredLight => Some(SHATTERED_LIGHT_SALT),
        }
    }
}

/// Murmur3 fmix32 finalizer using wrapping 32-bit arithmetic.
pub const fn mix32(mut h: u32) -> u32 {
    h ^= h >> 16;
    h = h.wrapping_mul(2_246_822_507);
    h ^= h >> 13;
    h = h.wrapping_mul(3_266_489_909);
    h ^ (h >> 16)
}

/// Wrapping 32-bit mulberry32 generator with seed, state and draw bookkeeping.
///
/// `draws` is a serialized payload counter and is validated against the canonical safe-integer
/// bound on deserialization/serialization (and in `RngStreams::validate_saved`), never silently
/// truncated or wrapped.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SimRandom {
    seed: u32,
    state: u32,
    begun: BTreeMap<u32, u32>,
    draws: u64,
}

impl Serialize for SimRandom {
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: Serializer,
    {
        if self.draws > MAX_SAFE_INTEGER {
            return Err(<S::Error as serde::ser::Error>::custom(
                "RNG draw counter exceeds the exact safe-integer bound",
            ));
        }
        use serde::ser::SerializeStruct;
        let mut state = serializer.serialize_struct("SimRandom", 4)?;
        state.serialize_field("seed", &self.seed)?;
        state.serialize_field("state", &self.state)?;
        state.serialize_field("begun", &self.begun)?;
        state.serialize_field("draws", &self.draws)?;
        state.end()
    }
}

impl<'de> Deserialize<'de> for SimRandom {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        #[derive(Deserialize)]
        #[serde(deny_unknown_fields)]
        struct RawSimRandom {
            seed: u32,
            state: u32,
            begun: BTreeMap<u32, u32>,
            draws: u64,
        }
        let raw = RawSimRandom::deserialize(deserializer)?;
        if raw.draws > MAX_SAFE_INTEGER {
            return Err(D::Error::custom(
                "RNG draw counter exceeds the exact safe-integer bound",
            ));
        }
        Ok(SimRandom {
            seed: raw.seed,
            state: raw.state,
            begun: raw.begun,
            draws: raw.draws,
        })
    }
}

impl SimRandom {
    /// Construct from an explicit 32-bit seed.
    pub fn new(seed: u32) -> SimRandom {
        SimRandom {
            seed,
            state: seed,
            begun: BTreeMap::new(),
            draws: 0,
        }
    }

    /// Original run seed (unchanged by draws and `act_began`, matching the reference `seed` field).
    pub const fn seed(&self) -> u32 {
        self.seed
    }

    /// Current wrapping 32-bit state.
    pub const fn state(&self) -> u32 {
        self.state
    }

    /// Total draws made by this generator since construction (diagnostic/repro bookkeeping).
    pub const fn draw_count(&self) -> u64 {
        self.draws
    }

    /// How many times each act has begun on this generator, in stable act order.
    pub fn act_begins(&self) -> &BTreeMap<u32, u32> {
        &self.begun
    }

    /// One mulberry32 draw as an exact `u32` in `[0, 2^32)`.
    ///
    /// Reference `next()` returns `raw / 4294967296`; exposing the raw value makes vectors exact.
    pub fn next_raw(&mut self) -> u32 {
        self.state = self.state.wrapping_add(0x6d2b_79f5);
        let mut t = self.state;
        t = (t ^ (t >> 15)).wrapping_mul(t | 1);
        t ^= t.wrapping_add((t ^ (t >> 7)).wrapping_mul(t | 61));
        self.draws = self.draws.saturating_add(1);
        t ^ (t >> 14)
    }

    /// One draw in `[0, 1)`, matching the reference `next()` return value.
    pub fn next_f64(&mut self) -> f64 {
        f64::from(self.next_raw()) / 4_294_967_296.0
    }

    /// A separate generator seeded from the original run seed and `salt`, without drawing from or
    /// altering this stream. Matches `SimRandom.apart(salt)` in the reference.
    pub fn apart(&self, salt: u32) -> SimRandom {
        SimRandom::new(mix32(self.seed ^ mix32(salt)))
    }

    /// Derive a separate generator from an explicit run seed and salt. Equivalent to
    /// `SimRandom::new(seed).apart(salt)`.
    pub fn apart_from(seed: u32, salt: u32) -> SimRandom {
        SimRandom::new(mix32(seed ^ mix32(salt)))
    }

    /// Begin an act: reseed the stream from the run seed (or an explicit `given` act seed), `act`,
    /// and the count of prior beginnings of that act. Increments the act count.
    ///
    /// Exact expression from `/src/game/simRandom.ts`:
    /// `mix(from ^ mix(imul(act + 1, 2654435761) ^ mix(imul(times + 1, 2146121005))))`.
    /// Does not reset draw bookkeeping.
    pub fn act_began(&mut self, act: u32, given: Option<u32>) {
        let times = *self.begun.get(&act).unwrap_or(&0);
        self.begun.insert(act, times.saturating_add(1));
        let from = given.unwrap_or(self.seed);
        let act_part = (act.wrapping_add(1)).wrapping_mul(2_654_435_761);
        let times_part = (times.wrapping_add(1)).wrapping_mul(2_146_121_005);
        self.state = mix32(from ^ mix32(act_part ^ mix32(times_part)));
    }
}

/// Snapshot of a named stream for read-only presentation/tests/save metadata.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StreamSnapshot {
    pub name: &'static str,
    pub salt: Option<u32>,
    /// Generator's own seed (for an `apart` source, the mixed source seed).
    pub seed: u32,
    pub state: u32,
    pub draws: u64,
    /// For `shattered_light`, the plan seed rolled by consuming the source's one `roll_seed`
    /// draw (`Game.newWorld` `world.light`). `None` for other streams.
    pub rolled_seed: Option<u32>,
}

/// Named authoritative RNG streams owned by the world/controller.
///
/// `gameplay` is the `simRandom()` stream. `item_id` is derived once from the original run seed
/// via `apart(ID_SALT)`, so item id draws never advance ordinary gameplay. `shattered_light` keeps
/// the apart source **after its one `roll_seed` draw** (draw count 1 at construction) for
/// evidence/reproduction, while `shattered_light_plan_seed` stores the rolled `world.light` seed
/// (`0xd152c60c` for run seed `0x12345678`). The source's own derived seed (`0xe3adfca2`) is not
/// the final light seed. Later `draw_shattered_light` calls only advance the evidence source; no
/// gameplay rule in this prototype consumes them.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RngStreams {
    run_seed: u32,
    gameplay: SimRandom,
    item_ids: SimRandom,
    shattered_light: SimRandom,
    shattered_light_plan_seed: u32,
}

impl RngStreams {
    /// Construct the run's named streams from an explicit run seed.
    pub fn new(run_seed: u32) -> RngStreams {
        let gameplay = SimRandom::new(run_seed);
        let item_ids = SimRandom::apart_from(run_seed, ITEM_ID_SALT);
        let mut shattered_light = SimRandom::apart_from(run_seed, SHATTERED_LIGHT_SALT);
        let shattered_light_plan_seed = roll_seed(&mut shattered_light);
        RngStreams {
            run_seed,
            gameplay,
            item_ids,
            shattered_light,
            shattered_light_plan_seed,
        }
    }

    /// Original run seed.
    pub const fn run_seed(&self) -> u32 {
        self.run_seed
    }

    /// Read-only access to the gameplay generator.
    pub const fn gameplay(&self) -> &SimRandom {
        &self.gameplay
    }

    /// Read-only access to the item id generator.
    pub const fn item_ids(&self) -> &SimRandom {
        &self.item_ids
    }

    /// Read-only access to the Shattered Light apart source generator (after its initial
    /// `roll_seed` draw).
    pub const fn shattered_light(&self) -> &SimRandom {
        &self.shattered_light
    }

    /// The rolled Shattered Light plan seed (`world.light`), produced by the one initial
    /// `roll_seed` draw from the apart source.
    pub const fn shattered_light_plan_seed(&self) -> u32 {
        self.shattered_light_plan_seed
    }

    /// Alias naming the rolled light seed explicitly.
    pub const fn rolled_shattered_light_seed(&self) -> u32 {
        self.shattered_light_plan_seed
    }

    /// Crate-internal mutable access for controller mechanics (opening card draws, etc.).
    pub(crate) fn gameplay_mut(&mut self) -> &mut SimRandom {
        &mut self.gameplay
    }

    /// Draw from the named stream. Selecting an unknown name is a typed error.
    pub fn draw(&mut self, id: StreamId) -> f64 {
        match id {
            StreamId::Gameplay => self.gameplay.next_f64(),
            StreamId::ItemIds => self.item_ids.next_f64(),
            StreamId::ShatteredLight => self.shattered_light.next_f64(),
        }
    }

    /// Draw from ordinary gameplay (`simRandom()`).
    pub fn draw_gameplay(&mut self) -> f64 {
        self.draw(StreamId::Gameplay)
    }

    /// Draw an item save id number (`idRandom()`), isolated from gameplay.
    pub fn draw_item_id(&mut self) -> f64 {
        self.draw(StreamId::ItemIds)
    }

    /// Draw the Shattered Light's separate stream.
    pub fn draw_shattered_light(&mut self) -> f64 {
        self.draw(StreamId::ShatteredLight)
    }

    /// Begin an act on the gameplay stream. Special-purpose streams stay derived from the run
    /// seed unchanged (matching `useSimRandom` installing `ids = random.apart(ID_SALT)` once).
    pub fn act_began(&mut self, act: u32, given: Option<u32>) {
        self.gameplay.act_began(act, given);
    }

    /// Ordered snapshots of all named streams (gameplay, item_id, shattered_light).
    pub fn snapshots(&self) -> [StreamSnapshot; 3] {
        let snap = |name_id: StreamId, rng: &SimRandom, rolled_seed: Option<u32>| StreamSnapshot {
            name: name_id.name(),
            salt: name_id.salt(),
            seed: rng.seed(),
            state: rng.state(),
            draws: rng.draw_count(),
            rolled_seed,
        };
        [
            snap(StreamId::Gameplay, &self.gameplay, None),
            snap(StreamId::ItemIds, &self.item_ids, None),
            snap(
                StreamId::ShatteredLight,
                &self.shattered_light,
                Some(self.shattered_light_plan_seed),
            ),
        ]
    }

    /// Look up a snapshot by stream name.
    pub fn snapshot(&self, id: StreamId) -> StreamSnapshot {
        let rng = match id {
            StreamId::Gameplay => &self.gameplay,
            StreamId::ItemIds => &self.item_ids,
            StreamId::ShatteredLight => &self.shattered_light,
        };
        StreamSnapshot {
            name: id.name(),
            salt: id.salt(),
            seed: rng.seed(),
            state: rng.state(),
            draws: rng.draw_count(),
            rolled_seed: match id {
                StreamId::ShatteredLight => Some(self.shattered_light_plan_seed),
                StreamId::Gameplay | StreamId::ItemIds => None,
            },
        }
    }

    #[cfg(test)]
    pub(crate) fn tamper_item_seed_for_test(&mut self) {
        self.item_ids = SimRandom::new(self.item_ids.seed() ^ 1);
    }

    #[cfg(test)]
    pub(crate) fn tamper_light_plan_seed_for_test(&mut self) {
        self.shattered_light_plan_seed ^= 1;
    }

    /// Validate that a restored stream set preserves the required salt derivations from its
    /// original run seed. States/draw counts/begun maps are preserved as saved.
    pub fn validate_saved(&self) -> Result<(), RngError> {
        for (stream, draws) in [
            (StreamId::Gameplay, self.gameplay.draw_count()),
            (StreamId::ItemIds, self.item_ids.draw_count()),
            (StreamId::ShatteredLight, self.shattered_light.draw_count()),
        ] {
            if draws > MAX_SAFE_INTEGER {
                return Err(RngError::CounterOutOfBounds {
                    stream: stream.name(),
                });
            }
        }
        if self.gameplay.seed() != self.run_seed {
            return Err(RngError::SeedMismatch {
                stream: StreamId::Gameplay.name(),
            });
        }
        if self.item_ids.seed() != SimRandom::apart_from(self.run_seed, ITEM_ID_SALT).seed() {
            return Err(RngError::SeedMismatch {
                stream: StreamId::ItemIds.name(),
            });
        }
        let mut expected_light_source = SimRandom::apart_from(self.run_seed, SHATTERED_LIGHT_SALT);
        let expected_light_seed = roll_seed(&mut expected_light_source);
        if self.shattered_light.seed() != expected_light_source.seed() {
            return Err(RngError::SeedMismatch {
                stream: StreamId::ShatteredLight.name(),
            });
        }
        if self.shattered_light_plan_seed != expected_light_seed {
            return Err(RngError::SeedMismatch {
                stream: "shattered_light_plan_seed",
            });
        }
        if self.shattered_light.draw_count() < 1 {
            return Err(RngError::SeedMismatch {
                stream: "shattered_light_draw_count",
            });
        }
        Ok(())
    }

    /// Total gameplay draws (convenience for evidence tests).
    pub const fn gameplay_draws(&self) -> u64 {
        self.gameplay.draw_count()
    }
}

/// Presentation-only random generator stand-in, intentionally kept outside `Game` and saves.
///
/// In the reference, cosmetic randomness is `Math.random()` (`cosmeticRandom.ts`) and never feeds
/// gameplay. This small non-authoritative generator exists only so tests can demonstrate that
/// arbitrary cosmetic draw volume cannot shift authoritative streams or state. It must never be
/// added to authoritative state or seeded from the run seed as part of gameplay.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CosmeticRng {
    state: u64,
}

impl CosmeticRng {
    /// Construct an independent cosmetic generator from a host-local seed (not the run seed).
    pub const fn new(host_seed: u64) -> CosmeticRng {
        CosmeticRng { state: host_seed }
    }

    /// One presentation-only draw in `[0, 1)` using splitmix64.
    pub fn next_f64(&mut self) -> f64 {
        self.state = self.state.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut z = self.state;
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        z ^= z >> 31;
        // Top 53 bits give an exact [0, 1) f64.
        (z >> 11) as f64 / 9_007_199_254_740_992.0
    }
}

/// RNG save-integrity errors.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RngError {
    /// A saved named stream's seed does not match its required derivation from the run seed/salt.
    SeedMismatch { stream: &'static str },
    /// A saved named stream counter exceeds the exact safe-integer bound.
    CounterOutOfBounds { stream: &'static str },
}

impl fmt::Display for RngError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            RngError::SeedMismatch { stream } => {
                write!(
                    f,
                    "saved RNG stream {stream} seed does not match its derivation"
                )
            }
            RngError::CounterOutOfBounds { stream } => {
                write!(
                    f,
                    "saved RNG stream {stream} draw counter exceeds the exact safe-integer bound"
                )
            }
        }
    }
}

impl std::error::Error for RngError {}

#[cfg(test)]
mod tests {
    use super::*;

    fn assert_raw_sequence(seed: u32, expected: &[u32]) {
        let mut rng = SimRandom::new(seed);
        for (i, want) in expected.iter().enumerate() {
            let got = rng.next_raw();
            assert_eq!(got, *want, "seed {seed} raw draw {i}");
        }
        // Reference next() returns raw / 2^32; verify the float conversion is the same arithmetic.
        assert_eq!(
            SimRandom::new(seed).next_f64(),
            f64::from(expected[0]) / 4_294_967_296.0
        );
    }

    #[test]
    fn mulberry32_reference_vectors_match_recorded_evidence() {
        // Vectors generated from the recorded /src/game/simRandom.ts formula:
        // state = (state + 0x6d2b79f5) >>> 0; mulberry32 finalizer on state.
        assert_raw_sequence(
            0,
            &[
                0x4434_b462,
                0x0015_9c37,
                0x3928_5b08,
                0x256d_8104,
                0x77a2_cbd4,
            ],
        );
        assert_raw_sequence(
            1,
            &[
                0xa087_eaf3,
                0x00b3_49c9,
                0x8706_c4eb,
                0xfb26_27fd,
                0xf7e7_9d2b,
            ],
        );
        assert_raw_sequence(
            123_456_789,
            &[
                0x41fe_92fe,
                0xf884_8567,
                0xc90b_41ba,
                0x34c7_33b0,
                0x4d96_1e85,
            ],
        );
        assert_raw_sequence(
            0xdead_beef,
            &[
                0xf0fd_995a,
                0x4466_f0cf,
                0xc5a3_fa66,
                0x5bb0_6c70,
                0x79bd_1972,
            ],
        );
    }

    #[test]
    fn draw_count_tracks_each_draw_including_one_element_candidate_draws() {
        let mut rng = SimRandom::new(0);
        assert_eq!(rng.draw_count(), 0);
        let _ = rng.next_raw();
        let _ = rng.next_f64();
        assert_eq!(rng.draw_count(), 2);
        assert_eq!(rng.state(), 0xda56_f3ea);
    }

    #[test]
    fn mix_matches_fmix32_vectors() {
        assert_eq!(mix32(0), 0);
        assert_eq!(mix32(0xffff_ffff), 0x81f1_6f39);
        assert_eq!(mix32(0x1234_5678), 0xe37c_d1bc);
    }

    #[test]
    fn item_id_stream_uses_0x1d5eed_salt_and_is_isolated_from_gameplay() {
        let run_seed = 0x1234_5678;
        assert_eq!(ITEM_ID_SALT, 0x001d_5eed);
        assert_eq!(ITEM_ID_SALT, 1_924_845);
        assert_eq!(SHATTERED_LIGHT_SALT, 5_951_975);

        // Reference evidence: new SimRandom(mix(seed ^ mix(salt))) with seed=0x12345678.
        let expected_item_seed = 0xe4c3_a633;
        let expected_item_first = [0xbcd7_daf6_u32, 0x5097_edef, 0x07a2_f3f4];
        let streams = RngStreams::new(run_seed);
        assert_eq!(streams.item_ids().seed(), expected_item_seed);
        assert_eq!(streams.snapshot(StreamId::ItemIds).name, "item_id");
        assert_eq!(streams.snapshot(StreamId::ItemIds).salt, Some(0x001d_5eed));
        let mut ids = streams.item_ids().clone();
        for want in expected_item_first {
            assert_eq!(ids.next_raw(), want);
        }
        // Shattered Light apart source seed is 0xe3adfca2; its one roll_seed draw yields
        // 0xd152c60c as the persisted plan seed (`world.light`), and the source has draw count 1.
        assert_eq!(streams.shattered_light().seed(), 0xe3ad_fca2);
        assert_eq!(streams.shattered_light_plan_seed(), 0xd152_c60c);
        assert_eq!(streams.snapshot(StreamId::ShatteredLight).draws, 1);
        assert_eq!(
            streams.snapshot(StreamId::ShatteredLight).rolled_seed,
            Some(0xd152_c60c)
        );

        // Drawing item ids must not move gameplay's state or draw count.
        let mut streams = RngStreams::new(run_seed);
        let before_gameplay = streams.snapshot(StreamId::Gameplay);
        for _ in 0..100 {
            let _ = streams.draw_item_id();
        }
        let _ = streams.draw_shattered_light();
        let _ = streams.draw_shattered_light();
        assert_eq!(streams.snapshot(StreamId::Gameplay), before_gameplay);
        assert_eq!(streams.snapshot(StreamId::ItemIds).draws, 100);
        // Shattered Light source starts with its one roll_seed draw (draws=1), then two more.
        assert_eq!(streams.snapshot(StreamId::ShatteredLight).draws, 3);
        assert_eq!(streams.shattered_light_plan_seed(), 0xd152_c60c);

        // Ordinary gameplay draws do not alter the item-id stream either.
        let item_before = streams.snapshot(StreamId::ItemIds);
        let _ = streams.draw_gameplay();
        let _ = streams.draw_gameplay();
        assert_eq!(streams.snapshot(StreamId::ItemIds), item_before);
        assert_eq!(streams.snapshot(StreamId::Gameplay).draws, 2);
    }

    #[test]
    fn shattered_light_roll_seed_consumes_one_draw_from_apart_source() {
        let run_seed = 0x1234_5678;
        let mut source = SimRandom::apart_from(run_seed, SHATTERED_LIGHT_SALT);
        assert_eq!(source.seed(), 0xe3ad_fca2);
        assert_eq!(source.draw_count(), 0);
        assert_eq!(source.state(), 0xe3ad_fca2);
        // Direct reference rollSeed: floor(random() * 2**32) >>> 0; consumes one draw.
        let rolled = roll_seed(&mut source);
        assert_eq!(rolled, 0xd152_c60c);
        assert_eq!(source.draw_count(), 1);
        assert_eq!(source.state(), 0xe3ad_fca2_u32.wrapping_add(0x6d2b_79f5));
        // The next draw from the source uses the advanced state (not the initial seed).
        let next_raw = source.next_raw();
        assert_eq!(source.draw_count(), 2);
        assert_eq!(next_raw, 0xbea8_606b);
        // RngStreams stores both the advanced source and the rolled plan seed, and does not
        // touch gameplay/RNG draws while rolling the light seed.
        let streams = RngStreams::new(run_seed);
        assert_eq!(streams.shattered_light_plan_seed(), rolled);
        assert_eq!(streams.shattered_light().draw_count(), 1);
        assert_eq!(
            streams.shattered_light().state(),
            source.state().wrapping_sub(0x6d2b_79f5)
        );
        assert_eq!(streams.gameplay_draws(), 0);
        assert_eq!(streams.snapshot(StreamId::ItemIds).draws, 0);
        // Item ID salt and stream are unaffected by light seed rolling.
        let mut item_source = SimRandom::apart_from(run_seed, ITEM_ID_SALT);
        assert_eq!(item_source.seed(), 0xe4c3_a633);
        assert_eq!(item_source.next_raw(), 0xbcd7_daf6);
    }

    #[test]
    fn act_began_vectors_and_begin_counts() {
        let seed = 0x1234_5678;
        // First begin of each act, run seed only (generated from the reference actBegan expression).
        for (act, expected_first_raw) in [
            (0u32, 0x9c68_d037u32),
            (1, 0x6140_b347),
            (2, 0x066c_4458),
            (5, 0xb362_071e),
        ] {
            let mut rng = SimRandom::new(seed);
            rng.act_began(act, None);
            assert_eq!(rng.next_raw(), expected_first_raw, "act {act}");
        }

        // Second beginning of act 0 / act 1 uses times=1 in the nested mix.
        let mut rng = SimRandom::new(seed);
        rng.act_began(0, None);
        let first = rng.next_raw();
        assert_eq!(first, 0x9c68_d037);
        rng.act_began(0, None);
        assert_eq!(rng.next_raw(), 0xe1b0_6614);
        assert_eq!(rng.act_begins().get(&0), Some(&2));

        let mut rng = SimRandom::new(seed);
        rng.act_began(1, None);
        rng.act_began(1, None);
        assert_eq!(rng.next_raw(), 0x242c_9fba);

        // Explicit `given` act seed replaces the run seed for the derivation.
        let mut rng = SimRandom::new(seed);
        rng.act_began(0, Some(0xabcd_ef01));
        assert_eq!(rng.next_raw(), 0x4441_6c03);
        rng.act_began(0, Some(0xabcd_ef01));
        assert_eq!(rng.next_raw(), 0xf58c_3f8f);
    }

    #[test]
    fn act_began_does_not_reseed_special_streams() {
        let mut streams = RngStreams::new(0x1234_5678);
        let item_before = streams.snapshot(StreamId::ItemIds);
        let light_before = streams.snapshot(StreamId::ShatteredLight);
        let _ = streams.draw_gameplay();
        streams.act_began(1, None);
        assert_eq!(streams.snapshot(StreamId::ItemIds), item_before);
        assert_eq!(streams.snapshot(StreamId::ShatteredLight), light_before);
        assert_eq!(streams.gameplay().seed(), 0x1234_5678);
        assert_eq!(streams.snapshot(StreamId::Gameplay).draws, 1);
    }

    #[test]
    fn cosmetic_rng_is_separate_and_cannot_shift_normal_streams() {
        let mut streams = RngStreams::new(0x1234_5678);
        let before = streams.snapshots();
        let mut cosmetic = CosmeticRng::new(0xc0ff_ee11);
        for _ in 0..10_000 {
            let v = cosmetic.next_f64();
            assert!((0.0..1.0).contains(&v));
        }
        assert_eq!(streams.snapshots(), before);
        let _ = streams.draw_gameplay();
        assert_eq!(streams.snapshot(StreamId::Gameplay).draws, 1);
    }
}
