//! Domain storage provider over the `domain` flash partition.
//!
//! The C bridge only exposes raw partition read/write/erase; Domain owns the
//! table layout and persistence policy.

use ha_domain::{Backing, EntityDesc, StorageBackend, StorageProvider};
use micro_db::{FlashError, Geometry, NorFlash, RamFlashStorage, RamStorage, RegionManager};

struct CFlash;

impl NorFlash for CFlash {
    fn capacity(&self) -> usize {
        unsafe { ha_domain_size() as usize }
    }

    fn erase_size(&self) -> usize {
        4096
    }

    fn read(&self, offset: usize, out: &mut [u8]) -> Result<(), FlashError> {
        if unsafe { ha_domain_read(offset as u32, out.as_mut_ptr(), out.len()) } == 0 {
            Ok(())
        } else {
            Err(FlashError::Io)
        }
    }

    fn write(&mut self, offset: usize, data: &[u8]) -> Result<(), FlashError> {
        if unsafe { ha_domain_write(offset as u32, data.as_ptr(), data.len()) } == 0 {
            Ok(())
        } else {
            Err(FlashError::Io)
        }
    }

    fn erase(&mut self, offset: usize, len: usize) -> Result<(), FlashError> {
        if unsafe { ha_domain_erase(offset as u32, len) } == 0 {
            Ok(())
        } else {
            Err(FlashError::Io)
        }
    }
}

extern "C" {
    fn ha_domain_size() -> u32;
    fn ha_domain_read(offset: u32, buffer: *mut u8, length: usize) -> i32;
    fn ha_domain_write(offset: u32, buffer: *const u8, length: usize) -> i32;
    fn ha_domain_erase(offset: u32, length: usize) -> i32;
}

/// Production storage provider for Domain tables.
pub struct DomainStorageProvider {
    manager: RegionManager,
}

impl DomainStorageProvider {
    pub fn new() -> Result<Self, ha_domain::Error> {
        Ok(Self {
            manager: RegionManager::new(CFlash)?,
        })
    }
}

impl StorageProvider for DomainStorageProvider {
    fn open(&mut self, desc: &EntityDesc<'_>) -> Result<StorageBackend, ha_domain::Error> {
        let geometry = Geometry {
            capacity: desc.capacity,
            key_size: desc.key_size,
            payload_size: desc.record_size,
        };
        match desc.backing {
            Backing::Ram => Ok(StorageBackend::new(RamStorage::new(geometry)?)),
            Backing::RamFlash => {
                let key = desc.persist_key.ok_or(ha_domain::Error::InvalidArg)?;
                let view =
                    self.manager
                        .bind(key, desc.capacity, desc.key_size, desc.record_size)?;
                let storage = RamFlashStorage::open(view, geometry, key)?;
                Ok(StorageBackend::new(storage))
            }
            Backing::Flash => Err(ha_domain::Error::InvalidState),
        }
    }
}
