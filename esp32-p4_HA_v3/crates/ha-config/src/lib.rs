#![forbid(unsafe_code)]

use std::sync::mpsc::{sync_channel, Receiver};

use ha_domain::canonical::{
    ConfigEntity, LocationRecord, SettingsRecord, SystemCommand, COMMAND_ENTITY_PUT,
    COMMAND_ENTITY_REMOVE, COMMAND_SETTINGS, ENTITY_AUTOMATION, ENTITY_GROUP,
    ENTITY_GROUP_AUTOMATION, ENTITY_GROUP_ITEM, ENTITY_LOCATION, ENTITY_SETTINGS,
    GROUP_ITEM_KEY_LEN, LOCATION_RECORD_LEN, SETTINGS_ID, SETTINGS_RECORD_LEN, SOURCE_SYSTEM,
    SYSTEM_DEVICE_UID,
};
use ha_domain::{DomainHandle, DomainTransaction, FactMeta, Value};

enum ConfigRequest {
    Settings { brightness: u8, source: u8 },
    Put { entity: ConfigEntity, key: Vec<u8>, record: Vec<u8>, source: u8 },
    Remove { entity: ConfigEntity, key: Vec<u8>, source: u8 },
}

/// Config service: owns persistent config writes. Executors only enqueue;
/// the task performs Domain writes and flash outside the transport task.
pub fn start(domain: DomainHandle) -> Result<(), String> {
    let (sender, receiver) = sync_channel(8);
    let settings_tx = sender.clone();
    domain
        .register_command_with_source(COMMAND_SETTINGS, move |args, source| {
            if args.len() != 1 {
                return Err(ha_domain::Error::InvalidSize);
            }
            settings_tx
                .try_send(ConfigRequest::Settings {
                    brightness: args[0],
                    source,
                })
                .map_err(|_| ha_domain::Error::NoSpace)
        })
        .map_err(|error| format!("config settings command: {error:?}"))?;
    let put_tx = sender.clone();
    domain
        .register_command_with_source(COMMAND_ENTITY_PUT, move |args, source| {
            let Some(SystemCommand::EntityPut {
                entity,
                key,
                record,
            }) = SystemCommand::decode(COMMAND_ENTITY_PUT, args)
            else {
                return Err(ha_domain::Error::InvalidSize);
            };
            put_tx
                .try_send(ConfigRequest::Put {
                    entity,
                    key,
                    record,
                    source,
                })
                .map_err(|_| ha_domain::Error::NoSpace)
        })
        .map_err(|error| format!("config put command: {error:?}"))?;
    let remove_tx = sender;
    domain
        .register_command_with_source(COMMAND_ENTITY_REMOVE, move |args, source| {
            let Some(SystemCommand::EntityRemove { entity, key }) =
                SystemCommand::decode(COMMAND_ENTITY_REMOVE, args)
            else {
                return Err(ha_domain::Error::InvalidSize);
            };
            remove_tx
                .try_send(ConfigRequest::Remove {
                    entity,
                    key,
                    source,
                })
                .map_err(|_| ha_domain::Error::NoSpace)
        })
        .map_err(|error| format!("config remove command: {error:?}"))?;
    std::thread::Builder::new()
        .name("config".into())
        .stack_size(4096)
        .spawn(move || run(domain, receiver))
        .map_err(|error| format!("config task: {error:?}"))?;
    Ok(())
}

fn run(domain: DomainHandle, receiver: Receiver<ConfigRequest>) {
    while let Ok(request) = receiver.recv() {
        match request {
            ConfigRequest::Settings { brightness, source } => {
                if let Err(error) = apply_settings(&domain, brightness, source) {
                    log::warn!("config: settings update failed: {error:?}");
                }
            }
            ConfigRequest::Put {
                entity,
                key,
                record,
                source,
            } => {
                if let Err(error) = put_record(&domain, source, entity.id(), &key, &record) {
                    log::warn!("config: put failed: {error:?}");
                }
            }
            ConfigRequest::Remove { entity, key, source } => {
                if entity == ConfigEntity::Location {
                    log::warn!("config: location removal is not allowed");
                    continue;
                }
                if let Err(error) = remove(&domain, source, entity.id(), &key) {
                    log::warn!("config: remove failed: {error:?}");
                }
            }
        }
    }
}

fn apply_settings(
    domain: &DomainHandle,
    brightness: u8,
    source: u8,
) -> Result<(), ha_domain::Error> {
    domain.transaction::<(), ha_domain::Error>(|transaction| {
        let key = [SETTINGS_ID];
        let mut bytes = [0u8; SETTINGS_RECORD_LEN];
        let mut settings = match transaction.entity_get(ENTITY_SETTINGS, &key, &mut bytes) {
            Ok(()) => SettingsRecord::decode(&bytes).unwrap_or_default(),
            Err(ha_domain::Error::NotFound) => SettingsRecord::default(),
            Err(error) => return Err(error),
        };
        settings.brightness_pct = brightness.min(100);
        transaction.entity_put(ENTITY_SETTINGS, &key, &settings.encode(), meta(source))?;
        Ok(())
    })
}

fn meta(origin: u8) -> FactMeta {
    FactMeta {
        source: origin,
        value: Value::NONE,
    }
}

pub fn put_record(
    domain: &DomainHandle,
    origin: u8,
    entity: u32,
    key: &[u8],
    record: &[u8],
) -> Result<bool, ha_domain::Error> {
    let meta = FactMeta {
        source: origin,
        value: Value::NONE,
    };
    domain.transaction::<bool, ha_domain::Error>(|transaction| {
        transaction.entity_put(entity, key, record, meta)
    })
}

pub fn seed_defaults(domain: &DomainHandle) {
    let key = SYSTEM_DEVICE_UID.to_le_bytes();
    let mut current = [0u8; LOCATION_RECORD_LEN];
    if domain
        .entity_get(ENTITY_LOCATION, &key, &mut current)
        .is_err()
    {
        let record = LocationRecord::default().encode();
        let meta = FactMeta {
            source: SOURCE_SYSTEM as u8,
            value: Value::NONE,
        };
        match domain.entity_put(ENTITY_LOCATION, &key, &record, meta) {
            Ok(_) => log::info!("domain: location seeded"),
            Err(error) => log::warn!("domain: location seed failed: {error:?}"),
        }
    }

    let key = [SETTINGS_ID];
    let mut current = [0u8; SETTINGS_RECORD_LEN];
    if domain
        .entity_get(ENTITY_SETTINGS, &key, &mut current)
        .is_err()
    {
        let record = SettingsRecord::default().encode();
        match put_record(domain, SOURCE_SYSTEM as u8, ENTITY_SETTINGS, &key, &record) {
            Ok(_) => log::info!("domain: settings seeded"),
            Err(error) => log::warn!("domain: settings seed failed: {error:?}"),
        }
    }
}

pub fn remove_record(
    domain: &DomainHandle,
    origin: u8,
    entity: u32,
    key: &[u8],
) -> Result<bool, ha_domain::Error> {
    domain.transaction::<bool, ha_domain::Error>(|transaction| {
        match transaction.entity_remove(entity, key, meta(origin)) {
            Ok(()) => Ok(true),
            Err(ha_domain::Error::NotFound) => Ok(false),
            Err(error) => Err(error),
        }
    })
}

pub fn remove(
    domain: &DomainHandle,
    origin: u8,
    entity: u32,
    key: &[u8],
) -> Result<(), ha_domain::Error> {
    let id = || {
        key.get(..8)
            .and_then(|bytes| bytes.try_into().ok())
            .map(u64::from_le_bytes)
            .ok_or(ha_domain::Error::InvalidSize)
    };
    match entity {
        ENTITY_GROUP => id()
            .and_then(|id| remove_group(domain, origin, id))
            .map(|_| ()),
        ENTITY_AUTOMATION => id()
            .and_then(|id| remove_automation(domain, origin, id))
            .map(|_| ()),
        _ => remove_record(domain, origin, entity, key).map(|_| ()),
    }
}

fn remove_record_cascade(
    transaction: &mut DomainTransaction<'_>,
    origin: u8,
    entity: u32,
    key: &[u8],
    removed: &mut Vec<(u32, Vec<u8>)>,
) -> Result<(), ha_domain::Error> {
    match transaction.entity_remove(entity, key, meta(origin)) {
        Ok(()) => {
            removed.push((entity, key.to_vec()));
            Ok(())
        }
        Err(ha_domain::Error::NotFound) => Ok(()),
        Err(error) => Err(error),
    }
}

fn remove_group_plan(
    domain: &DomainHandle,
    origin: u8,
    group: u64,
) -> Result<Vec<(u32, Vec<u8>)>, ha_domain::Error> {
    domain.transaction::<Vec<(u32, Vec<u8>)>, ha_domain::Error>(|transaction| {
        let group_bytes = group.to_le_bytes();
        let group_items = transaction.entity_snapshot(ENTITY_GROUP_ITEM)?;
        let group_automations = transaction.entity_snapshot(ENTITY_GROUP_AUTOMATION)?;
        let mut item_keys = Vec::new();
        let mut automation_keys = Vec::new();
        for index in 0..group_items.len() {
            let key = group_items.key(index).expect("group item snapshot key");
            if key.len() == GROUP_ITEM_KEY_LEN && key[..8] == group_bytes[..] {
                item_keys.push(key.to_vec());
            }
        }
        for index in 0..group_automations.len() {
            let key = group_automations
                .key(index)
                .expect("group automation snapshot key");
            if key.len() == GROUP_ITEM_KEY_LEN && key[..8] == group_bytes[..] {
                automation_keys.push(key.to_vec());
            }
        }

        let mut removed = Vec::new();
        for key in item_keys {
            remove_record_cascade(transaction, origin, ENTITY_GROUP_ITEM, &key, &mut removed)?;
        }
        for key in automation_keys {
            remove_record_cascade(
                transaction,
                origin,
                ENTITY_GROUP_AUTOMATION,
                &key,
                &mut removed,
            )?;
        }
        remove_record_cascade(
            transaction,
            origin,
            ENTITY_GROUP,
            &group_bytes,
            &mut removed,
        )?;
        Ok(removed)
    })
}

pub fn remove_group(
    domain: &DomainHandle,
    origin: u8,
    group: u64,
) -> Result<usize, ha_domain::Error> {
    Ok(remove_group_plan(domain, origin, group)?.len())
}

fn remove_automation_plan(
    domain: &DomainHandle,
    origin: u8,
    automation: u64,
) -> Result<Vec<(u32, Vec<u8>)>, ha_domain::Error> {
    domain.transaction::<Vec<(u32, Vec<u8>)>, ha_domain::Error>(|transaction| {
        let id_bytes = automation.to_le_bytes();
        let links = transaction.entity_snapshot(ENTITY_GROUP_AUTOMATION)?;
        let mut link_keys = Vec::new();
        for index in 0..links.len() {
            let key = links.key(index).expect("group automation snapshot key");
            if key.len() == GROUP_ITEM_KEY_LEN && key[8..16] == id_bytes[..] {
                link_keys.push(key.to_vec());
            }
        }

        let mut removed = Vec::new();
        for key in link_keys {
            remove_record_cascade(
                transaction,
                origin,
                ENTITY_GROUP_AUTOMATION,
                &key,
                &mut removed,
            )?;
        }
        remove_record_cascade(
            transaction,
            origin,
            ENTITY_AUTOMATION,
            &id_bytes,
            &mut removed,
        )?;
        Ok(removed)
    })
}

pub fn remove_automation(
    domain: &DomainHandle,
    origin: u8,
    automation: u64,
) -> Result<usize, ha_domain::Error> {
    Ok(remove_automation_plan(domain, origin, automation)?.len())
}

#[cfg(test)]
mod tests {
    use super::*;
    use ha_domain::canonical::{
        AUTOMATION_RECORD_LEN, GROUP_ITEM_RECORD_LEN, GROUP_KEY_LEN, GROUP_RECORD_LEN, SOURCE_UI,
    };
    use ha_domain::{Backing, Domain, EntityDesc};

    fn domain() -> DomainHandle {
        let mut domain = Domain::new(8, 2, 8).unwrap();
        for (entity, key_size, record_size, capacity) in [
            (ENTITY_GROUP, GROUP_KEY_LEN, GROUP_RECORD_LEN, 8),
            (
                ENTITY_GROUP_ITEM,
                GROUP_ITEM_KEY_LEN,
                GROUP_ITEM_RECORD_LEN,
                8,
            ),
            (
                ENTITY_GROUP_AUTOMATION,
                GROUP_ITEM_KEY_LEN,
                GROUP_ITEM_RECORD_LEN,
                8,
            ),
            (ENTITY_AUTOMATION, GROUP_KEY_LEN, AUTOMATION_RECORD_LEN, 8),
        ] {
            domain
                .register_entity(EntityDesc {
                    entity,
                    key_size,
                    record_size,
                    capacity,
                    backing: Backing::Ram,
                    persist_key: None,
                })
                .unwrap();
        }
        DomainHandle::new(domain)
    }

    fn put(domain: &DomainHandle, entity: u32, key: &[u8], len: usize) {
        domain
            .entity_put(entity, key, &vec![0u8; len], meta(SOURCE_UI as u8))
            .unwrap();
    }

    #[test]
    fn group_cascade_lists_group_items_links_and_group() {
        let domain = domain();
        let group = 0x1111_u64;
        let item = 0x2222_u64;
        let automation = 0x3333_u64;
        let mut item_key = [0u8; GROUP_ITEM_KEY_LEN];
        item_key[..8].copy_from_slice(&group.to_le_bytes());
        item_key[8..16].copy_from_slice(&item.to_le_bytes());
        let mut link_key = [0u8; GROUP_ITEM_KEY_LEN];
        link_key[..8].copy_from_slice(&group.to_le_bytes());
        link_key[8..16].copy_from_slice(&automation.to_le_bytes());
        put(
            &domain,
            ENTITY_GROUP,
            &group.to_le_bytes(),
            GROUP_RECORD_LEN,
        );
        put(&domain, ENTITY_GROUP_ITEM, &item_key, GROUP_ITEM_RECORD_LEN);
        put(
            &domain,
            ENTITY_GROUP_AUTOMATION,
            &link_key,
            GROUP_ITEM_RECORD_LEN,
        );

        let removed = remove_group_plan(&domain, SOURCE_UI as u8, group).unwrap();

        assert_eq!(removed.len(), 3);
        assert_eq!(
            domain
                .entity_meta(ENTITY_GROUP, &group.to_le_bytes())
                .unwrap_err(),
            ha_domain::Error::NotFound
        );
        assert!(removed
            .iter()
            .any(|(entity, _)| *entity == ENTITY_GROUP_ITEM));
        assert!(removed
            .iter()
            .any(|(entity, _)| *entity == ENTITY_GROUP_AUTOMATION));
        assert!(removed.iter().any(|(entity, _)| *entity == ENTITY_GROUP));
    }

    #[test]
    fn automation_cascade_lists_links_and_automation() {
        let domain = domain();
        let group = 0x4444_u64;
        let automation = 0x5555_u64;
        let mut link_key = [0u8; GROUP_ITEM_KEY_LEN];
        link_key[..8].copy_from_slice(&group.to_le_bytes());
        link_key[8..16].copy_from_slice(&automation.to_le_bytes());
        put(
            &domain,
            ENTITY_GROUP_AUTOMATION,
            &link_key,
            GROUP_ITEM_RECORD_LEN,
        );
        put(
            &domain,
            ENTITY_AUTOMATION,
            &automation.to_le_bytes(),
            AUTOMATION_RECORD_LEN,
        );

        let removed = remove_automation_plan(&domain, SOURCE_UI as u8, automation).unwrap();

        assert_eq!(removed.len(), 2);
        assert_eq!(
            domain
                .entity_meta(ENTITY_AUTOMATION, &automation.to_le_bytes())
                .unwrap_err(),
            ha_domain::Error::NotFound
        );
    }

    #[test]
    fn missing_records_are_not_included() {
        let domain = domain();
        let removed = remove_group_plan(&domain, SOURCE_UI as u8, 0x6666_u64).unwrap();
        assert!(removed.is_empty());
    }

    #[test]
    fn failed_transaction_returns_no_cleanup_plan() {
        let domain = DomainHandle::new(Domain::new(8, 2, 8).unwrap());
        assert!(remove_group_plan(&domain, SOURCE_UI as u8, 1).is_err());
    }
    fn settings_domain() -> DomainHandle {
        let mut domain = Domain::new(64, 8, 64).unwrap();
        domain
            .register_entity(EntityDesc {
                entity: ENTITY_SETTINGS,
                key_size: 1,
                record_size: SETTINGS_RECORD_LEN,
                capacity: 1,
                backing: Backing::Ram,
                persist_key: None,
            })
            .unwrap();
        DomainHandle::new(domain)
    }

    fn brightness(domain: &DomainHandle) -> Option<u8> {
        let mut bytes = [0u8; SETTINGS_RECORD_LEN];
        domain
            .entity_get(ENTITY_SETTINGS, &[SETTINGS_ID], &mut bytes)
            .ok()?;
        SettingsRecord::decode(&bytes).map(|record| record.brightness_pct)
    }

    #[test]
    fn settings_update_clamps_brightness() {
        let domain = settings_domain();
        apply_settings(&domain, 42, SOURCE_UI as u8).unwrap();
        assert_eq!(brightness(&domain), Some(42));
        apply_settings(&domain, 250, SOURCE_UI as u8).unwrap();
        assert_eq!(brightness(&domain), Some(100));
    }
    #[test]
    fn entity_put_and_remove_commands_are_handled_by_service() {
        use ha_domain::canonical::{ConfigEntity, SystemCommand};

        let domain = domain();
        start(domain.clone()).unwrap();
        let group = 0x7777_u64;
        let key = group.to_le_bytes();
        let record = [0xabu8; GROUP_RECORD_LEN];
        domain
            .post_system(
                SystemCommand::EntityPut {
                    entity: ConfigEntity::Group,
                    key: key.to_vec(),
                    record: record.to_vec(),
                },
                SOURCE_UI as u8,
            )
            .unwrap();
        let mut out = [0u8; GROUP_RECORD_LEN];
        for _ in 0..50 {
            if domain.entity_get(ENTITY_GROUP, &key, &mut out).is_ok() {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        assert_eq!(out, record);
        domain
            .post_system(
                SystemCommand::EntityRemove {
                    entity: ConfigEntity::Group,
                    key: key.to_vec(),
                },
                SOURCE_UI as u8,
            )
            .unwrap();
        for _ in 0..50 {
            if domain.entity_get(ENTITY_GROUP, &key, &mut out) == Err(ha_domain::Error::NotFound) {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        assert_eq!(
            domain.entity_get(ENTITY_GROUP, &key, &mut out),
            Err(ha_domain::Error::NotFound)
        );
    }

    #[test]
    fn settings_command_is_handled_by_service() {
        let domain = settings_domain();
        start(domain.clone()).unwrap();
        domain
            .post(
                COMMAND_SETTINGS,
                &[57],
                None,
                FactMeta {
                    source: SOURCE_UI as u8,
                    value: Value::NONE,
                },
            )
            .unwrap();
        for _ in 0..50 {
            if brightness(&domain) == Some(57) {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        assert_eq!(brightness(&domain), Some(57));
    }
}
