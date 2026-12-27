//! Deterministic frame payload digest.

use core::fmt;

use crate::entity::{ClientAnimation, EntityUpdate, PresentationEntity, PresentationEvent};
use crate::frame::{Delta, Frame, FrameBody, FrameHeader, Keyframe};
use crate::ids::PresentationEntityId;
use crate::sha256::sha256;
use crate::ui::{CardOfferUi, HudUi, UiScreen, UiSnapshot};

/// SHA-256 result of the schema version plus every structured frame field.
#[derive(Copy, Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct PayloadDigest([u8; 32]);

impl PayloadDigest {
    pub const fn from_bytes(bytes: [u8; 32]) -> Self {
        Self(bytes)
    }

    pub const fn as_bytes(&self) -> &[u8; 32] {
        &self.0
    }

    pub fn to_hex(self) -> String {
        let mut out = String::with_capacity(64);
        for byte in self.0 {
            use core::fmt::Write;
            let _ = write!(&mut out, "{byte:02x}");
        }
        out
    }

    pub fn of_frame(frame: &Frame) -> Self {
        let mut writer = Encoder::default();
        encode_frame(&mut writer, frame);
        Self(sha256(&writer.bytes))
    }
}

impl fmt::Display for PayloadDigest {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.to_hex())
    }
}

#[derive(Default)]
struct Encoder {
    bytes: Vec<u8>,
}

impl Encoder {
    fn u8(&mut self, value: u8) {
        self.bytes.push(value);
    }

    fn u16(&mut self, value: u16) {
        self.bytes.extend_from_slice(&value.to_le_bytes());
    }

    fn u32(&mut self, value: u32) {
        self.bytes.extend_from_slice(&value.to_le_bytes());
    }

    fn i32(&mut self, value: i32) {
        self.bytes.extend_from_slice(&value.to_le_bytes());
    }

    fn u64(&mut self, value: u64) {
        self.bytes.extend_from_slice(&value.to_le_bytes());
    }

    fn len(&mut self, len: usize) {
        // A fixed-width count keeps the encoding unambiguous.
        self.u64(len as u64);
    }
}

fn encode_frame(out: &mut Encoder, frame: &Frame) {
    out.u16(frame.header.schema);
    encode_header(out, &frame.header);
    match &frame.body {
        FrameBody::Keyframe(keyframe) => {
            out.u8(0);
            encode_keyframe(out, keyframe);
        }
        FrameBody::Delta(delta) => {
            out.u8(1);
            encode_delta(out, delta);
        }
    }
}

fn encode_header(out: &mut Encoder, header: &FrameHeader) {
    encode_snapshot_id(out, header.snapshot);
    match header.base {
        Some(base) => {
            out.u8(1);
            encode_snapshot_id(out, base);
        }
        None => out.u8(0),
    }
    out.u64(header.tick.0);
    out.u32(header.tick_duration.numerator);
    out.u32(header.tick_duration.denominator);
}

fn encode_snapshot_id(out: &mut Encoder, id: crate::ids::SnapshotId) {
    out.u64(id.session.0);
    out.u32(id.generation.0);
    out.u64(id.seq);
}

fn encode_entity_id(out: &mut Encoder, id: PresentationEntityId) {
    out.u32(id.slot);
    out.u32(id.generation.0);
}

fn encode_keyframe(out: &mut Encoder, keyframe: &Keyframe) {
    out.len(keyframe.entities.len());
    for entity in &keyframe.entities {
        encode_entity(out, entity);
    }
    encode_ui(out, &keyframe.ui);
    out.len(keyframe.cosmetic_events.len());
    for event in &keyframe.cosmetic_events {
        encode_event(out, event);
    }
}

fn encode_entity(out: &mut Encoder, entity: &PresentationEntity) {
    encode_entity_id(out, entity.id);
    out.i32(entity.position.x.raw());
    out.i32(entity.position.y.raw());
    out.i32(entity.facing.x().raw());
    out.i32(entity.facing.y().raw());
    encode_animation(out, &entity.animation);
    out.u32(entity.appearance.visual.0);
    out.u16(entity.appearance.variant);
}

fn encode_animation(out: &mut Encoder, animation: &ClientAnimation) {
    // Delegates to the single canonical encoding: an availability tag first,
    // then the complete known AnimState fields, the unavailable reason
    // discriminant, or the full source-timed attack metadata. This version of
    // the protocol intentionally changes every frame digest instead of reusing
    // an older schema's body bytes.
    animation.encode_canonical(&mut out.bytes);
}

fn encode_delta(out: &mut Encoder, delta: &Delta) {
    out.len(delta.spawns.len());
    for spawn in &delta.spawns {
        encode_entity(out, spawn);
    }
    out.len(delta.updates.len());
    for update in &delta.updates {
        encode_update(out, update);
    }
    out.len(delta.retired.len());
    for retired in &delta.retired {
        encode_entity_id(out, *retired);
    }
    out.len(delta.cosmetic_events.len());
    for event in &delta.cosmetic_events {
        encode_event(out, event);
    }
    match &delta.ui {
        Some(ui) => {
            out.u8(1);
            encode_ui(out, ui);
        }
        None => out.u8(0),
    }
}

fn encode_update(out: &mut Encoder, update: &EntityUpdate) {
    encode_entity_id(out, update.id);
    let mut mask = 0u8;
    if update.position.is_some() {
        mask |= 1 << 0;
    }
    if update.facing.is_some() {
        mask |= 1 << 1;
    }
    if update.animation.is_some() {
        mask |= 1 << 2;
    }
    if update.appearance.is_some() {
        mask |= 1 << 3;
    }
    out.u8(mask);
    if let Some(position) = update.position {
        out.i32(position.x.raw());
        out.i32(position.y.raw());
    }
    if let Some(facing) = update.facing {
        out.i32(facing.x().raw());
        out.i32(facing.y().raw());
    }
    if let Some(animation) = update.animation {
        encode_animation(out, &animation);
    }
    if let Some(appearance) = update.appearance {
        out.u32(appearance.visual.0);
        out.u16(appearance.variant);
    }
}

fn encode_event(out: &mut Encoder, event: &PresentationEvent) {
    match event {
        PresentationEvent::Effect {
            visual,
            variant,
            position,
        } => {
            out.u8(0);
            out.u32(visual.0);
            out.u16(*variant);
            out.i32(position.x.raw());
            out.i32(position.y.raw());
        }
        PresentationEvent::Sound {
            sound,
            variant,
            position,
        } => {
            out.u8(1);
            out.u32(sound.0);
            out.u16(*variant);
            match position {
                Some(position) => {
                    out.u8(1);
                    out.i32(position.x.raw());
                    out.i32(position.y.raw());
                }
                None => out.u8(0),
            }
        }
        PresentationEvent::FloatingText {
            text,
            value,
            position,
        } => {
            out.u8(2);
            out.u16(text.0);
            out.i32(*value);
            out.i32(position.x.raw());
            out.i32(position.y.raw());
        }
        PresentationEvent::ScreenShake {
            strength,
            duration_ticks,
        } => {
            out.u8(3);
            out.u16(*strength);
            out.u32(*duration_ticks);
        }
    }
}

fn encode_ui(out: &mut Encoder, ui: &UiSnapshot) {
    out.u16(ui.schema);
    out.u64(ui.revision);
    match &ui.screen {
        UiScreen::None => out.u8(0),
        UiScreen::MainMenu => out.u8(1),
        UiScreen::Hud(hud) => {
            out.u8(2);
            encode_hud(out, hud);
        }
        UiScreen::LevelUp(level_up) => {
            out.u8(3);
            out.len(level_up.offers.len());
            for offer in &level_up.offers {
                encode_card_offer(out, offer);
            }
        }
        UiScreen::Pause => out.u8(4),
        UiScreen::Death => out.u8(5),
        UiScreen::NormalOffer(frame) => {
            // Distinct UI tag 6. The complete canonical Normal offer payload,
            // including identity, epoch, opened tick, ordered card keys,
            // ranks, applications/support, visuals, controls and ALL
            // source-backed text/locale/source-key/detail bytes, contributes
            // verbatim (length-prefixed) to the payload digest. No shortened
            // caption or hash-only substitute is encoded.
            out.u8(6);
            let bytes = frame.to_canonical_bytes();
            out.len(bytes.len());
            out.bytes.extend_from_slice(&bytes);
        }
    }
}

fn encode_hud(out: &mut Encoder, hud: &HudUi) {
    out.u32(hud.life);
    out.u32(hud.max_life);
    out.u32(hud.mana);
    out.u32(hud.max_mana);
    out.u32(hud.level);
    out.u64(hud.experience);
    out.u64(hud.experience_to_next);
    out.u64(hud.gold);
    out.u32(hud.kills);
    out.u64(hud.elapsed_ticks);
}

fn encode_card_offer(out: &mut Encoder, offer: &CardOfferUi) {
    out.u32(offer.visual.0);
    out.u16(offer.variant);
    out.u16(offer.title.0);
    out.u16(offer.description.0);
}

#[cfg(test)]
mod tests {
    use crate::frame::{Delta, FRAME_SCHEMA_VERSION, Frame, FrameBody, FrameHeader, Keyframe};
    use crate::ids::{CANONICAL_TICK_DURATION, GenerationId, SessionId, SnapshotId, Tick};
    use crate::ui::UiSnapshot;

    fn sample_frame() -> Frame {
        Frame {
            header: FrameHeader {
                schema: FRAME_SCHEMA_VERSION,
                snapshot: SnapshotId::new(SessionId(9), GenerationId(4), 12),
                base: Some(SnapshotId::new(SessionId(9), GenerationId(4), 11)),
                tick: Tick(8),
                tick_duration: CANONICAL_TICK_DURATION,
            },
            body: FrameBody::Delta(Delta::empty()),
        }
    }

    #[test]
    fn digest_is_stable_and_hex_formatted() {
        let frame = sample_frame();
        let digest = frame.payload_digest();
        assert_eq!(digest, frame.clone().payload_digest());
        assert_eq!(digest.to_hex().len(), 64);
        assert_eq!(
            digest.to_hex(),
            digest
                .as_bytes()
                .iter()
                .map(|b| format!("{b:02x}"))
                .collect::<String>()
        );
    }

    #[test]
    fn keyframe_cosmetic_events_contribute_to_digest() {
        use crate::entity::{PresentationEvent, SoundId};
        let base = Frame {
            header: FrameHeader {
                schema: FRAME_SCHEMA_VERSION,
                snapshot: SnapshotId::new(SessionId(9), GenerationId(4), 12),
                base: None,
                tick: Tick(8),
                tick_duration: CANONICAL_TICK_DURATION,
            },
            body: FrameBody::Keyframe(Keyframe::new(Vec::new(), UiSnapshot::none(0))),
        };
        let with_event = Frame {
            header: base.header,
            body: FrameBody::Keyframe(Keyframe::with_cosmetic_events(
                Vec::new(),
                UiSnapshot::none(0),
                vec![PresentationEvent::Sound {
                    sound: SoundId(1),
                    variant: 0,
                    position: None,
                }],
            )),
        };
        assert_ne!(base.payload_digest(), with_event.payload_digest());
    }

    #[test]
    fn every_payload_section_contributes_to_digest() {
        let base = sample_frame();
        let mut body_changed = base.clone();
        if let FrameBody::Delta(delta) = &mut body_changed.body {
            delta.ui = Some(UiSnapshot::none(1));
        }
        assert_ne!(base.payload_digest(), body_changed.payload_digest());

        let mut header_changed = base.clone();
        header_changed.header.tick = Tick(9);
        assert_ne!(base.payload_digest(), header_changed.payload_digest());

        let mut base_changed = base.clone();
        base_changed.header.base = None;
        base_changed.body = FrameBody::Keyframe(Keyframe::new(Vec::new(), UiSnapshot::none(0)));
        assert_ne!(base.payload_digest(), base_changed.payload_digest());
    }
}
