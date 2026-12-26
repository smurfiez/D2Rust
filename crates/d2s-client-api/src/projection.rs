//! Read-only projection adapters.
//!
//! A host adapter owns the authoritative controller and presents only a
//! read-only view implementing [`ReadOnlyProjectionView`]. The adapter maps
//! stable model entity keys to fresh monotonic presentation slots and produces
//! complete keyframes or canonical deltas. It never sees or exposes mutable
//! simulation state.

use core::fmt;
use std::collections::BTreeMap;

use crate::entity::{AnimError, AnimState, Appearance, EntityUpdate, PresentationEntity};
use crate::frame::{Delta, Keyframe};
use crate::geometry::{Facing, Position};
use crate::ids::{EntityIdError, GenerationId, PresentationEntityId, SlotAllocator};
use crate::ui::{UI_SCHEMA_VERSION, UiSchemaError, UiSnapshot};

/// Projection data for one authoritative entity, derived read-only from the
/// model/simulator view.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub struct ProjectedEntity {
    pub visual: crate::entity::VisualId,
    pub variant: u16,
    pub position: Position,
    pub facing: Facing,
    pub animation: AnimState,
}

impl ProjectedEntity {
    pub fn appearance(self) -> Appearance {
        Appearance::new(self.visual, self.variant)
    }

    pub fn validate(self) -> Result<(), AnimError> {
        self.animation.validate().map(|_| ())
    }
}

/// Read-only source view consumed by [`ProjectionAdapter`].
///
/// The source is visited once per frame in a read-only fashion. The adapter
/// sorts by `Key` for deterministic slot allocation and output order; duplicate
/// keys are rejected. Implementations are host-side wrappers over a read-only
/// model/simulator facade, never a mutable `Game` controller.
///
/// `Key` must be a stable authoritative entity identity: replacing an entity
/// must remove its old key (so the next spawn receives a fresh presentation
/// slot) rather than silently reusing a key for a different entity.
pub trait ReadOnlyProjectionView {
    type Key: Copy + Ord;

    fn visit_entities(&self, visit: &mut dyn FnMut(Self::Key, ProjectedEntity));
    fn ui_snapshot(&self) -> UiSnapshot;
}

/// Result of one projection reconciliation.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ProjectionOutput {
    Keyframe(Keyframe),
    Delta(Delta),
}

impl ProjectionOutput {
    pub fn is_keyframe(&self) -> bool {
        matches!(self, Self::Keyframe(_))
    }
}

/// Projection adapter errors. The adapter never emits guessed mechanics.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ProjectionError {
    DuplicateSourceKey,
    InvalidAnimation,
    UiSchema(UiSchemaError),
    UiRevisionRegressed {
        previous: u64,
        incoming: u64,
    },
    UiRevisionNotIncreased {
        previous: u64,
        incoming: u64,
    },
    UiRevisionWithoutScreenChange {
        previous: u64,
        incoming: u64,
    },
    GenerationNotIncreasing {
        current: GenerationId,
        requested: GenerationId,
    },
    EntityId(EntityIdError),
}

impl fmt::Display for ProjectionError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::DuplicateSourceKey => write!(f, "duplicate authoritative entity key"),
            Self::InvalidAnimation => write!(f, "projected entity has invalid animation"),
            Self::UiSchema(error) => write!(f, "{error}"),
            Self::UiRevisionRegressed { previous, incoming } => {
                write!(f, "UI revision regressed from {previous} to {incoming}")
            }
            Self::UiRevisionNotIncreased { previous, incoming } => write!(
                f,
                "UI screen changed with revision {incoming} not greater than {previous}"
            ),
            Self::UiRevisionWithoutScreenChange { previous, incoming } => write!(
                f,
                "UI revision changed from {previous} to {incoming} without a screen change"
            ),
            Self::GenerationNotIncreasing { current, requested } => write!(
                f,
                "projection generation must increase from {} to {}",
                current.0, requested.0
            ),
            Self::EntityId(error) => write!(f, "{error}"),
        }
    }
}

impl std::error::Error for ProjectionError {}

/// Stateful read-only projection adapter with monotonic slot allocation.
pub struct ProjectionAdapter<K: Copy + Ord> {
    generation: GenerationId,
    allocator: SlotAllocator,
    live: BTreeMap<K, PresentationEntityId>,
    presentation: BTreeMap<u32, PresentationEntity>,
    last_ui: Option<UiSnapshot>,
    initialized: bool,
}

impl<K: Copy + Ord> ProjectionAdapter<K> {
    pub fn new(generation: GenerationId) -> Self {
        Self {
            generation,
            allocator: SlotAllocator::new(generation),
            live: BTreeMap::new(),
            presentation: BTreeMap::new(),
            last_ui: None,
            initialized: false,
        }
    }

    pub fn generation(&self) -> GenerationId {
        self.generation
    }

    /// Reset to a strictly newer generation. The next reconciliation produces a
    /// full keyframe; old presentation identities are never reused in the new
    /// generation's slot sequence.
    pub fn reset_generation(
        &mut self,
        new_generation: GenerationId,
    ) -> Result<(), ProjectionError> {
        if new_generation <= self.generation {
            return Err(ProjectionError::GenerationNotIncreasing {
                current: self.generation,
                requested: new_generation,
            });
        }
        self.generation = new_generation;
        self.allocator = SlotAllocator::new(new_generation);
        self.live.clear();
        self.presentation.clear();
        self.last_ui = None;
        self.initialized = false;
        Ok(())
    }

    /// Reconcile a read-only view. `&view` is borrowed for the whole call; no
    /// mutable model or controller handle is accepted.
    pub fn reconcile_view<V: ReadOnlyProjectionView<Key = K>>(
        &mut self,
        view: &V,
    ) -> Result<ProjectionOutput, ProjectionError> {
        let mut entities = Vec::new();
        view.visit_entities(&mut |key, entity| entities.push((key, entity)));
        let ui = view.ui_snapshot();
        self.reconcile_snapshot(entities, ui)
    }

    /// Reconcile already projected values (useful for tests and event-driven
    /// host adapters).
    pub fn reconcile_snapshot(
        &mut self,
        entities: Vec<(K, ProjectedEntity)>,
        ui: UiSnapshot,
    ) -> Result<ProjectionOutput, ProjectionError> {
        ui.validate().map_err(ProjectionError::UiSchema)?;

        let mut sorted = BTreeMap::new();
        for (key, entity) in entities {
            entity
                .validate()
                .map_err(|_| ProjectionError::InvalidAnimation)?;
            if sorted.insert(key, entity).is_some() {
                return Err(ProjectionError::DuplicateSourceKey);
            }
        }

        if !self.initialized {
            let mut allocator = self.allocator.clone();
            let mut live = BTreeMap::new();
            let mut presentation = BTreeMap::new();
            for (key, projected) in &sorted {
                let id = allocator
                    .allocate(self.generation)
                    .map_err(ProjectionError::EntityId)?;
                let entity = materialize(id, *projected);
                live.insert(*key, id);
                presentation.insert(id.slot, entity);
            }
            let keyframe = Keyframe {
                entities: presentation.values().cloned().collect(),
                ui: ui.clone(),
            };
            self.allocator = allocator;
            self.live = live;
            self.presentation = presentation;
            self.last_ui = Some(ui);
            self.initialized = true;
            return Ok(ProjectionOutput::Keyframe(keyframe));
        }

        let previous_ui = self
            .last_ui
            .as_ref()
            .expect("initialized adapter has a previous UI snapshot");
        let ui_change = if ui == *previous_ui {
            None
        } else {
            if ui.revision < previous_ui.revision {
                return Err(ProjectionError::UiRevisionRegressed {
                    previous: previous_ui.revision,
                    incoming: ui.revision,
                });
            }
            if ui.screen == previous_ui.screen {
                return Err(ProjectionError::UiRevisionWithoutScreenChange {
                    previous: previous_ui.revision,
                    incoming: ui.revision,
                });
            }
            if ui.revision <= previous_ui.revision {
                return Err(ProjectionError::UiRevisionNotIncreased {
                    previous: previous_ui.revision,
                    incoming: ui.revision,
                });
            }
            Some(ui.clone())
        };

        let mut allocator = self.allocator.clone();
        let mut new_live = BTreeMap::new();
        let mut new_presentation = BTreeMap::new();
        let mut spawns = Vec::new();
        let mut updates = Vec::new();

        for (key, projected) in &sorted {
            if let Some(existing_id) = self.live.get(key) {
                let existing = self
                    .presentation
                    .get(&existing_id.slot)
                    .expect("live mappings always have presentation entities");
                let mut update = EntityUpdate::new(*existing_id);
                if existing.position != projected.position {
                    update.position = Some(projected.position);
                }
                if existing.facing != projected.facing {
                    update.facing = Some(projected.facing);
                }
                if existing.animation != projected.animation {
                    update.animation = Some(projected.animation);
                }
                let appearance = projected.appearance();
                if existing.appearance != appearance {
                    update.appearance = Some(appearance);
                }
                let updated = materialize(*existing_id, *projected);
                if update.has_facets() {
                    updates.push(update);
                }
                new_live.insert(*key, *existing_id);
                new_presentation.insert(existing_id.slot, updated);
            } else {
                let id = allocator
                    .allocate(self.generation)
                    .map_err(ProjectionError::EntityId)?;
                let entity = materialize(id, *projected);
                new_live.insert(*key, id);
                new_presentation.insert(id.slot, entity.clone());
                spawns.push(entity);
            }
        }

        let mut retired: Vec<PresentationEntityId> = self
            .live
            .iter()
            .filter(|(key, _)| !new_live.contains_key(key))
            .map(|(_, id)| *id)
            .collect();
        retired.sort_by_key(|id| id.slot);
        spawns.sort_by_key(|entity| entity.id.slot);
        updates.sort_by_key(|update| update.id.slot);

        self.allocator = allocator;
        self.live = new_live;
        self.presentation = new_presentation;
        if let Some(new_ui) = &ui_change {
            self.last_ui = Some(new_ui.clone());
        }

        Ok(ProjectionOutput::Delta(Delta {
            spawns,
            updates,
            retired,
            cosmetic_events: Vec::new(),
            ui: ui_change,
        }))
    }
}

fn materialize(id: PresentationEntityId, projected: ProjectedEntity) -> PresentationEntity {
    PresentationEntity {
        id,
        position: projected.position,
        facing: projected.facing,
        animation: projected.animation,
        appearance: Appearance::new(projected.visual, projected.variant),
    }
}

// Ensure UI_SCHEMA_VERSION stays documented through the adapter module.
#[allow(dead_code)]
const _: () = {
    let _ = UI_SCHEMA_VERSION;
};

#[cfg(test)]
mod tests {
    use super::*;
    use crate::entity::{AnimSemantic, VisualId};
    use crate::geometry::FixedCoord;
    use crate::ui::UiScreen;

    #[derive(Default)]
    struct TestView {
        entities: Vec<(u64, ProjectedEntity)>,
        ui: Option<UiSnapshot>,
    }

    impl ReadOnlyProjectionView for TestView {
        type Key = u64;

        fn visit_entities(&self, visit: &mut dyn FnMut(Self::Key, ProjectedEntity)) {
            for (key, entity) in &self.entities {
                visit(*key, *entity);
            }
        }

        fn ui_snapshot(&self) -> UiSnapshot {
            self.ui.clone().unwrap_or_else(|| UiSnapshot::none(0))
        }
    }

    fn projected(x: i32) -> ProjectedEntity {
        ProjectedEntity {
            visual: VisualId(1),
            variant: 0,
            position: Position::from_raw(x, 0),
            facing: Facing::EAST,
            animation: AnimState::new(AnimSemantic::Idle, 0, 1, 0, Some(10)),
        }
    }

    #[test]
    fn first_reconcile_is_complete_keyframe_and_slots_are_stable() {
        let mut adapter = ProjectionAdapter::<u64>::new(GenerationId(1));
        let view = TestView {
            entities: vec![(20, projected(2)), (10, projected(1))],
            ui: None,
        };
        let ProjectionOutput::Keyframe(keyframe) = adapter.reconcile_view(&view).unwrap() else {
            panic!("first reconciliation must be keyframe");
        };
        assert_eq!(keyframe.ui.screen, UiScreen::None);
        assert_eq!(keyframe.entities.len(), 2);
        // Sorted source key 10 allocated slot 0, key 20 allocated slot 1.
        assert_eq!(keyframe.entities[0].id.slot, 0);
        assert_eq!(keyframe.entities[1].id.slot, 1);

        let unchanged = adapter.reconcile_view(&view).unwrap();
        let ProjectionOutput::Delta(delta) = unchanged else {
            panic!("second reconciliation should be delta");
        };
        assert!(delta.is_empty());
        assert_eq!(delta.ui, None);
    }

    #[test]
    fn update_facets_retire_respawn_and_ui_rules() {
        let mut adapter = ProjectionAdapter::<u64>::new(GenerationId(1));
        let mut view = TestView {
            entities: vec![(1, projected(0)), (2, projected(5))],
            ui: None,
        };
        let ProjectionOutput::Keyframe(kf) = adapter.reconcile_view(&view).unwrap() else {
            panic!();
        };
        let retired_slot = kf.entities[1].id.slot;

        // Move key 1 only, retire key 2.
        view.entities = vec![(1, projected(7))];
        let ProjectionOutput::Delta(delta) = adapter.reconcile_view(&view).unwrap() else {
            panic!();
        };
        assert_eq!(delta.retired.len(), 1);
        assert_eq!(delta.retired[0].slot, retired_slot);
        assert_eq!(delta.updates.len(), 1);
        assert_eq!(delta.updates[0].position, Some(Position::from_raw(7, 0)));
        assert_eq!(delta.updates[0].facing, None);
        assert_eq!(delta.updates[0].animation, None);
        assert_eq!(delta.updates[0].appearance, None);

        // Return key 2: must get a fresh slot, never the retired slot.
        view.entities = vec![(1, projected(7)), (2, projected(5))];
        let ProjectionOutput::Delta(delta) = adapter.reconcile_view(&view).unwrap() else {
            panic!();
        };
        assert_eq!(delta.spawns.len(), 1);
        assert_ne!(delta.spawns[0].id.slot, retired_slot);
        assert!(delta.spawns[0].id.slot > kf.entities[1].id.slot);

        // UI change is a complete snapshot; unchanged is None.
        view.ui = Some(UiSnapshot::new(1, UiScreen::Pause));
        let ProjectionOutput::Delta(delta) = adapter.reconcile_view(&view).unwrap() else {
            panic!();
        };
        assert_eq!(
            delta.ui.as_ref().map(|ui| &ui.screen),
            Some(&UiScreen::Pause)
        );
        let ProjectionOutput::Delta(delta) = adapter.reconcile_view(&view).unwrap() else {
            panic!();
        };
        assert_eq!(delta.ui, None);

        // Revision without a screen change is rejected.
        view.ui = Some(UiSnapshot::new(2, UiScreen::Pause));
        assert_eq!(
            adapter.reconcile_view(&view),
            Err(ProjectionError::UiRevisionWithoutScreenChange {
                previous: 1,
                incoming: 2
            })
        );

        // Clearing to UiScreen::None is some(complete empty), distinct from unchanged.
        view.ui = Some(UiSnapshot::none(3));
        let ProjectionOutput::Delta(delta) = adapter.reconcile_view(&view).unwrap() else {
            panic!();
        };
        assert_eq!(delta.ui, Some(UiSnapshot::none(3)));
    }

    #[test]
    fn duplicate_source_keys_and_invalid_animation_leave_adapter_unchanged() {
        let mut adapter = ProjectionAdapter::<u64>::new(GenerationId(1));
        let bad = TestView {
            entities: vec![(1, projected(0)), (1, projected(1))],
            ui: None,
        };
        assert_eq!(
            adapter.reconcile_view(&bad),
            Err(ProjectionError::DuplicateSourceKey)
        );
        assert!(!adapter.initialized);

        let mut invalid = projected(0);
        invalid.animation.duration_ticks = Some(0);
        let bad_anim = TestView {
            entities: vec![(1, invalid)],
            ui: None,
        };
        assert_eq!(
            adapter.reconcile_view(&bad_anim),
            Err(ProjectionError::InvalidAnimation)
        );
    }

    #[test]
    fn generation_reset_requires_increasing_and_returns_fresh_keyframe() {
        let mut adapter = ProjectionAdapter::<u64>::new(GenerationId(1));
        let view = TestView {
            entities: vec![(1, projected(0))],
            ui: None,
        };
        assert!(matches!(
            adapter.reconcile_view(&view).unwrap(),
            ProjectionOutput::Keyframe(_)
        ));
        assert_eq!(
            adapter.reset_generation(GenerationId(1)),
            Err(ProjectionError::GenerationNotIncreasing {
                current: GenerationId(1),
                requested: GenerationId(1)
            })
        );
        adapter.reset_generation(GenerationId(2)).unwrap();
        let ProjectionOutput::Keyframe(keyframe) = adapter.reconcile_view(&view).unwrap() else {
            panic!("generation reset requires keyframe");
        };
        assert_eq!(keyframe.entities[0].id.generation, GenerationId(2));
        let _ = FixedCoord::ZERO;
    }
}
