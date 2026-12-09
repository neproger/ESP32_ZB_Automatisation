//! Snapshot records and the on-demand /model.bin blob.

use super::*;

pub(super) fn build_model_blob(domain: &DomainHandle) -> Result<Vec<u8>, ()> {
    build_blob(domain, true)
}

/// Full browser bootstrap: model and state tables in one HTTP body.
pub(super) fn build_bootstrap_blob(domain: &DomainHandle) -> Result<Vec<u8>, ()> {
    build_blob(domain, false)
}

fn build_blob(domain: &DomainHandle, model_only: bool) -> Result<Vec<u8>, ()> {
    let mut out = Vec::new();
    out.try_reserve(12).map_err(|_| ())?;
    out.extend_from_slice(if model_only { b"HASM" } else { b"HAS1" });
    out.push(1); // WEB_SNAPSHOT_VER
    out.push(0);
    out.extend_from_slice(&0u16.to_le_bytes());
    let count_at = out.len();
    out.extend_from_slice(&0u32.to_le_bytes());
    let mut count = 0u32;
    for schema in ha_web::SCHEMA
        .iter()
        .filter(|entry| !model_only || entry.model)
    {
        let Ok(snapshot) = domain.entity_snapshot(u32::from(schema.entity)) else {
            return Err(());
        };
        for index in 0..snapshot.len() {
            let (Some(key), Some(record)) = (snapshot.key(index), snapshot.record(index)) else {
                return Err(());
            };
            if key.len() != schema.key_size || record.len() != schema.record_size {
                return Err(());
            }
            out.try_reserve(1 + key.len() + record.len())
                .map_err(|_| ())?;
            out.push(schema.entity);
            out.extend_from_slice(key);
            out.extend_from_slice(record);
            count = count.checked_add(1).ok_or(())?;
        }
    }
    out[count_at..count_at + 4].copy_from_slice(&count.to_le_bytes());
    Ok(out)
}
