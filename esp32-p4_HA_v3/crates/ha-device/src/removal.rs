use super::*;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NativeRemoval {
    Removed,
    AlreadyAbsent,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RemovalError {
    Remover(Error),
    Canonical(Error),
    Progress(Error),
    StalePlan,
}

impl From<Error> for RemovalError {
    fn from(error: Error) -> Self {
        Self::Canonical(error)
    }
}

impl From<RemovalError> for Error {
    fn from(error: RemovalError) -> Self {
        match error {
            RemovalError::Remover(error)
            | RemovalError::Canonical(error)
            | RemovalError::Progress(error) => error,
            RemovalError::StalePlan => Error::InvalidState,
        }
    }
}

pub type Operation = fn(&[u8]) -> Result<NativeRemoval, Error>;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RemovalRecord {
    pub entity: u32,
    pub key: Vec<u8>,
    pub version: u32,
}

#[derive(Debug, PartialEq, Eq)]
pub struct RemovalPlan {
    device: DeviceId,
    source: SourceId,
    native_id: Vec<u8>,
    device_version: u32,
    pub(crate) records: Vec<RemovalRecord>,
}

#[derive(Debug, PartialEq, Eq)]
pub(crate) struct RemovalProgress {
    bits: Vec<u8>,
}

#[derive(Debug, PartialEq, Eq)]
pub struct RemovalTicket {
    pub(crate) plan: RemovalPlan,
    native: NativeRemoval,
    pub(crate) progress: RemovalProgress,
}

impl RemovalProgress {
    fn new(records: usize) -> Result<Self, Error> {
        let bytes = records.checked_add(7).ok_or(Error::Overflow)? / 8;
        let mut bits = Vec::new();
        bits.try_reserve_exact(bytes).map_err(|_| Error::NoMemory)?;
        bits.resize(bytes, 0);
        Ok(Self { bits })
    }

    pub(crate) fn is_done(&self, index: usize) -> bool {
        self.bits
            .get(index / 8)
            .is_some_and(|byte| byte & (1 << (index % 8)) != 0)
    }

    pub(crate) fn mark(&mut self, index: usize) {
        if let Some(byte) = self.bits.get_mut(index / 8) {
            *byte |= 1 << (index % 8);
        }
    }
}

const REMOVERS_MAX: usize = 4;
const REMOVAL_RECORDS_MAX: usize = 1024;

struct Remover {
    source: SourceId,
    operation: Operation,
}

static REMOVERS: Mutex<Vec<Remover>> = Mutex::new(Vec::new());

pub fn register_remover(source: SourceId, operation: Operation) -> Result<(), Error> {
    if source == 0 {
        return Err(Error::InvalidArg);
    }
    let mut removers = REMOVERS.lock().unwrap();
    if let Some(existing) = removers.iter_mut().find(|entry| entry.source == source) {
        existing.operation = operation;
        return Ok(());
    }
    if removers.len() == REMOVERS_MAX {
        return Err(Error::NoSpace);
    }
    removers.push(Remover { source, operation });
    Ok(())
}

fn remover(source: SourceId) -> Option<Operation> {
    REMOVERS
        .lock()
        .unwrap()
        .iter()
        .find(|entry| entry.source == source)
        .map(|entry| entry.operation)
}

fn push_record(
    transaction: &mut DomainTransaction<'_>,
    entity: u32,
    key: &[u8],
    records: &mut Vec<RemovalRecord>,
) -> Result<(), RemovalError> {
    if records.len() == REMOVAL_RECORDS_MAX {
        return Err(RemovalError::Canonical(Error::NoSpace));
    }
    let version = transaction.entity_meta(entity, key)?.version;
    records.push(RemovalRecord {
        entity,
        key: key.to_vec(),
        version,
    });
    Ok(())
}

pub fn prepare_remove(
    domain: &DomainHandle,
    device: DeviceId,
) -> Result<RemovalPlan, RemovalError> {
    if device == 0 {
        return Err(RemovalError::Canonical(Error::InvalidArg));
    }
    domain.transaction::<RemovalPlan, RemovalError>(|transaction| {
        let key = device.to_le_bytes();
        let mut current = [0u8; DEVICE_RECORD_LEN];
        transaction.entity_get(ENTITY_LOGICAL_DEVICE, &key, &mut current)?;
        let record = decode_device(&current)?;
        let device_version = transaction
            .entity_meta(ENTITY_LOGICAL_DEVICE, &key)?
            .version;
        let native_len = record
            .native_id
            .iter()
            .position(|byte| *byte == 0)
            .unwrap_or(record.native_id.len());
        let native_id = record.native_id[..native_len].to_vec();

        let entity_snapshot = transaction.entity_snapshot(ENTITY_ENTITY)?;
        let state_snapshot = transaction.entity_snapshot(ENTITY_PROPERTY_STATE)?;
        let group_item_snapshot = transaction.entity_snapshot(ENTITY_GROUP_ITEM)?;

        let mut entities = Vec::new();
        for index in 0..entity_snapshot.len() {
            let key = entity_snapshot.key(index).expect("entity snapshot key");
            let value = entity_snapshot
                .record(index)
                .expect("entity snapshot record");
            if key.len() == 8
                && value.len() >= 8
                && entity_owner(value)? == device
            {
                if entities.len() == REMOVAL_RECORDS_MAX {
                    return Err(RemovalError::Canonical(Error::NoSpace));
                }
                entities.push(u64::from_le_bytes(key.try_into().expect("entity key")));
            }
        }
        entities.sort_unstable();

        let mut records = Vec::new();
        for entity in entities {
            let entity_bytes = entity.to_le_bytes();
            let mut states = Vec::new();
            let mut group_items = Vec::new();
            for index in 0..state_snapshot.len() {
                let key = state_snapshot.key(index).expect("state snapshot key");
                if key.len() == STATE_KEY_LEN && key[..8] == entity_bytes {
                    if states.len() == REMOVAL_RECORDS_MAX {
                        return Err(RemovalError::Canonical(Error::NoSpace));
                    }
                    states.push(key.to_vec());
                }
            }
            for index in 0..group_item_snapshot.len() {
                let key = group_item_snapshot
                    .key(index)
                    .expect("group item snapshot key");
                if key.len() == GROUP_ITEM_KEY_LEN && key[8..16] == entity_bytes {
                    if group_items.len() == REMOVAL_RECORDS_MAX {
                        return Err(RemovalError::Canonical(Error::NoSpace));
                    }
                    group_items.push(key.to_vec());
                }
            }
            states.sort();
            group_items.sort();
            for state in states {
                push_record(transaction, ENTITY_PROPERTY_STATE, &state, &mut records)?;
            }
            for item in group_items {
                push_record(transaction, ENTITY_GROUP_ITEM, &item, &mut records)?;
            }
            match transaction.entity_meta(ENTITY_CAPABILITIES, &entity_bytes) {
                Ok(_) => {
                    push_record(
                        transaction,
                        ENTITY_CAPABILITIES,
                        &entity_bytes,
                        &mut records,
                    )?;
                }
                Err(Error::NotFound) => {}
                Err(error) => return Err(error.into()),
            }
            push_record(transaction, ENTITY_ENTITY, &entity_bytes, &mut records)?;
        }
        push_record(transaction, ENTITY_LOGICAL_DEVICE, &key, &mut records)?;

        Ok(RemovalPlan {
            device,
            source: record.source,
            native_id,
            device_version,
            records,
        })
    })
}
fn plan_has(plan: &RemovalPlan, entity: u32, key: &[u8]) -> bool {
    plan.records
        .iter()
        .any(|record| record.entity == entity && record.key == key)
}

fn plan_owned_entity(plan: &RemovalPlan, entity: EntityId) -> bool {
    plan.records.iter().any(|record| {
        record.entity == ENTITY_ENTITY
            && record.key.len() == 8
            && u64::from_le_bytes(record.key[..8].try_into().expect("entity key")) == entity
    })
}

fn validate_plan(
    transaction: &mut DomainTransaction<'_>,
    plan: &RemovalPlan,
    progress: &RemovalProgress,
) -> Result<(), RemovalError> {
    for (index, planned) in plan.records.iter().enumerate() {
        let done = progress.is_done(index);
        match transaction.entity_meta(planned.entity, &planned.key) {
            Ok(meta) => {
                if done
                    || meta.version != planned.version
                    || (planned.entity == ENTITY_LOGICAL_DEVICE
                        && meta.version != plan.device_version)
                {
                    return Err(RemovalError::StalePlan);
                }
                if planned.entity == ENTITY_ENTITY {
                    let mut record = [0u8; ENTITY_RECORD_LEN];
                    transaction.entity_get(ENTITY_ENTITY, &planned.key, &mut record)?;
                    let owner = entity_owner(&record)?;
                    if owner != plan.device {
                        return Err(RemovalError::StalePlan);
                    }
                } else if planned.entity == ENTITY_LOGICAL_DEVICE {
                    let mut record = [0u8; DEVICE_RECORD_LEN];
                    transaction.entity_get(ENTITY_LOGICAL_DEVICE, &planned.key, &mut record)?;
                    let current = decode_device(&record)?;
                    let native_len = current
                        .native_id
                        .iter()
                        .position(|byte| *byte == 0)
                        .unwrap_or(current.native_id.len());
                    if current.source != plan.source
                        || current.native_id[..native_len] != plan.native_id[..]
                    {
                        return Err(RemovalError::StalePlan);
                    }
                }
            }
            Err(Error::NotFound) if done => {}
            Err(Error::NotFound) => return Err(RemovalError::StalePlan),
            Err(error) => return Err(error.into()),
        }
    }

    let mut extra = false;
    let entity_snapshot = transaction.entity_snapshot(ENTITY_ENTITY)?;
    for index in 0..entity_snapshot.len() {
        let key = entity_snapshot.key(index).expect("entity snapshot key");
        let value = entity_snapshot
            .record(index)
            .expect("entity snapshot record");
        if key.len() == 8
            && value.len() >= 8
            && entity_owner(value)? == plan.device
        {
            let entity = u64::from_le_bytes(key.try_into().expect("entity key"));
            if !plan_has(plan, ENTITY_ENTITY, &entity.to_le_bytes()) {
                extra = true;
            }
        }
    }
    let capability_snapshot = transaction.entity_snapshot(ENTITY_CAPABILITIES)?;
    for index in 0..capability_snapshot.len() {
        let key = capability_snapshot
            .key(index)
            .expect("capability snapshot key");
        if key.len() == 8 {
            let entity = u64::from_le_bytes(key.try_into().expect("cap entity"));
            if plan_owned_entity(plan, entity) && !plan_has(plan, ENTITY_CAPABILITIES, key) {
                extra = true;
            }
        }
    }
    let state_snapshot = transaction.entity_snapshot(ENTITY_PROPERTY_STATE)?;
    for index in 0..state_snapshot.len() {
        let key = state_snapshot.key(index).expect("state snapshot key");
        if key.len() >= 8 {
            let entity = u64::from_le_bytes(key[..8].try_into().expect("state entity"));
            if plan_owned_entity(plan, entity) && !plan_has(plan, ENTITY_PROPERTY_STATE, key) {
                extra = true;
            }
        }
    }
    let group_item_snapshot = transaction.entity_snapshot(ENTITY_GROUP_ITEM)?;
    for index in 0..group_item_snapshot.len() {
        let key = group_item_snapshot
            .key(index)
            .expect("group item snapshot key");
        if key.len() == GROUP_ITEM_KEY_LEN {
            let entity = u64::from_le_bytes(key[8..16].try_into().expect("group item entity"));
            if plan_owned_entity(plan, entity) && !plan_has(plan, ENTITY_GROUP_ITEM, key) {
                extra = true;
            }
        }
    }
    if extra {
        return Err(RemovalError::StalePlan);
    }
    Ok(())
}

pub fn invoke_remover(plan: RemovalPlan) -> Result<RemovalTicket, RemovalError> {
    let progress = RemovalProgress::new(plan.records.len()).map_err(RemovalError::Progress)?;
    let operation = remover(plan.source).ok_or(RemovalError::Remover(Error::InvalidState))?;
    let native = operation(&plan.native_id).map_err(RemovalError::Remover)?;
    Ok(RemovalTicket {
        plan,
        native,
        progress,
    })
}

pub fn remove_canonical(
    domain: &DomainHandle,
    origin: u8,
    ticket: &mut RemovalTicket,
) -> Result<usize, RemovalError> {
    domain.transaction::<usize, RemovalError>(|transaction| {
        validate_plan(transaction, &ticket.plan, &ticket.progress)?;
        let mut removed = 0;
        for (index, record) in ticket.plan.records.iter().enumerate() {
            if ticket.progress.is_done(index) {
                continue;
            }
            transaction.entity_remove(record.entity, &record.key, meta(origin))?;
            ticket.progress.mark(index);
            removed += 1;
        }
        Ok(removed)
    })
}

/// Device-service removal: adapter remover + canonical cascade.
pub fn remove(
    domain: &DomainHandle,
    origin: u8,
    device: DeviceId,
) -> Result<usize, Error> {
    let plan = prepare_remove(domain, device)?;
    let mut ticket = invoke_remover(plan)?;
    Ok(remove_canonical(domain, origin, &mut ticket)?)
}

impl RemovalTicket {
    pub fn native_removal(&self) -> NativeRemoval {
        self.native
    }
}