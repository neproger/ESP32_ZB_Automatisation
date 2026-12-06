//! HA V3 composition root.
//!
//! Only bootstrap: Domain + schema, restore, then start Zigbee, Wi-Fi, Web,
//! Display, System, Automation and the dispatcher. Every service owns its task
//! and inbox; `main` never drains subscribers or runs business logic.
//!
//! PROPERTY_STATE is RAM-only. Persistent device/config records are written to
//! MicroDB (`domain` partition) and restored at boot; state is not. The device
//! registry lives in `mstore`.

use ha_display as display;
use ha_zigbee_service as zigbee_service;
use ha_zigbee_service::store;

use ha_domain::{Domain, DomainHandle};

fn main() {
    esp_idf_svc::sys::link_patches();
    esp_idf_svc::log::EspLogger::initialize_default();

    store::init();

    let storage = match ha_platform::domain_store::DomainStorageProvider::new() {
        Ok(storage) => storage,
        Err(error) => {
            log::error!("domain: storage open failed: {error:?}");
            return;
        }
    };
    let mut domain = match Domain::new_with_storage(64, 8, 64, ha_platform::now_ms, storage) {
        Ok(domain) => domain,
        Err(error) => {
            log::error!("domain: init failed: {error:?}");
            return;
        }
    };
    if let Err(error) = ha_schema::register(&mut domain) {
        log::error!("domain: table init failed: {error:?}");
        return;
    }
    if let Err(error) = domain.restore() {
        log::error!("domain: restore failed: {error:?}");
        return;
    }

    ha_platform::init_netif();

    let domain = DomainHandle::new(domain);
    if let Err(error) = ha_config::start(domain.clone()) {
        log::error!("config: start failed: {error}");
        return;
    }
    if let Err(error) = ha_device::start(domain.clone()) {
        log::error!("device: start failed: {error}");
        return;
    }
    // Start the dispatcher before producers so boot facts are consumed with no
    // Automation subscriber; display/web initial reads cover current state.
    let dispatcher_domain = domain.clone();
    let dispatch = match domain.dispatch_handle() {
        Ok(dispatch) => dispatch,
        Err(error) => {
            log::error!("domain: dispatch handle failed: {error:?}");
            return;
        }
    };
    if let Err(error) = std::thread::Builder::new()
        .name("dispatcher".into())
        .stack_size(4096)
        .spawn(move || loop {
            dispatch.wait();
            if let Err(error) = dispatcher_domain.dispatch_once() {
                log::error!("domain: dispatcher failed: {error:?}");
            }
        })
    {
        log::error!("domain: dispatcher thread failed: {error:?}");
        return;
    }
    if let Err(error) = zigbee_service::start(domain.clone()) {
        log::error!("zigbee: start failed: {error}");
        return;
    }
    if let Err(error) = ha_wifi::start(domain.clone()) {
        log::error!("wifi: start failed: {error}");
        return;
    }
    let web_domain = domain.clone();
    if let Err(error) = std::thread::Builder::new()
        .name("web-start".into())
        .stack_size(8192)
        .spawn(move || {
            if !ha_wifi::wait_connected(std::time::Duration::from_secs(60)) {
                log::warn!("web: Wi-Fi not connected; starting anyway");
            }
            if !ha_web_service::start(web_domain) {
                log::error!("web server not started");
            }
        })
    {
        log::error!("web: start thread failed: {error:?}");
        return;
    }
    if !display::start(&domain) {
        log::error!("display not started");
        return;
    }
    if let Err(error) = ha_system::start(domain.clone()) {
        log::error!("system: start failed: {error}");
        return;
    }
    // Consume boot/configure facts before Automation subscribes. Existing
    // Display/System subscribers may see them; initial reads cover their state.
    let _ = domain.dispatch_once();
    if let Err(error) = ha_automation::start(domain.clone()) {
        log::error!("automation: start failed: {error}");
        return;
    }
    #[cfg(feature = "p4-lock-metrics")]
    ha_platform::p4_probe::start(domain.clone());
    log::info!(
        "boot: reset reason={}",
        unsafe { esp_idf_svc::sys::esp_reset_reason() }
    );
    log::info!("ha-app ready: device table + journal, waiting for button events");
    ha_config::seed_defaults(&domain);
    unsafe {
        log::info!(
            "heap: free={} internal={} psram={}",
            esp_idf_svc::sys::esp_get_free_heap_size(),
            esp_idf_svc::sys::heap_caps_get_free_size(
                esp_idf_svc::sys::MALLOC_CAP_INTERNAL | esp_idf_svc::sys::MALLOC_CAP_8BIT
            ),
            esp_idf_svc::sys::heap_caps_get_free_size(esp_idf_svc::sys::MALLOC_CAP_SPIRAM),
        );
    }
    loop {
        std::thread::sleep(std::time::Duration::from_secs(3600));
    }
}
