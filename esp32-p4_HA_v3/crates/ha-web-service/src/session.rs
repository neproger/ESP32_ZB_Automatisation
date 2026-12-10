//! Per-client bounded TX queues and WebSocket flush.

use super::*;

/// Exactly one WS send may be in flight at a time. httpd is a single task;
/// serializing frames keeps the ctrl queue empty and lets every client progress.
const MAX_INFLIGHT: usize = 1;
static INFLIGHT: AtomicUsize = AtomicUsize::new(0);

struct Pending {
    bytes: Vec<u8>,
}

unsafe extern "C" fn ws_sent(err: esp_err_t, fd: i32, arg: *mut c_void) {
    INFLIGHT.fetch_sub(1, Ordering::Relaxed);
    let pending = Box::from_raw(arg as *mut Pending);
    if err != ESP_OK {
        log::warn!("ws: async send fd={fd} len={} err={err}", pending.bytes.len());
    }
}

fn requeue(fd: i32, bytes: Vec<u8>) {
    let mut clients = CLIENTS.lock().unwrap();
    if let Some(client) = clients.iter_mut().find(|client| client.fd == fd) {
        client.bytes += bytes.len();
        client.queue.push_front(bytes);
    }
}

pub(super) fn enqueue_locked(client: &mut Client, frame_type: u8, payload: &[u8]) -> bool {
    let mut frame = Vec::new();
    write_frame(&mut frame, client.seq, frame_type, payload);
    client.seq = client.seq.wrapping_add(1);
    if client.queue.len() >= CLIENT_QUEUE || client.bytes + frame.len() > CLIENT_BYTES {
        return false;
    }
    client.bytes += frame.len();
    client.queue.push_back(frame);
    true
}

/// Registers a session before the browser fetches `/bootstrap.bin`. Deltas are
/// queued (not sent) until `mark_synced`, so none are lost during the fetch.
pub(super) fn register(fd: i32) -> bool {
    let mut clients = CLIENTS.lock().unwrap();
    if clients.iter().any(|client| client.fd == fd) {
        return true;
    }
    if clients.len() >= MAX_CLIENTS {
        return false;
    }
    clients.push(Client {
        fd,
        ready: false,
        queue: VecDeque::new(),
        bytes: 0,
        seq: 0,
    });
    true
}

pub(super) fn mark_synced(fd: i32) {
    let mut clients = CLIENTS.lock().unwrap();
    if let Some(client) = clients.iter_mut().find(|client| client.fd == fd) {
        client.ready = true;
    }
}

pub(super) fn has_capacity(fd: i32) -> bool {
    let clients = CLIENTS.lock().unwrap();
    clients.iter().any(|client| client.fd == fd) || clients.len() < MAX_CLIENTS
}

pub(super) fn close_client(fd: i32) {
    let Some(handle) = *SERVER.lock().unwrap() else {
        return;
    };
    CLIENTS.lock().unwrap().retain(|client| client.fd != fd);
    log::warn!("ws: closing client {fd}");
    unsafe { httpd_sess_trigger_close(handle as httpd_handle_t, fd) };
}

pub(super) fn broadcast_one(frame_type: u8, payload: &[u8]) {
    let mut slow = Vec::new();
    {
        let mut clients = CLIENTS.lock().unwrap();
        for client in clients.iter_mut() {
            if !enqueue_locked(client, frame_type, payload) {
                slow.push(client.fd);
            }
        }
        if !slow.is_empty() {
            clients.retain(|client| !slow.contains(&client.fd));
        }
    }
    for fd in slow {
        close_client(fd);
    }
}

/// Send queued deltas from the Web task. Clients that have not finished the
/// bootstrap fetch stay buffered.
pub(super) fn flush() {
    let Some(handle) = *SERVER.lock().unwrap() else {
        return;
    };
    let mut sends = Vec::new();
    {
        let mut clients = CLIENTS.lock().unwrap();
        let mut stale = Vec::new();
        clients.retain(|client| {
            let info = unsafe { httpd_ws_get_fd_info(handle as httpd_handle_t, client.fd) };
            let alive = info == httpd_ws_client_info_t_HTTPD_WS_CLIENT_WEBSOCKET;
            if !alive {
                stale.push(client.fd);
            }
            alive
        });
        if !stale.is_empty() {
            log::debug!("ws: dropping stale clients {stale:?}");
        }
        for client in clients.iter_mut() {
            if INFLIGHT.load(Ordering::Relaxed) >= MAX_INFLIGHT {
                break;
            }
            if !client.ready {
                continue;
            }
            let Some(bytes) = client.queue.pop_front() else {
                continue;
            };
            client.bytes -= bytes.len();
            sends.push((client.fd, bytes));
            break;
        }
    }
    for (fd, bytes) in sends {
        let pending = Box::new(Pending { bytes });
        let arg = Box::into_raw(pending) as *mut c_void;
        let pending_ptr = arg as *mut Pending;
        let mut frame = ws_frame(unsafe { (*pending_ptr).bytes.as_slice() });
        INFLIGHT.fetch_add(1, Ordering::Relaxed);
        let err = unsafe {
            httpd_ws_send_data_async(
                handle as httpd_handle_t,
                fd,
                &mut frame,
                Some(ws_sent),
                arg,
            )
        };
        if err != ESP_OK {
            INFLIGHT.fetch_sub(1, Ordering::Relaxed);
            let bytes = unsafe { Box::from_raw(arg as *mut Pending) }.bytes;
            requeue(fd, bytes);
            log::debug!("ws: queue fd={fd} err={err}, retrying");
        }
    }
}
