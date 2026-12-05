use super::*;
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum CommandValue {
    None,
    Scalar(Value),
    Xy { x: f32, y: f32 },
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CanonicalCommand {
    pub entity: EntityId,
    pub property: PropertyId,
    pub action: ActionId,
    pub value: CommandValue,
}

impl CanonicalCommand {
    /// V2 `ha_property_command_t`: entity u64@0, property u32@8, action u8@12,
    /// value kind u32@16, scalar kind / x @20, value / y @24.
    pub fn encode(self) -> [u8; COMMAND_RECORD_LEN] {
        let mut out = [0u8; COMMAND_RECORD_LEN];
        out[..8].copy_from_slice(&self.entity.to_le_bytes());
        out[8..12].copy_from_slice(&self.property.to_le_bytes());
        out[12] = self.action as u8;
        match self.value {
            CommandValue::None => {}
            CommandValue::Scalar(value) => {
                let bytes = value.to_bytes();
                out[16..20].copy_from_slice(&1u32.to_le_bytes());
                out[20..24].copy_from_slice(&u32::from(bytes[0]).to_le_bytes());
                out[24..28].copy_from_slice(&bytes[4..8]);
            }
            CommandValue::Xy { x, y } => {
                out[16..20].copy_from_slice(&2u32.to_le_bytes());
                out[20..24].copy_from_slice(&x.to_le_bytes());
                out[24..28].copy_from_slice(&y.to_le_bytes());
            }
        }
        out
    }

    pub fn decode(bytes: &[u8]) -> Option<Self> {
        if bytes.len() != COMMAND_RECORD_LEN {
            return None;
        }
        let entity = u64::from_le_bytes(bytes[..8].try_into().ok()?);
        let property = u32::from_le_bytes(bytes[8..12].try_into().ok()?);
        let action = u32::from(bytes[12]);
        let kind = u32::from_le_bytes(bytes[16..20].try_into().ok()?);
        let value = match kind {
            0 => CommandValue::None,
            1 => {
                let scalar = u32::from_le_bytes(bytes[20..24].try_into().ok()?);
                let bits = u32::from_le_bytes(bytes[24..28].try_into().ok()?);
                let value = match scalar {
                    1 => Value::bool(bits != 0),
                    2 => Value::i32(bits as i32),
                    3 => Value::u32(bits),
                    4 => Value::f32(f32::from_bits(bits)),
                    5 => Value::enum_(bits),
                    _ => return None,
                };
                CommandValue::Scalar(value)
            }
            2 => CommandValue::Xy {
                x: f32::from_le_bytes(bytes[20..24].try_into().ok()?),
                y: f32::from_le_bytes(bytes[24..28].try_into().ok()?),
            },
            _ => return None,
        };
        Some(Self {
            entity,
            property,
            action,
            value,
        })
    }
}

/// Config entities that clients may mutate through the common command bus.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ConfigEntity {
    Automation,
    Group,
    GroupItem,
    GroupAutomation,
    Location,
}

impl ConfigEntity {
    pub const fn id(self) -> u32 {
        match self {
            Self::Automation => ENTITY_AUTOMATION,
            Self::Group => ENTITY_GROUP,
            Self::GroupItem => ENTITY_GROUP_ITEM,
            Self::GroupAutomation => ENTITY_GROUP_AUTOMATION,
            Self::Location => ENTITY_LOCATION,
        }
    }

    pub fn from_id(id: u32) -> Option<Self> {
        Some(match id {
            ENTITY_AUTOMATION => Self::Automation,
            ENTITY_GROUP => Self::Group,
            ENTITY_GROUP_ITEM => Self::GroupItem,
            ENTITY_GROUP_AUTOMATION => Self::GroupAutomation,
            ENTITY_LOCATION => Self::Location,
            _ => return None,
        })
    }

    /// (key_size, record_size) from canonical geometry.
    pub const fn geometry(self) -> (usize, usize) {
        match self {
            Self::Automation => (AUTOMATION_KEY_LEN, AUTOMATION_RECORD_LEN),
            Self::Group => (GROUP_KEY_LEN, GROUP_RECORD_LEN),
            Self::GroupItem => (GROUP_ITEM_KEY_LEN, GROUP_ITEM_RECORD_LEN),
            Self::GroupAutomation => (GROUP_AUTOMATION_KEY_LEN, GROUP_ITEM_RECORD_LEN),
            Self::Location => (LOCATION_KEY_LEN, LOCATION_RECORD_LEN),
        }
    }
}

/// One transport-agnostic system command. Clients post it through Domain.
#[derive(Clone, Debug, PartialEq)]
pub enum SystemCommand {
    Discovery(u8),
    WifiScan,
    WifiConnect { ssid: String, password: String },
    Property(CanonicalCommand),
    EntityRename { entity: EntityId, name: String },
    Settings(u8),
    AutomationEnable { automation: u64, enabled: bool },
    EntityPut {
        entity: ConfigEntity,
        key: Vec<u8>,
        record: Vec<u8>,
    },
    EntityRemove { entity: ConfigEntity, key: Vec<u8> },
    DeviceRename { device: DeviceId, name: String },
    DeviceRemove { device: DeviceId },
}

impl SystemCommand {
    pub const fn id(&self) -> u32 {
        match self {
            Self::Discovery(_) => COMMAND_DISCOVERY,
            Self::WifiScan => COMMAND_WIFI_SCAN,
            Self::WifiConnect { .. } => COMMAND_WIFI_CONNECT,
            Self::Property(_) => COMMAND_PROPERTY,
            Self::EntityRename { .. } => COMMAND_ENTITY_RENAME,
            Self::Settings(_) => COMMAND_SETTINGS,
            Self::AutomationEnable { .. } => COMMAND_AUTOMATION_ENABLE,
            Self::EntityPut { .. } => COMMAND_ENTITY_PUT,
            Self::EntityRemove { .. } => COMMAND_ENTITY_REMOVE,
            Self::DeviceRename { .. } => COMMAND_DEVICE_RENAME,
            Self::DeviceRemove { .. } => COMMAND_DEVICE_REMOVE,
        }
    }

    pub fn encode(&self) -> Option<Vec<u8>> {
        let args = match self {
            Self::Discovery(seconds) => vec![*seconds],
            Self::WifiScan => Vec::new(),
            Self::WifiConnect { ssid, password } => {
                encode_wifi_connect(ssid, password).to_vec()
            }
            Self::Property(command) => command.encode().to_vec(),
            Self::EntityRename { entity, name } => {
                let mut out = vec![0u8; 8 + ENTITY_NAME_MAX];
                out[..8].copy_from_slice(&entity.to_le_bytes());
                put_name(&mut out[8..], name);
                out
            }
            Self::Settings(brightness) => vec![*brightness],
            Self::AutomationEnable {
                automation,
                enabled,
            } => {
                let mut out = vec![0u8; 9];
                out[..8].copy_from_slice(&automation.to_le_bytes());
                out[8] = u8::from(*enabled);
                out
            }
            Self::EntityPut {
                entity,
                key,
                record,
            } => {
                let (key_size, record_size) = entity.geometry();
                if key.len() != key_size || record.len() != record_size {
                    return None;
                }
                let mut out = Vec::with_capacity(4 + key_size + record_size);
                out.extend_from_slice(&entity.id().to_le_bytes());
                out.extend_from_slice(key);
                out.extend_from_slice(record);
                out
            }
            Self::EntityRemove { entity, key } => {
                let (key_size, _) = entity.geometry();
                if key.len() != key_size {
                    return None;
                }
                let mut out = Vec::with_capacity(4 + key_size);
                out.extend_from_slice(&entity.id().to_le_bytes());
                out.extend_from_slice(key);
                out
            }
            Self::DeviceRename { device, name } => {
                let mut out = vec![0u8; 8 + ENTITY_NAME_MAX];
                out[..8].copy_from_slice(&device.to_le_bytes());
                put_name(&mut out[8..], name);
                out
            }
            Self::DeviceRemove { device } => device.to_le_bytes().to_vec(),
        };
        Some(args)
    }

    pub fn decode(id: u32, args: &[u8]) -> Option<Self> {
        Some(match id {
            COMMAND_DISCOVERY if args.len() == 1 => Self::Discovery(args[0]),
            COMMAND_WIFI_SCAN if args.is_empty() => Self::WifiScan,
            COMMAND_WIFI_CONNECT => {
                let (ssid, password) = decode_wifi_connect(args)?;
                Self::WifiConnect { ssid, password }
            }
            COMMAND_PROPERTY => Self::Property(CanonicalCommand::decode(args)?),
            COMMAND_ENTITY_RENAME if args.len() == 8 + ENTITY_NAME_MAX => {
                Self::EntityRename {
                    entity: u64::from_le_bytes(args[..8].try_into().ok()?),
                    name: decode_name(&args[8..])?,
                }
            }
            COMMAND_SETTINGS if args.len() == 1 => Self::Settings(args[0]),
            COMMAND_AUTOMATION_ENABLE if args.len() == 9 => Self::AutomationEnable {
                automation: u64::from_le_bytes(args[..8].try_into().ok()?),
                enabled: args[8] != 0,
            },
            COMMAND_ENTITY_PUT if args.len() >= 4 => {
                let entity = ConfigEntity::from_id(u32::from_le_bytes(
                    args[..4].try_into().ok()?,
                ))?;
                let (key_size, record_size) = entity.geometry();
                if args.len() != 4 + key_size + record_size {
                    return None;
                }
                Self::EntityPut {
                    entity,
                    key: args[4..4 + key_size].to_vec(),
                    record: args[4 + key_size..].to_vec(),
                }
            }
            COMMAND_ENTITY_REMOVE if args.len() >= 4 => {
                let entity = ConfigEntity::from_id(u32::from_le_bytes(
                    args[..4].try_into().ok()?,
                ))?;
                let (key_size, _) = entity.geometry();
                if args.len() != 4 + key_size {
                    return None;
                }
                Self::EntityRemove {
                    entity,
                    key: args[4..].to_vec(),
                }
            }
            COMMAND_DEVICE_RENAME if args.len() == 8 + ENTITY_NAME_MAX => Self::DeviceRename {
                device: u64::from_le_bytes(args[..8].try_into().ok()?),
                name: decode_name(&args[8..])?,
            },
            COMMAND_DEVICE_REMOVE if args.len() == 8 => Self::DeviceRemove {
                device: u64::from_le_bytes(args.try_into().ok()?),
            },
            _ => return None,
        })
    }
}

fn put_name(target: &mut [u8], name: &str) {
    target.fill(0);
    let bytes = name.as_bytes();
    let len = bytes.len().min(target.len());
    target[..len].copy_from_slice(&bytes[..len]);
}

fn decode_name(bytes: &[u8]) -> Option<String> {
    if bytes.len() != ENTITY_NAME_MAX {
        return None;
    }
    let end = bytes.iter().position(|byte| *byte == 0).unwrap_or(bytes.len());
    Some(String::from_utf8_lossy(&bytes[..end]).into_owned())
}