#![forbid(unsafe_code)]

//! Binary web protocol, v3 canonical frames (V2 `WEB_PROTOCOL.md`).
//!
//! The transport only frames bytes: `ver/type/len/seq/flags` plus a canonical
//! payload. Interpretation stays in the browser, so no DTOs exist here either.
//! `seq` belongs to a client session and is assigned by the sender.

use ha_domain::canonical::{ActionId, CommandValue, EntityId, PropertyId};

pub const VER: u8 = 3;

/// Control frame types (outside the `ha_entity_t` range).
pub mod control {
    pub const SYNC_BEGIN: u8 = 0x01;
    pub const SYNC_END: u8 = 0x02;
    /// Server -> browser: payload = `[entity_type u8][key]`.
    pub const REMOVE: u8 = 0x03;
    pub const EVENT: u8 = 0xE0;
    pub const COMMAND: u8 = 0x20;
}

/// Entity frame types; values are the V2 canonical ABI and must not change.
pub mod entity {
    pub const AUTOMATION: u8 = 4;
    pub const LOCATION: u8 = 6;
    pub const GROUP: u8 = 7;
    pub const GROUP_ITEM: u8 = 8;
    pub const WEATHER: u8 = 9;
    pub const WIFI_SCAN: u8 = 10;
    pub const WIFI_KNOWN: u8 = 11;
    pub const WIFI_STATUS: u8 = 12;
    pub const SETTINGS: u8 = 13;
    pub const ENTITY: u8 = 14;
    pub const PROPERTY_STATE: u8 = 15;
    pub const CAPABILITIES: u8 = 16;
    pub const LOGICAL_DEVICE: u8 = 17;
    pub const GROUP_AUTOMATION: u8 = 18;
}

/// V2 `web/src/web_projection.c` SCHEMA: only these types are exposed to Web.
/// `WIFI_SCAN` and `WIFI_KNOWN` stay device-internal.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SchemaEntry {
    pub entity: u8,
    pub key_size: usize,
    pub record_size: usize,
    pub model: bool,
}

pub const SCHEMA: &[SchemaEntry] = &[
    SchemaEntry {
        entity: entity::AUTOMATION,
        key_size: 8,
        record_size: ha_domain::canonical::AUTOMATION_RECORD_LEN,
        model: true,
    },
    SchemaEntry {
        entity: entity::LOCATION,
        key_size: ha_domain::canonical::LOCATION_KEY_LEN,
        record_size: ha_domain::canonical::LOCATION_RECORD_LEN,
        model: true,
    },
    SchemaEntry {
        entity: entity::GROUP,
        key_size: ha_domain::canonical::GROUP_KEY_LEN,
        record_size: ha_domain::canonical::GROUP_RECORD_LEN,
        model: true,
    },
    SchemaEntry {
        entity: entity::GROUP_ITEM,
        key_size: ha_domain::canonical::GROUP_ITEM_KEY_LEN,
        record_size: ha_domain::canonical::GROUP_ITEM_RECORD_LEN,
        model: true,
    },
    SchemaEntry {
        entity: entity::WEATHER,
        key_size: 8,
        record_size: ha_domain::canonical::WEATHER_RECORD_LEN,
        model: false,
    },
    SchemaEntry {
        entity: entity::WIFI_STATUS,
        key_size: 8,
        record_size: ha_domain::canonical::WIFI_STATUS_RECORD_LEN,
        model: false,
    },
    SchemaEntry {
        entity: entity::SETTINGS,
        key_size: ha_domain::canonical::SETTINGS_KEY_LEN,
        record_size: ha_domain::canonical::SETTINGS_RECORD_LEN,
        model: true,
    },
    SchemaEntry {
        entity: entity::ENTITY,
        key_size: 8,
        record_size: ha_domain::canonical::ENTITY_RECORD_LEN,
        model: true,
    },
    SchemaEntry {
        entity: entity::PROPERTY_STATE,
        key_size: ha_domain::canonical::STATE_KEY_LEN,
        record_size: ha_domain::canonical::STATE_RECORD_LEN,
        model: false,
    },
    SchemaEntry {
        entity: entity::CAPABILITIES,
        key_size: 8,
        record_size: ha_domain::canonical::CAPABILITIES_LEN,
        model: true,
    },
    SchemaEntry {
        entity: entity::LOGICAL_DEVICE,
        key_size: 8,
        record_size: ha_domain::canonical::DEVICE_RECORD_LEN,
        model: true,
    },
    SchemaEntry {
        entity: entity::GROUP_AUTOMATION,
        key_size: ha_domain::canonical::GROUP_AUTOMATION_KEY_LEN,
        record_size: ha_domain::canonical::GROUP_ITEM_RECORD_LEN,
        model: true,
    },
];

pub fn schema(entity: u8) -> Option<&'static SchemaEntry> {
    SCHEMA.iter().find(|entry| entry.entity == entity)
}

/// Credentials are device-internal and types outside V2 SCHEMA are not public.
pub fn is_web_visible(entity: u8) -> bool {
    schema(entity).is_some()
}

/// Browser -> device command ids implemented by the firmware.
pub mod command {
    pub const SNAPSHOT: u8 = 1;
    pub const SNAPSHOT_STATE: u8 = 2;
    pub const AUTOMATION_PUT: u8 = 4;
    pub const AUTOMATION_REMOVE: u8 = 5;
    pub const DISCOVERY: u8 = 8;
    pub const GROUP_PUT: u8 = 9;
    pub const GROUP_REMOVE: u8 = 10;
    pub const LOCATION_PUT: u8 = 13;
    pub const GROUP_ITEM_PUT: u8 = 16;
    pub const GROUP_ITEM_REMOVE: u8 = 17;
    pub const ENTITY_RENAME: u8 = 18;
    pub const PROPERTY_COMMAND: u8 = 19;
    pub const DEVICE_RENAME: u8 = 20;
    pub const LOGICAL_DEVICE_REMOVE: u8 = 21;
    pub const GROUP_AUTOMATION_PUT: u8 = 22;
    pub const GROUP_AUTOMATION_REMOVE: u8 = 23;
}

pub const HEADER_LEN: usize = 8;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PropertyCommand {
    pub entity: u64,
    pub property: u32,
    pub action: u8,
    pub value: ha_domain::canonical::CommandValue,
}

/// `ha_property_command_t` (32 bytes) as sent by the browser:
/// entity u64@0, property u32@8, action u8@12, value kind u32@16,
/// scalar kind u32@20, value/xy @24.
pub fn parse_property_command(payload: &[u8]) -> Option<PropertyCommand> {
    use ha_domain::canonical::CommandValue;
    use ha_domain::Value;

    if payload.len() != 32 {
        return None;
    }
    let entity = u64::from_le_bytes(payload[0..8].try_into().ok()?);
    let property = u32::from_le_bytes(payload[8..12].try_into().ok()?);
    let action = payload[12];
    let kind = u32::from_le_bytes(payload[16..20].try_into().ok()?);
    let value = match kind {
        1 => {
            let scalar = u32::from_le_bytes(payload[20..24].try_into().ok()?);
            let bytes: [u8; 4] = payload[24..28].try_into().ok()?;
            let value = match scalar {
                1 => Value::bool(u32::from_le_bytes(bytes) != 0),
                2 => Value::i32(i32::from_le_bytes(bytes)),
                3 => Value::u32(u32::from_le_bytes(bytes)),
                4 => Value::f32(f32::from_le_bytes(bytes)),
                5 => Value::enum_(u32::from_le_bytes(bytes)),
                _ => return None,
            };
            CommandValue::Scalar(value)
        }
        2 => CommandValue::Xy {
            x: f32::from_le_bytes(payload[20..24].try_into().ok()?),
            y: f32::from_le_bytes(payload[24..28].try_into().ok()?),
        },
        0 => CommandValue::None,
        _ => return None,
    };
    Some(PropertyCommand {
        entity,
        property,
        action,
        value,
    })
}

/// `ha_entity_rename_t` / `ha_device_rename_t`: id u64@0, name[32]@8.
pub fn parse_rename(payload: &[u8]) -> Option<(u64, String)> {
    if payload.len() != 40 {
        return None;
    }
    let id = u64::from_le_bytes(payload[0..8].try_into().ok()?);
    let end = payload[8..40]
        .iter()
        .position(|byte| *byte == 0)
        .unwrap_or(32);
    let name = String::from_utf8_lossy(&payload[8..8 + end]).into_owned();
    Some((id, name))
}

/// `ha_device_id_t` (8 bytes) used by LOGICAL_DEVICE_REMOVE.
pub fn parse_device_id(payload: &[u8]) -> Option<u64> {
    if payload.len() != 8 {
        return None;
    }
    Some(u64::from_le_bytes(payload[0..8].try_into().ok()?))
}

/// Generic PUT: `[key][record]` with a known key length.
pub fn parse_key_record(payload: &[u8], key_len: usize) -> Option<(Vec<u8>, Vec<u8>)> {
    if payload.len() < key_len {
        return None;
    }
    Some((payload[..key_len].to_vec(), payload[key_len..].to_vec()))
}

/// Generic REMOVE: exactly one canonical key.
pub fn parse_key(payload: &[u8], key_len: usize) -> Option<Vec<u8>> {
    (payload.len() == key_len).then(|| payload.to_vec())
}

/// Appends one frame to `out`; `seq` is per session.
pub fn write_frame(out: &mut Vec<u8>, seq: u16, frame_type: u8, payload: &[u8]) {
    let len = u16::try_from(payload.len()).expect("frame payload fits u16");
    out.push(VER);
    out.push(frame_type);
    out.extend_from_slice(&len.to_le_bytes());
    out.extend_from_slice(&seq.to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes());
    out.extend_from_slice(payload);
}

/// Inbound application callbacks. The transport owns framing; the app owner
/// decides how commands and CRUD reach Domain/config/Device.
pub trait Actions: Send + Sync {
    fn command(
        &self,
        entity: EntityId,
        property: PropertyId,
        action: ActionId,
        value: CommandValue,
    ) -> Result<(), ha_domain::Error>;
    fn upsert(&self, entity: u32, key: Vec<u8>, record: Vec<u8>) -> Result<(), ha_domain::Error>;
    fn remove(&self, entity: u32, key: Vec<u8>) -> Result<(), ha_domain::Error>;
    fn rename_entity(&self, entity: EntityId, name: String) -> Result<(), ha_domain::Error>;
    fn rename_device(&self, device: u64, name: String) -> Result<(), ha_domain::Error>;
    fn remove_device(&self, device: u64) -> Result<(), ha_domain::Error>;
    fn open_network(&self, seconds: u8) -> i32;
}

/// `u32 count` payload of SYNC_BEGIN / SYNC_END.
#[cfg(test)]
pub fn sync_payload(count: u32) -> [u8; 4] {
    count.to_le_bytes()
}

/// Logical device record (80 bytes): parent u64, source u32, native_id[32], name[32], reserved[4].
#[cfg(test)]
pub fn logical_device(parent: u64, source: u32, native_id: &str, name: &str) -> [u8; 80] {
    let mut record = [0u8; 80];
    record[0..8].copy_from_slice(&parent.to_le_bytes());
    record[8..12].copy_from_slice(&source.to_le_bytes());
    copy_str(&mut record[12..44], native_id);
    copy_str(&mut record[44..76], name);
    record
}

/// Entity record (40 bytes): device_id u64, name[32].
#[cfg(test)]
pub fn entity(device_id: u64, name: &str) -> [u8; 40] {
    let mut record = [0u8; 40];
    record[0..8].copy_from_slice(&device_id.to_le_bytes());
    copy_str(&mut record[8..40], name);
    record
}

/// Entity key: 8-byte device id.
#[cfg(test)]
pub fn entity_key(id: u64) -> [u8; 8] {
    id.to_le_bytes()
}

#[cfg(test)]
fn copy_str(target: &mut [u8], value: &str) {
    let bytes = value.as_bytes();
    let len = bytes.len().min(target.len() - 1); // keep it NUL-terminated
    target[..len].copy_from_slice(&bytes[..len]);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn header_is_little_endian_and_len_excludes_header() {
        let mut out = Vec::new();
        write_frame(&mut out, 7, control::SYNC_BEGIN, &sync_payload(1));
        assert_eq!(&out[..8], &[3, 0x01, 4, 0, 7, 0, 0, 0]);
        assert_eq!(&out[8..], &[1, 0, 0, 0]);
        assert_eq!(out.len(), HEADER_LEN + 4);
    }

    #[test]
    fn logical_device_layout_matches_v2() {
        let record = logical_device(0, 1, "TS0041", "Button");
        assert_eq!(&record[0..8], &0u64.to_le_bytes());
        assert_eq!(&record[8..12], &1u32.to_le_bytes());
        assert_eq!(&record[12..18], b"TS0041");
        assert_eq!(record[18], 0);
        assert_eq!(&record[44..50], b"Button");
        assert_eq!(record.len(), 80);
    }

    #[test]
    fn entity_layout_and_key() {
        let record = entity(0xa4c1_383b_f9d6_2a03, "TS0041 button");
        assert_eq!(&record[0..8], &0xa4c1_383b_f9d6_2a03u64.to_le_bytes());
        assert_eq!(&record[8..21], b"TS0041 button");
        assert_eq!(record.len(), 40);
        assert_eq!(entity_key(1), [1, 0, 0, 0, 0, 0, 0, 0]);
    }

    #[test]
    fn wifi_known_is_not_web_visible() {
        assert!(!is_web_visible(entity::WIFI_KNOWN));
        assert!(is_web_visible(entity::WIFI_STATUS));
        assert!(is_web_visible(entity::GROUP));
    }

    #[test]
    fn long_names_are_truncated_and_terminated() {
        let record = entity(1, "0123456789012345678901234567890123456789");
        assert_eq!(record[8 + 31], 0);
        assert_eq!(record.len(), 40);
    }

    fn command_bytes(entity: u64, property: u32, action: u8, kind: u32) -> [u8; 32] {
        let mut out = [0u8; 32];
        out[0..8].copy_from_slice(&entity.to_le_bytes());
        out[8..12].copy_from_slice(&property.to_le_bytes());
        out[12] = action;
        out[16..20].copy_from_slice(&kind.to_le_bytes());
        out
    }

    #[test]
    fn web_schema_matches_v2_sizes_and_exclusions() {
        use ha_domain::canonical::*;
        assert_eq!(SCHEMA.len(), 12);
        assert_eq!(SCHEMA.iter().filter(|entry| entry.model).count(), 9);
        assert_eq!(SCHEMA.iter().filter(|entry| !entry.model).count(), 3);
        assert!(schema(entity::WIFI_SCAN).is_none());
        assert!(schema(entity::WIFI_KNOWN).is_none());
        assert_eq!(
            schema(entity::AUTOMATION).unwrap().record_size,
            AUTOMATION_RECORD_LEN
        );
        assert_eq!(
            schema(entity::LOCATION).unwrap().record_size,
            LOCATION_RECORD_LEN
        );
        assert_eq!(schema(entity::GROUP).unwrap().record_size, GROUP_RECORD_LEN);
        assert_eq!(
            schema(entity::GROUP_ITEM).unwrap().record_size,
            GROUP_ITEM_RECORD_LEN
        );
        assert_eq!(
            schema(entity::WEATHER).unwrap().record_size,
            WEATHER_RECORD_LEN
        );
        assert_eq!(
            schema(entity::WIFI_STATUS).unwrap().record_size,
            WIFI_STATUS_RECORD_LEN
        );
        assert_eq!(
            schema(entity::SETTINGS).unwrap().record_size,
            SETTINGS_RECORD_LEN
        );
        assert_eq!(
            schema(entity::ENTITY).unwrap().record_size,
            ENTITY_RECORD_LEN
        );
        assert_eq!(
            schema(entity::PROPERTY_STATE).unwrap().record_size,
            STATE_RECORD_LEN
        );
        assert_eq!(
            schema(entity::CAPABILITIES).unwrap().record_size,
            CAPABILITIES_LEN
        );
        assert_eq!(
            schema(entity::LOGICAL_DEVICE).unwrap().record_size,
            DEVICE_RECORD_LEN
        );
        assert_eq!(
            schema(entity::GROUP_AUTOMATION).unwrap().record_size,
            GROUP_ITEM_RECORD_LEN
        );
    }
    #[test]
    fn property_command_reads_power_value_and_color() {
        use ha_domain::canonical::CommandValue;
        use ha_domain::Value;

        let entity = 0x1122_3344_5566_7788;
        let power = parse_property_command(&command_bytes(entity, 1, 1, 0)).unwrap();
        assert_eq!(power.value, CommandValue::None);
        assert_eq!(power.action, 1);

        let mut brightness = command_bytes(entity, 2, 4, 1);
        brightness[20..24].copy_from_slice(&4u32.to_le_bytes());
        brightness[24..28].copy_from_slice(&50.0f32.to_le_bytes());
        assert_eq!(
            parse_property_command(&brightness).unwrap().value,
            CommandValue::Scalar(Value::f32(50.0))
        );

        let mut color = command_bytes(entity, 22, 4, 2);
        color[20..24].copy_from_slice(&0.25f32.to_le_bytes());
        color[24..28].copy_from_slice(&0.5f32.to_le_bytes());
        assert_eq!(
            parse_property_command(&color).unwrap().value,
            CommandValue::Xy { x: 0.25, y: 0.5 }
        );

        let mut boolean = command_bytes(entity, 1, 4, 1);
        boolean[20..24].copy_from_slice(&1u32.to_le_bytes());
        boolean[24..28].copy_from_slice(&1u32.to_le_bytes());
        assert_eq!(
            parse_property_command(&boolean).unwrap().value,
            CommandValue::Scalar(Value::bool(true))
        );
        boolean[24..28].copy_from_slice(&0u32.to_le_bytes());
        assert_eq!(
            parse_property_command(&boolean).unwrap().value,
            CommandValue::Scalar(Value::bool(false))
        );

        assert!(parse_property_command(&command_bytes(entity, 1, 1, 9)).is_none());
        assert!(parse_property_command(&brightness[..31]).is_none());
    }

    #[test]
    fn rename_and_device_id_follow_the_wire_layout() {
        let mut payload = [0u8; 40];
        payload[0..8].copy_from_slice(&0x1122_3344_5566_7788u64.to_le_bytes());
        payload[8..12].copy_from_slice(b"Lamp");
        assert_eq!(
            parse_rename(&payload),
            Some((0x1122_3344_5566_7788, "Lamp".to_string()))
        );
        assert_eq!(parse_device_id(&payload[..8]), Some(0x1122_3344_5566_7788));
        assert!(parse_rename(&payload[..39]).is_none());
        assert!(parse_device_id(&payload[..7]).is_none());
    }
}
