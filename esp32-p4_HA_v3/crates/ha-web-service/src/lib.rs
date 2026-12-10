//! HTTP + binary WebSocket for the UI.
//!
//! The wire is V2 canonical: 8-byte header, entity frames carry `key + record`
//! verbatim, `EVENT` carries `ha_event_t`. Snapshots are read directly from
//! Domain; `/model.bin` is the V2 static model blob built from the same SCHEMA.

use std::collections::VecDeque;
use std::ffi::{c_char, c_void};
use std::sync::atomic::{AtomicU32, AtomicUsize, Ordering};
use std::sync::mpsc::{sync_channel, Receiver, SyncSender};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use esp_idf_svc::sys::*;
use ha_domain::canonical::{SystemCommand, SOURCE_UI};
use ha_domain::{DomainHandle, Fact, FactKind, Filter};

mod session;
mod snapshot;
use ha_web::{control, write_frame};
use session::{broadcast_one, close_client};
use snapshot::*;

const INDEX: &[u8] = include_bytes!("../../../web/ui/index.html.gz");
const APP_JS: &[u8] = include_bytes!("../../../web/ui/app.js.gz");
const APP_CSS: &[u8] = include_bytes!("../../../web/ui/app.css.gz");

const SLOTS_FULL: &str = "Все слоты заняты, попробуйте позже";
const GET_METHOD: httpd_method_t = http_method_HTTP_GET as httpd_method_t;
/// Working WS sessions. Extra clients are rejected, never allowed to evict a
/// live session. Keep one socket free for HTTP/page traffic.
const MAX_CLIENTS: usize = 5;
const CLIENT_QUEUE: usize = 64;
const CLIENT_BYTES: usize = 16 * 1024;

struct Client {
    fd: i32,
    /// Deltas are buffered until the browser confirms it applied bootstrap.
    ready: bool,
    queue: VecDeque<Vec<u8>>,
    bytes: usize,
    seq: u16,
}

static CLIENTS: Mutex<Vec<Client>> = Mutex::new(Vec::new());
static SERVER: Mutex<Option<usize>> = Mutex::new(None);
static MODEL_DOMAIN: Mutex<Option<DomainHandle>> = Mutex::new(None);
static MODEL_BLOB: Mutex<Option<Arc<Vec<u8>>>> = Mutex::new(None);
static MODEL_GEN: AtomicU32 = AtomicU32::new(0);
static BOOTSTRAP_BLOB: Mutex<Option<Arc<Vec<u8>>>> = Mutex::new(None);
static BOOTSTRAP_GEN: AtomicU32 = AtomicU32::new(0);
static ASSETS: Mutex<Option<Assets>> = Mutex::new(None);
struct Assets {
    index: &'static [u8],
    js: &'static [u8],
    css: &'static [u8],
}

static REQUESTS: Mutex<Option<SyncSender<WebRequest>>> = Mutex::new(None);

enum WebRequest {
    Subscribe(i32),
    Synced(i32),
}

fn domain() -> Option<DomainHandle> {
    MODEL_DOMAIN.lock().unwrap().clone()
}

pub fn start(domain: DomainHandle) -> bool {
    // `/model.bin` is rebuilt from Domain on demand, so the handler needs a handle.
    *MODEL_DOMAIN.lock().unwrap() = Some(domain.clone());
    *MODEL_BLOB.lock().unwrap() = None;
    *BOOTSTRAP_BLOB.lock().unwrap() = None;
    // The gzip bundles are flash-resident; copying them into internal RAM
    // starves the ESP-Hosted TX path, which then dies under web traffic.
    *ASSETS.lock().unwrap() = Some(Assets {
        index: INDEX,
        js: APP_JS,
        css: APP_CSS,
    });
    let mut config: httpd_config_t = unsafe { std::mem::zeroed() };
    config.server_port = 80;
    config.ctrl_port = 32768;
    // 5 working + page/assets/HTTP/reconnects. 12 + 3 internal = 15 of 24.
    config.max_open_sockets = (MAX_CLIENTS + 7) as u16;
    config.max_uri_handlers = 8;
    config.max_resp_headers = 8;
    config.backlog_conn = 5;
    // Never evict a live WS session to make room for a new one.
    config.lru_purge_enable = false;
    config.recv_wait_timeout = 5;
    config.send_wait_timeout = 2;
    // V2 used the HTTPD_DEFAULT_CONFIG stack/caps (4 KB, MALLOC_CAP_DEFAULT).
    // 8 KB is enough for our handlers; forcing 16 KB into internal RAM starved
    // the ESP-Hosted SPI path under parallel browser requests.
    config.stack_size = 8192;
    config.task_priority = 5;
    config.core_id = 0x7fff_ffff; // tskNO_AFFINITY
    config.task_caps = MALLOC_CAP_DEFAULT;

    let mut handle: httpd_handle_t = std::ptr::null_mut();
    let err = unsafe { httpd_start(&mut handle, &config) };
    if err != ESP_OK || handle.is_null() {
        log::error!("httpd_start failed: {err}");
        return false;
    }
    *SERVER.lock().unwrap() = Some(handle as usize);

    let filter = Filter {
        kind_mask: FactKind::EntityUpserted.bit()
            | FactKind::EntityRemoved.bit()
            | FactKind::Event.bit(),
        ..Filter::all()
    };
    let (tx, rx) = sync_channel(64);
    if let Err(error) = domain.subscribe_channel(filter, tx) {
        log::error!("web: subscribe failed: {error:?}");
    }
    let (request_tx, request_rx) = sync_channel(8);
    *REQUESTS.lock().unwrap() = Some(request_tx);
    std::thread::Builder::new()
        .name("web-client".into())
        .stack_size(8192)
        .spawn(move || web_client(domain, rx, request_rx))
        .expect("web client thread");

    let ok = register(handle, "/", index_handler, false)
        && register(handle, "/app.js", js_handler, false)
        && register(handle, "/app.css", css_handler, false)
        && register(handle, "/model.bin", model_handler, false)
        && register(handle, "/bootstrap.bin", bootstrap_handler, false)
        && register(handle, "/ws", ws_handler, true);
    if !ok {
        log::error!("httpd handler registration failed");
    }
    log::info!(
        "web server on :80 (/ws), internal free={}",
        unsafe { heap_caps_get_free_size(MALLOC_CAP_INTERNAL | MALLOC_CAP_8BIT) }
    );
    ok
}

fn request_web(request: WebRequest) -> bool {
    let guard = REQUESTS.lock().unwrap();
    let Some(sender) = guard.as_ref() else {
        return false;
    };
    sender.try_send(request).is_ok()
}

fn invalidate_model_cache() {
    *MODEL_BLOB.lock().unwrap() = None;
    MODEL_GEN.fetch_add(1, Ordering::Relaxed);
}

fn invalidate_bootstrap_cache() {
    *BOOTSTRAP_BLOB.lock().unwrap() = None;
    BOOTSTRAP_GEN.fetch_add(1, Ordering::Relaxed);
}

fn is_model_entity(entity: u32) -> bool {
    u8::try_from(entity)
        .ok()
        .and_then(ha_web::schema)
        .is_some_and(|schema| schema.model)
}

fn web_client(
    domain: DomainHandle,
    receiver: Receiver<Fact>,
    requests: Receiver<WebRequest>,
) -> ! {
    let mut record = Vec::new();
    let mut payload = Vec::new();
    loop {
        while let Ok(request) = requests.try_recv() {
            match request {
                WebRequest::Subscribe(fd) => {
                    if !session::register(fd) {
                        log::warn!("ws: slots full, rejecting {fd}");
                        close_client(fd);
                    }
                }
                WebRequest::Synced(fd) => session::mark_synced(fd),
            }
        }
        drain(&domain, &receiver, &mut record, &mut payload);
        session::flush();
        std::thread::sleep(Duration::from_millis(20));
    }
}

/// Drain the Web inbox. Domain facts are copied into the existing bounded
/// model; WebSocket sends happen here, never under Domain lock.
fn drain(
    domain: &DomainHandle,
    receiver: &Receiver<Fact>,
    record: &mut Vec<u8>,
    payload: &mut Vec<u8>,
) {
    while let Ok(fact) = receiver.try_recv() {
        match fact.kind {
            FactKind::EntityUpserted => {
                if is_model_entity(fact.entity) {
                    invalidate_model_cache();
                }
                if !web_visible(fact.entity) {
                    continue;
                }
                invalidate_bootstrap_cache();
                let Some(record_len) = domain.entity_record_len(fact.entity).ok() else {
                    continue;
                };
                record.clear();
                record.resize(record_len, 0);
                if domain
                    .entity_get(fact.entity, fact.key(), record)
                    .is_err()
                {
                    continue;
                }
                if let Ok(frame_type) = u8::try_from(fact.entity) {
                    upsert(frame_type, fact.key(), record, payload);
                }
            }
            FactKind::EntityRemoved => {
                if is_model_entity(fact.entity) {
                    invalidate_model_cache();
                }
                if !web_visible(fact.entity) {
                    continue;
                }
                invalidate_bootstrap_cache();
                if let Ok(frame_type) = u8::try_from(fact.entity) {
                    remove(frame_type, fact.key(), payload);
                }
            }
            FactKind::Event => {
                if fact.payload_size != 24 {
                    continue;
                }
                let mut payload = [0u8; 24];
                if domain.payload_get(fact.payload_ref, &mut payload).is_err() {
                    continue;
                }
                broadcast_one(control::EVENT, &payload);
            }
            _ => {}
        }
    }
}

fn web_visible(entity: u32) -> bool {
    u8::try_from(entity).is_ok_and(ha_web::is_web_visible)
}

/// Broadcasts one canonical record. Domain already filters unchanged writes;
/// Web keeps no canonical record cache.
fn upsert(frame_type: u8, key: &[u8], record: &[u8], payload: &mut Vec<u8>) {
    let Some(schema) = ha_web::schema(frame_type) else {
        return;
    };
    if key.len() != schema.key_size || record.len() != schema.record_size {
        log::warn!(
            "web: bad record type={frame_type} key={} record={}",
            key.len(),
            record.len()
        );
        return;
    }
    payload.clear();
    payload.extend_from_slice(key);
    payload.extend_from_slice(record);
    broadcast_one(frame_type, payload);
}

/// Domain removal is authoritative; it does not depend on a Web cache entry.
fn remove(frame_type: u8, key: &[u8], payload: &mut Vec<u8>) {
    let Some(schema) = ha_web::schema(frame_type) else {
        return;
    };
    if key.len() != schema.key_size {
        return;
    }
    payload.clear();
    payload.push(frame_type);
    payload.extend_from_slice(key);
    broadcast_one(control::REMOVE, payload);
}

fn register(
    handle: httpd_handle_t,
    uri: &str,
    handler: unsafe extern "C" fn(*mut httpd_req_t) -> esp_err_t,
    websocket: bool,
) -> bool {
    let cstr = std::ffi::CString::new(uri).unwrap();
    let desc = httpd_uri_t {
        uri: cstr.as_ptr(),
        method: GET_METHOD,
        handler: Some(handler),
        user_ctx: std::ptr::null_mut(),
        is_websocket: websocket,
        handle_ws_control_frames: false,
        supported_subprotocol: std::ptr::null(),
    };
    let err = unsafe { httpd_register_uri_handler(handle, &desc) };
    drop(cstr);
    err == ESP_OK
}

unsafe extern "C" fn index_handler(req: *mut httpd_req_t) -> esp_err_t {
    let assets = ASSETS.lock().unwrap();
    let Some(assets) = assets.as_ref() else {
        return ESP_FAIL;
    };
    serve(req, "text/html", assets.index)
}

unsafe extern "C" fn js_handler(req: *mut httpd_req_t) -> esp_err_t {
    let assets = ASSETS.lock().unwrap();
    let Some(assets) = assets.as_ref() else {
        return ESP_FAIL;
    };
    serve(req, "text/javascript", assets.js)
}

unsafe extern "C" fn css_handler(req: *mut httpd_req_t) -> esp_err_t {
    let assets = ASSETS.lock().unwrap();
    let Some(assets) = assets.as_ref() else {
        return ESP_FAIL;
    };
    serve(req, "text/css", assets.css)
}

unsafe extern "C" fn model_handler(req: *mut httpd_req_t) -> esp_err_t {
    let cached = MODEL_BLOB.lock().unwrap().clone();
    let blob = match cached {
        Some(blob) => blob,
        None => {
            let generation = MODEL_GEN.load(Ordering::Relaxed);
            let domain = MODEL_DOMAIN.lock().unwrap().clone();
            let Some(domain) = domain else {
                httpd_resp_send_err(
                    req,
                    httpd_err_code_t_HTTPD_500_INTERNAL_SERVER_ERROR,
                    b"model unavailable\0".as_ptr() as *const c_char,
                );
                return ESP_FAIL;
            };
            let blob = match build_model_blob(&domain) {
                Ok(blob) => Arc::new(blob),
                Err(()) => {
                    httpd_resp_send_err(
                        req,
                        httpd_err_code_t_HTTPD_500_INTERNAL_SERVER_ERROR,
                        b"model unavailable\0".as_ptr() as *const c_char,
                    );
                    return ESP_FAIL;
                }
            };
            // A model fact may have arrived while we were building; never cache
            // a blob older than the current generation.
            if MODEL_GEN.load(Ordering::Relaxed) == generation {
                *MODEL_BLOB.lock().unwrap() = Some(Arc::clone(&blob));
            }
            blob
        }
    };
    httpd_resp_set_type(req, b"application/octet-stream\0".as_ptr() as *const c_char);
    httpd_resp_set_hdr(
        req,
        b"Cache-Control\0".as_ptr() as *const c_char,
        b"no-store\0".as_ptr() as *const c_char,
    );
    let internal = heap_caps_get_free_size(MALLOC_CAP_INTERNAL | MALLOC_CAP_8BIT);
    let err = send_body(req, &blob);
    if err != ESP_OK {
        log::error!(
            "web: model send len={} err={err} internal={internal}",
            blob.len()
        );
    }
    err
}

unsafe extern "C" fn bootstrap_handler(req: *mut httpd_req_t) -> esp_err_t {
    let cached = BOOTSTRAP_BLOB.lock().unwrap().clone();
    let blob = match cached {
        Some(blob) => blob,
        None => {
            let generation = BOOTSTRAP_GEN.load(Ordering::Relaxed);
            let domain = MODEL_DOMAIN.lock().unwrap().clone();
            let Some(domain) = domain else {
                httpd_resp_send_err(
                    req,
                    httpd_err_code_t_HTTPD_500_INTERNAL_SERVER_ERROR,
                    b"bootstrap unavailable\0".as_ptr() as *const c_char,
                );
                return ESP_FAIL;
            };
            let blob = match build_bootstrap_blob(&domain) {
                Ok(blob) => Arc::new(blob),
                Err(()) => {
                    httpd_resp_send_err(
                        req,
                        httpd_err_code_t_HTTPD_500_INTERNAL_SERVER_ERROR,
                        b"bootstrap unavailable\0".as_ptr() as *const c_char,
                    );
                    return ESP_FAIL;
                }
            };
            if BOOTSTRAP_GEN.load(Ordering::Relaxed) == generation {
                *BOOTSTRAP_BLOB.lock().unwrap() = Some(Arc::clone(&blob));
            }
            blob
        }
    };
    httpd_resp_set_type(req, b"application/octet-stream\0".as_ptr() as *const c_char);
    httpd_resp_set_hdr(
        req,
        b"Cache-Control\0".as_ptr() as *const c_char,
        b"no-store\0".as_ptr() as *const c_char,
    );
    let err = send_body(req, &blob);
    if err != ESP_OK {
        log::error!("web: bootstrap send len={} err={err}", blob.len());
    }
    err
}

unsafe fn send_text(req: *mut httpd_req_t, text: &[u8]) {
    if text.len() >= 126 {
        return;
    }
    let mut frame = [0u8; 128];
    frame[0] = 0x81;
    frame[1] = text.len() as u8;
    frame[2..2 + text.len()].copy_from_slice(text);
    let fd = httpd_req_to_sockfd(req);
    let sent = lwip_send(fd, frame.as_ptr() as *const c_void, 2 + text.len(), 0);
    if sent < 0 {
        log::warn!("ws: notice fd={fd} err={}", std::io::Error::last_os_error());
    }
}

unsafe extern "C" fn ws_handler(req: *mut httpd_req_t) -> esp_err_t {
    let mut buf = [0u8; 640];
    let mut frame: httpd_ws_frame_t = std::mem::zeroed();
    frame.payload = buf.as_mut_ptr();
    if httpd_ws_recv_frame(req, &mut frame, buf.len()) != ESP_OK {
        return ESP_OK;
    }
    if frame.type_ != httpd_ws_type_t_HTTPD_WS_TYPE_BINARY {
        return ESP_OK;
    }
    let len = frame.len.min(buf.len());
    if len < 9 || buf[1] != control::COMMAND || buf[0] != ha_web::VER {
        return ESP_OK;
    }
    if buf[8] == control::SUBSCRIBE {
        let fd = httpd_req_to_sockfd(req);
        if !session::has_capacity(fd) {
            log::warn!("ws: slots full, rejecting {fd}");
            send_text(req, SLOTS_FULL.as_bytes());
            return ESP_OK;
        }
        if !request_web(WebRequest::Subscribe(fd)) {
            log::warn!("ws subscribe queue full, closing {fd}");
            close_client(fd);
        }
        return ESP_OK;
    }
    if buf[8] == control::SYNCED {
        let fd = httpd_req_to_sockfd(req);
        if !request_web(WebRequest::Synced(fd)) {
            log::warn!("ws synced queue full, closing {fd}");
            close_client(fd);
        }
        return ESP_OK;
    }

    let Some(command) = SystemCommand::decode(u32::from(buf[8]), &buf[9..len]) else {
        log::warn!("ws: bad command {} len={}", buf[8], len - 9);
        return ESP_OK;
    };
    let Some(domain) = domain() else {
        log::warn!("ws: domain unavailable");
        return ESP_OK;
    };
    if let Err(error) = domain.post_system(command, SOURCE_UI as u8) {
        log::warn!("ws: command {} rejected: {error:?}", buf[8]);
    }
    ESP_OK
}

fn ws_frame(bytes: &[u8]) -> httpd_ws_frame_t {
    let mut frame: httpd_ws_frame_t = unsafe { std::mem::zeroed() };
    frame.type_ = httpd_ws_type_t_HTTPD_WS_TYPE_BINARY;
    frame.payload = bytes.as_ptr() as *mut u8;
    frame.len = bytes.len();
    frame
}

unsafe fn serve(req: *mut httpd_req_t, content_type: &str, body: &[u8]) -> esp_err_t {
    let ct = std::ffi::CString::new(content_type).unwrap();
    httpd_resp_set_type(req, ct.as_ptr());
    httpd_resp_set_hdr(
        req,
        b"Content-Encoding\0".as_ptr() as *const c_char,
        b"gzip\0".as_ptr() as *const c_char,
    );
    httpd_resp_set_hdr(
        req,
        b"Cache-Control\0".as_ptr() as *const c_char,
        b"no-store\0".as_ptr() as *const c_char,
    );
    let internal = heap_caps_get_free_size(MALLOC_CAP_INTERNAL | MALLOC_CAP_8BIT);
    let err = send_body(req, body);
    if err != ESP_OK {
        log::error!(
            "web: send {content_type} len={} err={err} internal={internal}",
            body.len()
        );
    }
    drop(ct);
    err
}

/// ESP-Hosted TX flow control chokes when one task queues a whole 25 KB
/// response: parallel browser connections then stall the httpd task. Feed the
/// stack small chunks with a short yield so the C3 SPI/Wi-Fi path drains.
unsafe fn send_body(req: *mut httpd_req_t, body: &[u8]) -> esp_err_t {
    const CHUNK: usize = 1024;
    let mut offset = 0;
    while offset < body.len() {
        let end = (offset + CHUNK).min(body.len());
        let err = httpd_resp_send_chunk(
            req,
            body[offset..end].as_ptr() as *const c_char,
            (end - offset) as isize,
        );
        if err != ESP_OK {
            return err;
        }
        offset = end;
        if offset < body.len() {
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
    }
    httpd_resp_send_chunk(req, std::ptr::null(), 0)
}
