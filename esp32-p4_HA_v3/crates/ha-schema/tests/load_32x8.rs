//! Stage 8 load gate: V2 target park of 32 devices × 8 properties fits the
//! fixed `PROPERTY_STATE` capacity with no silent loss.

use ha_domain::canonical::{
    StateKey, StateRecord, ENTITY_PROPERTY_STATE, SOURCE_ZIGBEE, STATE_RECORD_LEN,
};
use ha_domain::{Domain, DomainHandle, Error, FactMeta, Value};

fn state_meta(value: Value) -> FactMeta {
    FactMeta {
        source: SOURCE_ZIGBEE as u8,
        value,
    }
}

#[test]
fn thirty_two_devices_by_eight_properties_fit_without_silent_loss() {
    let state = ha_schema::manifest()
        .into_iter()
        .find(|desc| desc.entity == ENTITY_PROPERTY_STATE)
        .expect("state table");
    let mut domain = Domain::new(64, 8, 64).expect("domain");
    domain.register_entity(state).expect("state table");
    let domain = DomainHandle::new(domain);

    for device in 0..32u64 {
        for property in 0..8u32 {
            let key = StateKey {
                entity: device,
                property,
            }
            .to_bytes();
            let value = Value::u32((device * 8 + u64::from(property)) as u32);
            let record = StateRecord { value }.encode();
            assert!(
                domain
                    .entity_put(ENTITY_PROPERTY_STATE, &key, &record, state_meta(value))
                    .expect("put state"),
                "device {device} property {property} must be new"
            );
        }
    }

    for device in 0..32u64 {
        for property in 0..8u32 {
            let key = StateKey {
                entity: device,
                property,
            }
            .to_bytes();
            let mut record = [0u8; STATE_RECORD_LEN];
            domain
                .entity_get(ENTITY_PROPERTY_STATE, &key, &mut record)
                .expect("get state");
            let expected = Value::u32((device * 8 + u64::from(property)) as u32);
            assert_eq!(record, StateRecord { value: expected }.encode());
        }
    }

    let snapshot = domain
        .entity_snapshot(ENTITY_PROPERTY_STATE)
        .expect("state snapshot");
    assert_eq!(snapshot.len(), 32 * 8);

    let extra_key = StateKey {
        entity: 32,
        property: 0,
    }
    .to_bytes();
    let extra_record = StateRecord {
        value: Value::u32(0),
    }
    .encode();
    assert_eq!(
        domain.entity_put(
            ENTITY_PROPERTY_STATE,
            &extra_key,
            &extra_record,
            state_meta(Value::NONE)
        ),
        Err(Error::NoSpace),
        "capacity overflow must be explicit"
    );
}
