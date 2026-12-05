use super::*;

pub(super) fn post_property(
    entity: EntityId,
    property: PropertyId,
    action: u32,
    value: CommandValue,
) -> Result<(), ha_domain::Error> {
    domain()?.post_system(
        SystemCommand::Property(CanonicalCommand {
            entity,
            property,
            action,
            value,
        }),
        SOURCE_UI as u8,
    )
}

pub(super) fn post_settings(brightness: u8) -> Result<(), ha_domain::Error> {
    domain()?.post_system(SystemCommand::Settings(brightness), SOURCE_UI as u8)
}

pub(super) fn post_automation(automation: u64, enabled: bool) -> Result<(), ha_domain::Error> {
    domain()?.post_system(
        SystemCommand::AutomationEnable {
            automation,
            enabled,
        },
        SOURCE_UI as u8,
    )
}

pub(super) fn post_wifi_connect(ssid: &str, password: &str) -> Result<(), ha_domain::Error> {
    domain()?.post_system(
        SystemCommand::WifiConnect {
            ssid: ssid.to_string(),
            password: password.to_string(),
        },
        SOURCE_UI as u8,
    )
}

pub fn request_wifi_scan() -> Result<(), ha_domain::Error> {
    domain()?.post_system(SystemCommand::WifiScan, SOURCE_UI as u8)
}

