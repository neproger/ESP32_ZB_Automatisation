//! Per-client bounded TX queues and WebSocket flush.

use super::*;

/// Snapshot frames bypass the slow-client delta budget; the SCHEMA bound keeps
/// the total well under 64 KB per client.
const SNAPSHOT_FRAMES_MAX: usize = 2048;
/// Hard byte cap: a corrupt or future larger snapshot must not pin internal RAM.
const SNAPSHOT_BYTES_MAX: usize = 64 * 1024;
/// Frames per client per tick. The httpd work queue is bounded; sending the
/// whole snapshot burst at once starves HTTP, sending too few starves the UI.
const FLUSH_FRAMES_MAX: usize = 8;

struct Pending {
    fd: i32,
    bytes: Vec<u8>,
}

unsafe extern "C" fn ws_sent(err: esp_err_t, fd: i32, arg: *mut c_void) {
    let pending = Box::from_raw(arg as *mut Pending);
    if err != ESP_OK {
        log::warn!("ws: async send fd={fd} len={} err={err}", pending.bytes.len());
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

/// Snapshot queue: sent before live deltas, no per-frame delta cap.
pub(super) fn enqueue_snapshot_frame(client: &mut Client, frame_type: u8, payload: &[u8]) -> bool {
    if client.snapshot.len() >= SNAPSHOT_FRAMES_MAX
        || client.snapshot_bytes + ha_web::HEADER_LEN + payload.len() > SNAPSHOT_BYTES_MAX
    {
        return false;
    }
    let mut frame = Vec::new();
    write_frame(&mut frame, client.seq, frame_type, payload);
    client.seq = client.seq.wrapping_add(1);
    client.snapshot_bytes += frame.len();
    client.snapshot.push(frame);
    true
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

/// Send queued frames from the Web task. Queue is touched under mutex; the
/// WebSocket send itself is queued to httpd and never waited on here.
pub(super) fn flush() {
    let Some(handle) = *SERVER.lock().unwrap() else {
        return;
    };
    let mut sends = Vec::new();
    {
        let mut clients = CLIENTS.lock().unwrap();
        // A peer can close without us seeing a send error. Its fd may then be
        // reused by a new HTTP request, so never keep sending WS frames to it.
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
            let fd = client.fd;
            let mut budget = FLUSH_FRAMES_MAX;
            // The initial snapshot always goes out before any live delta.
            let take = client.snapshot.len().min(budget);
            if take > 0 {
                for bytes in client.snapshot.drain(..take) {
                    client.snapshot_bytes -= bytes.len();
                    sends.push((fd, bytes, true));
                }
                budget -= take;
            }
            while budget > 0 {
                let Some(bytes) = client.queue.pop_front() else {
                    break;
                };
                client.bytes -= bytes.len();
                sends.push((fd, bytes, false));
                budget -= 1;
            }
        }
    }
    for (fd, bytes, from_snapshot) in sends {
        // Ownership of the bytes moves to the callback; the worker never waits
        // on a slow client and the httpd queue stays bounded.
        let len = bytes.len();
        let pending = Box::new(Pending { fd, bytes });
        let arg = Box::into_raw(pending) as *mut c_void;
        let pending_ptr = arg as *mut Pending;
        let mut frame = ws_frame(unsafe { (*pending_ptr).bytes.as_slice() });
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
            // The httpd ctrl queue is full. Keep the frame for the next tick
            // instead of dropping the client; a burst must not kill a session.
            let bytes = unsafe { Box::from_raw(arg as *mut Pending) }.bytes;
            let mut clients = CLIENTS.lock().unwrap();
            if let Some(client) = clients.iter_mut().find(|client| client.fd == fd) {
                if from_snapshot {
                    client.snapshot_bytes += bytes.len();
                    client.snapshot.insert(0, bytes);
                } else {
                    client.bytes += bytes.len();
                    client.queue.push_front(bytes);
                }
            }
            log::debug!("ws: queue fd={fd} len={len} err={err}, retrying");
        }
    }
}
