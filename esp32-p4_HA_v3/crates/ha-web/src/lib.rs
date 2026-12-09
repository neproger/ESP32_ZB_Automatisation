#![forbid(unsafe_code)]

//! Binary web protocol, v4 canonical frames (V2 wire + system command IDs).
//!
//! The transport only frames bytes: `ver/type/len/seq/flags` plus a canonical
//! payload. Interpretation stays in the browser, so no DTOs exist here either.
//! `seq` belongs to a client session and is assigned by the sender.

pub const VER: u8 = 4;

/// Control frame types (outside the `ha_entity_t` range).
pub mod control {
    pub const SYNC_BEGIN: u8 = 0x01;
    pub const SYNC_END: u8 = 0x02;
    /// Server -> browser: payload = `[entity_type u8][key]`.
    pub const REMOVE: u8 = 0x03;
    pub const EVENT: u8 = 0xE0;
    pub const COMMAND: u8 = 0x20;
    /// Browser -> server transport controls; not Domain commands.
    pub const SNAPSHOT: u8 = 1;
    pub const SNAPSHOT_STATE: u8 = 2;
    /// Browser -> server: register for deltas, then fetch `/bootstrap.bin`.
    pub const SUBSCRIBE: u8 = 0x10;
    /// Browser -> server: bootstrap applied; release buffered deltas.
    pub const SYNCED: u8 = 0x11;
}

/// Entity frame types; values are the V2 canonical ABI and must not change.
pub mod entity {
    pub const AUTOMATION: u8 = ha_model::canonical::ENTITY_AUTOMATION as u8;
    pub const LOCATION: u8 = ha_model::canonical::ENTITY_LOCATION as u8;
    pub const GROUP: u8 = ha_model::canonical::ENTITY_GROUP as u8;
    pub const GROUP_ITEM: u8 = ha_model::canonical::ENTITY_GROUP_ITEM as u8;
    pub const WEATHER: u8 = ha_model::canonical::ENTITY_WEATHER as u8;
    pub const WIFI_SCAN: u8 = ha_model::canonical::ENTITY_WIFI_SCAN as u8;
    pub const WIFI_KNOWN: u8 = ha_model::canonical::ENTITY_WIFI_KNOWN as u8;
    pub const WIFI_STATUS: u8 = ha_model::canonical::ENTITY_WIFI_STATUS as u8;
    pub const SETTINGS: u8 = ha_model::canonical::ENTITY_SETTINGS as u8;
    pub const ENTITY: u8 = ha_model::canonical::ENTITY_ENTITY as u8;
    pub const PROPERTY_STATE: u8 = ha_model::canonical::ENTITY_PROPERTY_STATE as u8;
    pub const CAPABILITIES: u8 = ha_model::canonical::ENTITY_CAPABILITIES as u8;
    pub const LOGICAL_DEVICE: u8 = ha_model::canonical::ENTITY_LOGICAL_DEVICE as u8;
    pub const GROUP_AUTOMATION: u8 = ha_model::canonical::ENTITY_GROUP_AUTOMATION as u8;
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
        record_size: ha_model::canonical::AUTOMATION_RECORD_LEN,
        model: true,
    },
    SchemaEntry {
        entity: entity::LOCATION,
        key_size: ha_model::canonical::LOCATION_KEY_LEN,
        record_size: ha_model::canonical::LOCATION_RECORD_LEN,
        model: true,
    },
    SchemaEntry {
        entity: entity::GROUP,
        key_size: ha_model::canonical::GROUP_KEY_LEN,
        record_size: ha_model::canonical::GROUP_RECORD_LEN,
        model: true,
    },
    SchemaEntry {
        entity: entity::GROUP_ITEM,
        key_size: ha_model::canonical::GROUP_ITEM_KEY_LEN,
        record_size: ha_model::canonical::GROUP_ITEM_RECORD_LEN,
        model: true,
    },
    SchemaEntry {
        entity: entity::WEATHER,
        key_size: 8,
        record_size: ha_model::canonical::WEATHER_RECORD_LEN,
        model: false,
    },
    SchemaEntry {
        entity: entity::WIFI_STATUS,
        key_size: 8,
        record_size: ha_model::canonical::WIFI_STATUS_RECORD_LEN,
        model: false,
    },
    SchemaEntry {
        entity: entity::SETTINGS,
        key_size: ha_model::canonical::SETTINGS_KEY_LEN,
        record_size: ha_model::canonical::SETTINGS_RECORD_LEN,
        model: true,
    },
    SchemaEntry {
        entity: entity::ENTITY,
        key_size: 8,
        record_size: ha_model::canonical::ENTITY_RECORD_LEN,
        model: true,
    },
    SchemaEntry {
        entity: entity::PROPERTY_STATE,
        key_size: ha_model::canonical::STATE_KEY_LEN,
        record_size: ha_model::canonical::STATE_RECORD_LEN,
        model: false,
    },
    SchemaEntry {
        entity: entity::CAPABILITIES,
        key_size: 8,
        record_size: ha_model::canonical::CAPABILITIES_LEN,
        model: true,
    },
    SchemaEntry {
        entity: entity::LOGICAL_DEVICE,
        key_size: 8,
        record_size: ha_model::canonical::DEVICE_RECORD_LEN,
        model: true,
    },
    SchemaEntry {
        entity: entity::GROUP_AUTOMATION,
        key_size: ha_model::canonical::GROUP_AUTOMATION_KEY_LEN,
        record_size: ha_model::canonical::GROUP_ITEM_RECORD_LEN,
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

pub const HEADER_LEN: usize = 8;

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
        assert_eq!(&out[..8], &[4, 0x01, 4, 0, 7, 0, 0, 0]);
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

    #[test]
    fn web_schema_matches_v2_sizes_and_exclusions() {
        use ha_model::canonical::*;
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
}
