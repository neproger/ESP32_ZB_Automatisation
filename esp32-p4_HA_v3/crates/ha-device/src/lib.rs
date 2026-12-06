#![forbid(unsafe_code)]

//! Neutral Device service: canonical Logical Device lifecycle and ownership.
//!
//! It knows only opaque source/native ids and canonical records; the adapter owns
//! the physical representation and registers a remover for its source.
//!
//! `ensure_entity` and `set_capabilities` are Rust/Z2M adaptations: V2 creates
//! Entity/capabilities in the adapter, while here the Device service owns the
//! canonical write. They are not V2 Device service endpoints.

use std::sync::mpsc::{sync_channel, Receiver};
use std::sync::Mutex;

use ha_domain::canonical::{
    device_id_derive, CapabilitiesRecord, DeviceId, EntityId, EntityRecord, LogicalDeviceRecord,
    SourceId, SystemCommand, COMMAND_DEVICE_REMOVE, COMMAND_DEVICE_RENAME,
    COMMAND_ENTITY_RENAME, DEVICE_RECORD_LEN, ENTITY_CAPABILITIES, ENTITY_ENTITY,
    ENTITY_GROUP_ITEM, ENTITY_LOGICAL_DEVICE, ENTITY_PROPERTY_STATE, ENTITY_RECORD_LEN,
    GROUP_ITEM_KEY_LEN, STATE_KEY_LEN,
};
use ha_domain::Error;
use ha_domain::{Domain, DomainHandle, DomainTransaction, FactMeta, Value};


mod removal;
pub use removal::*;
/// Minimal canonical entity access used by Device operations.
///
/// Implemented by `Domain` and `DomainTransaction`, so Device service logic
/// can run either directly or inside one Domain critical section.
pub trait CanonicalStore {
    fn entity_get(&mut self, entity: u32, key: &[u8], out: &mut [u8]) -> Result<(), Error>;
    fn entity_put(
        &mut self,
        entity: u32,
        key: &[u8],
        record: &[u8],
        meta: FactMeta,
    ) -> Result<bool, Error>;
}

impl CanonicalStore for Domain {
    fn entity_get(&mut self, entity: u32, key: &[u8], out: &mut [u8]) -> Result<(), Error> {
        Domain::entity_get(self, entity, key, out)
    }

    fn entity_put(
        &mut self,
        entity: u32,
        key: &[u8],
        record: &[u8],
        meta: FactMeta,
    ) -> Result<bool, Error> {
        Domain::entity_put(self, entity, key, record, meta)
    }
}

impl CanonicalStore for DomainTransaction<'_> {
    fn entity_get(&mut self, entity: u32, key: &[u8], out: &mut [u8]) -> Result<(), Error> {
        DomainTransaction::entity_get(self, entity, key, out)
    }

    fn entity_put(
        &mut self,
        entity: u32,
        key: &[u8],
        record: &[u8],
        meta: FactMeta,
    ) -> Result<bool, Error> {
        DomainTransaction::entity_put(self, entity, key, record, meta)
    }
}

#[derive(Clone, Copy)]
pub struct DeviceDesc<'a> {
    pub source: SourceId,
    pub native_id: &'a str,
    pub parent_native_id: Option<&'a str>,
    pub name: &'a str,
}


fn meta(origin: u8) -> FactMeta {
    FactMeta {
        source: origin,
        value: Value::NONE,
    }
}

fn put_name(name: &mut [u8; 32], value: &str) {
    name.fill(0);
    let bytes = value.as_bytes();
    name[..bytes.len().min(32)].copy_from_slice(&bytes[..bytes.len().min(32)]);
}

fn decode_device(bytes: &[u8; DEVICE_RECORD_LEN]) -> Result<LogicalDeviceRecord, Error> {
    LogicalDeviceRecord::decode(bytes).ok_or(Error::Corrupt)
}

fn entity_owner(bytes: &[u8]) -> Result<u64, Error> {
    EntityRecord::decode(bytes)
        .map(|record| record.device)
        .ok_or(Error::Corrupt)
}

pub fn register<S: CanonicalStore>(
    domain: &mut S,
    origin: u8,
    desc: &DeviceDesc<'_>,
) -> Result<DeviceId, Error> {
    if desc.source == 0 || desc.native_id.is_empty() {
        return Err(Error::InvalidArg);
    }
    let id = device_id_derive(desc.source, desc.native_id.as_bytes());
    if id == 0 {
        return Err(Error::InvalidArg);
    }
    let parent = match desc.parent_native_id.filter(|value| !value.is_empty()) {
        Some(native) => device_id_derive(desc.source, native.as_bytes()),
        None => 0,
    };
    if desc.parent_native_id.is_some_and(|value| !value.is_empty()) && parent == 0 {
        return Err(Error::InvalidArg);
    }

    let key = id.to_le_bytes();
    let mut current = [0u8; DEVICE_RECORD_LEN];
    if domain
        .entity_get(ENTITY_LOGICAL_DEVICE, &key, &mut current)
        .is_ok()
    {
        let mut record = decode_device(&current)?;
        if record.name[0] == 0 && !desc.name.is_empty() {
            put_name(&mut record.name, desc.name);
            let encoded = record.encode();
            domain.entity_put(ENTITY_LOGICAL_DEVICE, &key, &encoded, meta(origin))?;
        }
        return Ok(id);
    }

    let record = LogicalDeviceRecord::new(desc.source, parent, desc.native_id, desc.name);
    let encoded = record.encode();
    domain.entity_put(ENTITY_LOGICAL_DEVICE, &key, &encoded, meta(origin))?;
    Ok(id)
}

pub fn ensure_entity<S: CanonicalStore>(
    domain: &mut S,
    origin: u8,
    device: DeviceId,
    entity: EntityId,
    name: &str,
) -> Result<bool, Error> {
    if device == 0 || entity == 0 {
        return Err(Error::InvalidArg);
    }
    let key = entity.to_le_bytes();
    let mut current = [0u8; ENTITY_RECORD_LEN];
    match domain.entity_get(ENTITY_ENTITY, &key, &mut current) {
        Ok(()) => {
            let owner = entity_owner(&current)?;
            if owner != 0 && owner != device {
                return Err(Error::InvalidState);
            }
            Ok(false)
        }
        Err(Error::NotFound) => {
            let record = EntityRecord::new(device, name);
            let encoded = record.encode();
            domain.entity_put(ENTITY_ENTITY, &key, &encoded, meta(origin))
        }
        Err(error) => Err(error),
    }
}

pub fn set_capabilities<S: CanonicalStore>(
    domain: &mut S,
    origin: u8,
    entity: EntityId,
    capabilities: &CapabilitiesRecord,
) -> Result<bool, Error> {
    if entity == 0 {
        return Err(Error::InvalidArg);
    }
    let mut current = [0u8; ENTITY_RECORD_LEN];
    domain.entity_get(ENTITY_ENTITY, &entity.to_le_bytes(), &mut current)?;
    let owner = entity_owner(&current)?;
    if owner == 0 {
        return Err(Error::InvalidState);
    }
    let encoded = capabilities.encode();
    domain.entity_put(
        ENTITY_CAPABILITIES,
        &entity.to_le_bytes(),
        &encoded,
        meta(origin),
    )
}

pub fn bind_entity<S: CanonicalStore>(
    domain: &mut S,
    origin: u8,
    device: DeviceId,
    entity: EntityId,
) -> Result<bool, Error> {
    if device == 0 || entity == 0 {
        return Err(Error::InvalidArg);
    }
    let key = entity.to_le_bytes();
    let mut record = [0u8; ha_domain::canonical::ENTITY_RECORD_LEN];
    domain.entity_get(ENTITY_ENTITY, &key, &mut record)?;
    let owner = entity_owner(&record)?;
    if owner == device {
        return Ok(false);
    }
    if owner != 0 {
        return Err(Error::InvalidState);
    }
    record[..8].copy_from_slice(&device.to_le_bytes());
    domain.entity_put(ENTITY_ENTITY, &key, &record, meta(origin))
}

pub fn rename<S: CanonicalStore>(
    domain: &mut S,
    origin: u8,
    device: DeviceId,
    name: &str,
) -> Result<bool, Error> {
    if device == 0 {
        return Err(Error::InvalidArg);
    }
    let key = device.to_le_bytes();
    let mut current = [0u8; DEVICE_RECORD_LEN];
    domain.entity_get(ENTITY_LOGICAL_DEVICE, &key, &mut current)?;
    let mut record = decode_device(&current)?;
    put_name(&mut record.name, name);
    let encoded = record.encode();
    domain.entity_put(ENTITY_LOGICAL_DEVICE, &key, &encoded, meta(origin))
}

pub fn rename_entity<S: CanonicalStore>(
    domain: &mut S,
    origin: u8,
    entity: EntityId,
    name: &str,
) -> Result<bool, Error> {
    if entity == 0 {
        return Err(Error::InvalidArg);
    }
    let key = entity.to_le_bytes();
    let mut current = [0u8; ENTITY_RECORD_LEN];
    domain.entity_get(ENTITY_ENTITY, &key, &mut current)?;
    let device = entity_owner(&current)?;
    let record = EntityRecord::new(device, name).encode();
    domain.entity_put(ENTITY_ENTITY, &key, &record, meta(origin))
}


enum DeviceRequest {
    RenameEntity {
        entity: EntityId,
        name: String,
        source: u8,
    },
    Rename {
        device: DeviceId,
        name: String,
        source: u8,
    },
    Remove {
        device: DeviceId,
        source: u8,
    },
}

/// Register lifecycle commands. Executors only enqueue; the task performs
/// flash/canonical writes outside the transport task.
pub fn start(domain: DomainHandle) -> Result<(), String> {
    let (sender, receiver) = sync_channel(8);
    let rename_entity_tx = sender.clone();
    domain
        .register_command_with_source(COMMAND_ENTITY_RENAME, move |args, source| {
            let Some(SystemCommand::EntityRename { entity, name }) =
                SystemCommand::decode(COMMAND_ENTITY_RENAME, args)
            else {
                return Err(Error::InvalidSize);
            };
            rename_entity_tx
                .try_send(DeviceRequest::RenameEntity {
                    entity,
                    name,
                    source,
                })
                .map_err(|_| Error::NoSpace)
        })
        .map_err(|error| format!("device entity rename command: {error:?}"))?;
    let rename_tx = sender.clone();
    domain
        .register_command_with_source(COMMAND_DEVICE_RENAME, move |args, source| {
            let Some(SystemCommand::DeviceRename { device, name }) =
                SystemCommand::decode(COMMAND_DEVICE_RENAME, args)
            else {
                return Err(Error::InvalidSize);
            };
            rename_tx
                .try_send(DeviceRequest::Rename {
                    device,
                    name,
                    source,
                })
                .map_err(|_| Error::NoSpace)
        })
        .map_err(|error| format!("device rename command: {error:?}"))?;
    let remove_tx = sender;
    domain
        .register_command_with_source(COMMAND_DEVICE_REMOVE, move |args, source| {
            let Some(SystemCommand::DeviceRemove { device }) =
                SystemCommand::decode(COMMAND_DEVICE_REMOVE, args)
            else {
                return Err(Error::InvalidSize);
            };
            remove_tx
                .try_send(DeviceRequest::Remove { device, source })
                .map_err(|_| Error::NoSpace)
        })
        .map_err(|error| format!("device remove command: {error:?}"))?;
    std::thread::Builder::new()
        .name("device".into())
        .stack_size(4096)
        .spawn(move || run(domain, receiver))
        .map_err(|error| format!("device task: {error:?}"))?;
    Ok(())
}

fn run(domain: DomainHandle, receiver: Receiver<DeviceRequest>) {
    while let Ok(request) = receiver.recv() {
        match request {
            DeviceRequest::RenameEntity {
                entity,
                name,
                source,
            } => {
                if let Err(error) =
                    domain.transaction(|transaction| rename_entity(transaction, source, entity, &name))
                {
                    log::warn!("device: entity rename failed: {error:?}");
                }
            }
            DeviceRequest::Rename {
                device,
                name,
                source,
            } => {
                if let Err(error) =
                    domain.transaction(|transaction| rename(transaction, source, device, &name))
                {
                    log::warn!("device: rename failed: {error:?}");
                }
            }
            DeviceRequest::Remove { device, source } => {
                if let Err(error) = remove(&domain, source, device) {
                    log::warn!("device: remove failed: {error:?}");
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ha_domain::{Backing, EntityDesc};
    use std::sync::atomic::{AtomicUsize, Ordering};

    static REMOVED: AtomicUsize = AtomicUsize::new(0);

    fn remover(_native: &[u8]) -> Result<NativeRemoval, Error> {
        REMOVED.fetch_add(1, Ordering::Relaxed);
        Ok(NativeRemoval::Removed)
    }

    fn absent_remover(_native: &[u8]) -> Result<NativeRemoval, Error> {
        Ok(NativeRemoval::AlreadyAbsent)
    }

    fn failing_remover(_native: &[u8]) -> Result<NativeRemoval, Error> {
        Err(Error::InvalidState)
    }

    fn handle(domain: Domain) -> DomainHandle {
        DomainHandle::new(domain)
    }

    fn domain() -> Domain {
        let mut domain = Domain::new(8, 4, 32).unwrap();
        for (entity, key, record, capacity) in [
            (ENTITY_LOGICAL_DEVICE, 8, DEVICE_RECORD_LEN, 8),
            (ENTITY_ENTITY, 8, ha_domain::canonical::ENTITY_RECORD_LEN, 8),
            (
                ENTITY_CAPABILITIES,
                8,
                ha_domain::canonical::CAPABILITIES_LEN,
                8,
            ),
            (ENTITY_PROPERTY_STATE, STATE_KEY_LEN, 8, 8),
            (ENTITY_GROUP_ITEM, GROUP_ITEM_KEY_LEN, 36, 8),
        ] {
            domain
                .register_entity(EntityDesc {
                    entity,
                    key_size: key,
                    record_size: record,
                    capacity,
                    backing: Backing::Ram,
                    persist_key: None,
                })
                .unwrap();
        }
        domain
    }

    #[test]
    fn start_handles_device_rename_and_remove_commands() {
        let mut raw = domain();
        let desc = DeviceDesc {
            source: 7,
            native_id: "cmd-device",
            parent_native_id: None,
            name: "old",
        };
        let id = register(&mut raw, 2, &desc).unwrap();
        register_remover(7, remover).unwrap();
        let domain = handle(raw);
        start(domain.clone()).unwrap();
        domain
            .post_system(
                SystemCommand::DeviceRename {
                    device: id,
                    name: "new".to_string(),
                },
                2,
            )
            .unwrap();
        let mut record = [0u8; DEVICE_RECORD_LEN];
        for _ in 0..50 {
            domain
                .entity_get(ENTITY_LOGICAL_DEVICE, &id.to_le_bytes(), &mut record)
                .unwrap();
            if decode_device(&record).unwrap().name[..3] == *b"new" {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        assert_eq!(&decode_device(&record).unwrap().name[..3], b"new");
        domain
            .post_system(SystemCommand::DeviceRemove { device: id }, 2)
            .unwrap();
        for _ in 0..50 {
            if domain
                .entity_meta(ENTITY_LOGICAL_DEVICE, &id.to_le_bytes())
                .is_err()
            {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        assert!(domain
            .entity_meta(ENTITY_LOGICAL_DEVICE, &id.to_le_bytes())
            .is_err());
    }

    #[test]
    fn register_is_idempotent_and_keeps_the_initial_name() {
        let mut domain = domain();
        let desc = DeviceDesc {
            source: 1,
            native_id: "abc",
            parent_native_id: None,
            name: "lamp",
        };
        let id = register(&mut domain, 2, &desc).unwrap();
        let renamed = DeviceDesc {
            name: "other",
            ..desc
        };
        assert_eq!(register(&mut domain, 2, &renamed), Ok(id));
        let key = id.to_le_bytes();
        let mut bytes = [0u8; DEVICE_RECORD_LEN];
        domain
            .entity_get(ENTITY_LOGICAL_DEVICE, &key, &mut bytes)
            .unwrap();
        assert_eq!(&bytes[44..48], b"lamp");
    }

    #[test]
    fn bind_rejects_reassignment_and_missing_entities() {
        let mut domain = domain();
        let a = register(
            &mut domain,
            2,
            &DeviceDesc {
                source: 1,
                native_id: "a",
                parent_native_id: None,
                name: "",
            },
        )
        .unwrap();
        let b = register(
            &mut domain,
            2,
            &DeviceDesc {
                source: 1,
                native_id: "b",
                parent_native_id: None,
                name: "",
            },
        )
        .unwrap();
        let entity: u64 = 7;
        let mut record = [0u8; ha_domain::canonical::ENTITY_RECORD_LEN];
        domain
            .entity_put(ENTITY_ENTITY, &entity.to_le_bytes(), &record, meta(2))
            .unwrap();
        assert_eq!(bind_entity(&mut domain, 2, a, entity), Ok(true));
        assert_eq!(bind_entity(&mut domain, 2, a, entity), Ok(false));
        assert_eq!(
            bind_entity(&mut domain, 2, b, entity),
            Err(Error::InvalidState)
        );
        record[..8].copy_from_slice(&a.to_le_bytes());
        assert_eq!(bind_entity(&mut domain, 2, b, 8), Err(Error::NotFound));
    }

    fn add_entity(domain: &mut Domain, device: DeviceId, entity: EntityId) {
        let mut record = [0u8; ENTITY_RECORD_LEN];
        record[..8].copy_from_slice(&device.to_le_bytes());
        domain
            .entity_put(ENTITY_ENTITY, &entity.to_le_bytes(), &record, meta(2))
            .unwrap();
        let caps = CapabilitiesRecord::default().encode();
        domain
            .entity_put(ENTITY_CAPABILITIES, &entity.to_le_bytes(), &caps, meta(2))
            .unwrap();
        let state = ha_domain::canonical::StateKey {
            entity,
            property: 1,
        }
        .to_bytes();
        domain
            .entity_put(ENTITY_PROPERTY_STATE, &state, &[0u8; 8], meta(2))
            .unwrap();
        let mut group = [0u8; GROUP_ITEM_KEY_LEN];
        group[8..16].copy_from_slice(&entity.to_le_bytes());
        domain
            .entity_put(ENTITY_GROUP_ITEM, &group, &[0u8; 36], meta(2))
            .unwrap();
    }

    fn add_entity_handle(domain: &DomainHandle, device: DeviceId, entity: EntityId) {
        let mut record = [0u8; ENTITY_RECORD_LEN];
        record[..8].copy_from_slice(&device.to_le_bytes());
        domain
            .entity_put(ENTITY_ENTITY, &entity.to_le_bytes(), &record, meta(2))
            .unwrap();
        let caps = CapabilitiesRecord::default().encode();
        domain
            .entity_put(ENTITY_CAPABILITIES, &entity.to_le_bytes(), &caps, meta(2))
            .unwrap();
        let state = ha_domain::canonical::StateKey {
            entity,
            property: 1,
        }
        .to_bytes();
        domain
            .entity_put(ENTITY_PROPERTY_STATE, &state, &[0u8; 8], meta(2))
            .unwrap();
        let mut group = [0u8; GROUP_ITEM_KEY_LEN];
        group[8..16].copy_from_slice(&entity.to_le_bytes());
        domain
            .entity_put(ENTITY_GROUP_ITEM, &group, &[0u8; 36], meta(2))
            .unwrap();
    }

    #[test]
    fn ensure_entity_and_capabilities_are_device_owned() {
        let mut domain = domain();
        let id = register(
            &mut domain,
            2,
            &DeviceDesc {
                source: 1,
                native_id: "ensure",
                parent_native_id: None,
                name: "lamp",
            },
        )
        .unwrap();
        let entity = 7;
        assert!(ensure_entity(&mut domain, 2, id, entity, "lamp").unwrap());
        assert!(!ensure_entity(&mut domain, 2, id, entity, "other").unwrap());
        let caps = CapabilitiesRecord::default();
        assert!(set_capabilities(&mut domain, 2, entity, &caps).unwrap());
        assert!(domain
            .entity_get(
                ENTITY_CAPABILITIES,
                &entity.to_le_bytes(),
                &mut [0u8; ha_domain::canonical::CAPABILITIES_LEN]
            )
            .is_ok());
    }

    #[test]
    fn ensure_entity_rejects_foreign_owner_without_mutation() {
        let mut domain = domain();
        let owner = register(
            &mut domain,
            2,
            &DeviceDesc {
                source: 1,
                native_id: "owner",
                parent_native_id: None,
                name: "",
            },
        )
        .unwrap();
        let other = register(
            &mut domain,
            2,
            &DeviceDesc {
                source: 1,
                native_id: "other",
                parent_native_id: None,
                name: "",
            },
        )
        .unwrap();
        let entity: u64 = 7;
        let mut record = [0u8; ENTITY_RECORD_LEN];
        record[..8].copy_from_slice(&owner.to_le_bytes());
        domain
            .entity_put(ENTITY_ENTITY, &entity.to_le_bytes(), &record, meta(2))
            .unwrap();

        assert_eq!(
            ensure_entity(&mut domain, 2, other, entity, "replacement"),
            Err(Error::InvalidState)
        );
        let mut current = [0u8; ENTITY_RECORD_LEN];
        domain
            .entity_get(ENTITY_ENTITY, &entity.to_le_bytes(), &mut current)
            .unwrap();
        assert_eq!(
            entity_owner(&current).unwrap(),
            owner
        );
        assert_eq!(&current[8..], &record[8..]);
    }

    #[test]
    fn set_capabilities_requires_an_existing_owned_entity() {
        let mut domain = domain();
        let caps = CapabilitiesRecord::default();

        assert_eq!(
            set_capabilities(&mut domain, 2, 7, &caps),
            Err(Error::NotFound)
        );

        let mut record = [0u8; ENTITY_RECORD_LEN];
        domain
            .entity_put(ENTITY_ENTITY, &7u64.to_le_bytes(), &record, meta(2))
            .unwrap();
        assert_eq!(
            set_capabilities(&mut domain, 2, 7, &caps),
            Err(Error::InvalidState)
        );

        record[..8].copy_from_slice(&9u64.to_le_bytes());
        domain
            .entity_put(ENTITY_ENTITY, &7u64.to_le_bytes(), &record, meta(2))
            .unwrap();
        assert!(set_capabilities(&mut domain, 2, 7, &caps).unwrap());
    }

    #[test]
    fn remove_calls_the_source_remover_then_cascades_canonical_records() {
        let mut domain = domain();
        register_remover(1, remover).unwrap();
        let id = register(
            &mut domain,
            2,
            &DeviceDesc {
                source: 1,
                native_id: "abc",
                parent_native_id: None,
                name: "lamp",
            },
        )
        .unwrap();
        let entity: u64 = 7;
        add_entity(&mut domain, id, entity);
        let domain = handle(domain);
        let plan = prepare_remove(&domain, id).unwrap();
        let mut ticket = invoke_remover(plan).unwrap();
        assert!(remove_canonical(&domain, 2, &mut ticket).unwrap() >= 5);
        assert!(domain
            .entity_get(ENTITY_LOGICAL_DEVICE, &id.to_le_bytes(), &mut [0u8; 80])
            .is_err());
        assert!(domain
            .entity_get(ENTITY_ENTITY, &entity.to_le_bytes(), &mut [0u8; 36])
            .is_err());
        assert!(remove_canonical(&domain, 2, &mut ticket).unwrap() == 0);
    }

    #[test]
    fn stale_plan_does_not_delete_changed_or_new_records() {
        let mut domain = domain();
        register_remover(1, remover).unwrap();
        let id = register(
            &mut domain,
            2,
            &DeviceDesc {
                source: 1,
                native_id: "stale",
                parent_native_id: None,
                name: "lamp",
            },
        )
        .unwrap();
        let entity = 7;
        add_entity(&mut domain, id, entity);
        let domain = handle(domain);
        let plan = prepare_remove(&domain, id).unwrap();
        let mut ticket = invoke_remover(plan).unwrap();

        let mut record = [0u8; ENTITY_RECORD_LEN];
        domain
            .entity_get(ENTITY_ENTITY, &entity.to_le_bytes(), &mut record)
            .unwrap();
        record[8] = 1;
        domain
            .entity_put(ENTITY_ENTITY, &entity.to_le_bytes(), &record, meta(2))
            .unwrap();
        assert_eq!(
            remove_canonical(&domain, 2, &mut ticket),
            Err(RemovalError::StalePlan)
        );
        assert!(domain
            .entity_get(ENTITY_ENTITY, &entity.to_le_bytes(), &mut record)
            .is_ok());
    }

    #[test]
    fn changed_ownership_after_plan_is_stale() {
        let mut domain = domain();
        register_remover(1, remover).unwrap();
        let id = register(
            &mut domain,
            2,
            &DeviceDesc {
                source: 1,
                native_id: "owner-change",
                parent_native_id: None,
                name: "lamp",
            },
        )
        .unwrap();
        let entity = 7;
        add_entity(&mut domain, id, entity);
        let domain = handle(domain);
        let plan = prepare_remove(&domain, id).unwrap();
        let mut ticket = invoke_remover(plan).unwrap();

        let mut record = [0u8; ENTITY_RECORD_LEN];
        domain
            .entity_get(ENTITY_ENTITY, &entity.to_le_bytes(), &mut record)
            .unwrap();
        record[..8].copy_from_slice(&8u64.to_le_bytes());
        domain
            .entity_put(ENTITY_ENTITY, &entity.to_le_bytes(), &record, meta(2))
            .unwrap();
        assert_eq!(
            remove_canonical(&domain, 2, &mut ticket),
            Err(RemovalError::StalePlan)
        );
        assert!(domain
            .entity_get(ENTITY_ENTITY, &entity.to_le_bytes(), &mut record)
            .is_ok());
    }

    #[test]
    fn completed_progress_is_skipped_and_ticket_retry_is_safe() {
        let mut domain = domain();
        register_remover(1, remover).unwrap();
        let id = register(
            &mut domain,
            2,
            &DeviceDesc {
                source: 1,
                native_id: "progress",
                parent_native_id: None,
                name: "lamp",
            },
        )
        .unwrap();
        let entity = 7;
        add_entity(&mut domain, id, entity);
        let domain = handle(domain);
        let plan = prepare_remove(&domain, id).unwrap();
        let mut ticket = invoke_remover(plan).unwrap();
        let first = ticket.plan.records[0].clone();
        domain
            .entity_remove(first.entity, &first.key, meta(2))
            .unwrap();
        ticket.progress.mark(0);
        assert!(remove_canonical(&domain, 2, &mut ticket).unwrap() >= 4);
        assert!(remove_canonical(&domain, 2, &mut ticket).unwrap() == 0);
    }

    #[test]
    fn failed_removal_does_not_mark_progress() {
        let mut domain = domain();
        register_remover(1, remover).unwrap();
        let id = register(
            &mut domain,
            2,
            &DeviceDesc {
                source: 1,
                native_id: "failed-progress",
                parent_native_id: None,
                name: "lamp",
            },
        )
        .unwrap();
        add_entity(&mut domain, id, 7);
        let domain = handle(domain);
        let plan = prepare_remove(&domain, id).unwrap();
        let mut ticket = invoke_remover(plan).unwrap();

        assert_eq!(
            remove_canonical(&domain, 32, &mut ticket),
            Err(RemovalError::Canonical(Error::InvalidArg))
        );
        assert!(!ticket.progress.is_done(0));
        assert!(domain
            .entity_get(
                ENTITY_ENTITY,
                &7u64.to_le_bytes(),
                &mut [0u8; ENTITY_RECORD_LEN]
            )
            .is_ok());
    }

    #[test]
    fn missing_without_progress_or_reappearing_record_is_stale() {
        let mut domain = domain();
        register_remover(1, remover).unwrap();
        let id = register(
            &mut domain,
            2,
            &DeviceDesc {
                source: 1,
                native_id: "missing",
                parent_native_id: None,
                name: "lamp",
            },
        )
        .unwrap();
        let entity = 7;
        add_entity(&mut domain, id, entity);
        let domain = handle(domain);

        let plan = prepare_remove(&domain, id).unwrap();
        let mut missing_ticket = invoke_remover(plan).unwrap();
        let first = missing_ticket.plan.records[0].clone();
        domain
            .entity_remove(first.entity, &first.key, meta(2))
            .unwrap();
        assert_eq!(
            remove_canonical(&domain, 2, &mut missing_ticket),
            Err(RemovalError::StalePlan)
        );

        let plan = prepare_remove(&domain, id).unwrap();
        let mut reappearing_ticket = invoke_remover(plan).unwrap();
        reappearing_ticket.progress.mark(0);
        assert_eq!(
            remove_canonical(&domain, 2, &mut reappearing_ticket),
            Err(RemovalError::StalePlan)
        );
    }

    #[test]
    fn new_owned_entity_after_plan_is_stale() {
        let mut domain = domain();
        register_remover(1, remover).unwrap();
        let id = register(
            &mut domain,
            2,
            &DeviceDesc {
                source: 1,
                native_id: "new-entity",
                parent_native_id: None,
                name: "lamp",
            },
        )
        .unwrap();
        add_entity(&mut domain, id, 7);
        let domain = handle(domain);
        let plan = prepare_remove(&domain, id).unwrap();
        let mut ticket = invoke_remover(plan).unwrap();
        add_entity_handle(&domain, id, 8);
        assert_eq!(
            remove_canonical(&domain, 2, &mut ticket),
            Err(RemovalError::StalePlan)
        );
        assert!(domain
            .entity_get(
                ENTITY_ENTITY,
                &7u64.to_le_bytes(),
                &mut [0u8; ENTITY_RECORD_LEN]
            )
            .is_ok());
    }

    #[test]
    fn prepare_remove_snapshot_error_does_not_mutate_domain() {
        let mut domain = Domain::new(16, 4, 32).unwrap();
        domain
            .register_entity(EntityDesc {
                entity: ENTITY_LOGICAL_DEVICE,
                key_size: 8,
                record_size: DEVICE_RECORD_LEN,
                capacity: 1,
                backing: Backing::Ram,
                persist_key: None,
            })
            .unwrap();
        domain
            .register_entity(EntityDesc {
                entity: ENTITY_ENTITY,
                key_size: 8,
                record_size: ENTITY_RECORD_LEN,
                capacity: 512,
                backing: Backing::Ram,
                persist_key: None,
            })
            .unwrap();
        let id = register(
            &mut domain,
            2,
            &DeviceDesc {
                source: 1,
                native_id: "oversized",
                parent_native_id: None,
                name: "lamp",
            },
        )
        .unwrap();
        for index in 0..410u64 {
            let mut key = [0u8; 8];
            key.copy_from_slice(&index.to_le_bytes());
            domain
                .entity_put(ENTITY_ENTITY, &key, &[0u8; ENTITY_RECORD_LEN], meta(2))
                .unwrap();
        }
        let domain = handle(domain);
        assert_eq!(
            prepare_remove(&domain, id),
            Err(RemovalError::Canonical(Error::InvalidSize))
        );
        assert!(domain
            .entity_get(
                ENTITY_LOGICAL_DEVICE,
                &id.to_le_bytes(),
                &mut [0u8; DEVICE_RECORD_LEN]
            )
            .is_ok());
        assert!(domain
            .entity_get(ENTITY_ENTITY, &[0u8; 8], &mut [0u8; ENTITY_RECORD_LEN])
            .is_ok());
    }

    #[test]
    fn failed_remover_leaves_canonical_state_untouched() {
        let mut domain = domain();
        register_remover(3, failing_remover).unwrap();
        let id = register(
            &mut domain,
            2,
            &DeviceDesc {
                source: 3,
                native_id: "failing-remover",
                parent_native_id: None,
                name: "lamp",
            },
        )
        .unwrap();
        add_entity(&mut domain, id, 7);
        let domain = handle(domain);
        let plan = prepare_remove(&domain, id).unwrap();

        assert_eq!(
            invoke_remover(plan),
            Err(RemovalError::Remover(Error::InvalidState))
        );
        assert!(domain
            .entity_get(
                ENTITY_LOGICAL_DEVICE,
                &id.to_le_bytes(),
                &mut [0u8; DEVICE_RECORD_LEN]
            )
            .is_ok());
        assert!(domain
            .entity_get(
                ENTITY_ENTITY,
                &7u64.to_le_bytes(),
                &mut [0u8; ENTITY_RECORD_LEN]
            )
            .is_ok());
    }

    #[test]
    fn already_absent_remover_is_successful() {
        let mut domain = domain();
        register_remover(2, absent_remover).unwrap();
        let id = register(
            &mut domain,
            2,
            &DeviceDesc {
                source: 2,
                native_id: "absent",
                parent_native_id: None,
                name: "lamp",
            },
        )
        .unwrap();
        let domain = handle(domain);
        let plan = prepare_remove(&domain, id).unwrap();
        let mut ticket = invoke_remover(plan).unwrap();
        assert_eq!(ticket.native_removal(), NativeRemoval::AlreadyAbsent);
        assert!(remove_canonical(&domain, 2, &mut ticket).unwrap() >= 1);
    }
}