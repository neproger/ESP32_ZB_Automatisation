//! Per-client bounded TX queues and WebSocket flush.

use super::*;

/// Snapshot frames bypass the slow-client delta budget; the SCHEMA bound keeps
/// the total well under 64 KB per client.
const SNAPSHOT_FRAMES_MAX: usize = 2048;
/// Hard byte cap: a corrupt or future larger snapshot must not pin internal RAM.
const SNAPSHOT_BYTES_MAX: usize = 64 * 1024;
/// ESP-Hosted wedges when one task queues a whole snapshot burst; feed each
/// client a few frames per tick instead. Per client, so one snapshot cannot
/// starve the other sessions.
const FLUSH_FRAMES_MAX: usize = 8;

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
/// WebSocket send runs outside it.
pub(super) fn flush() {
    let Some(handle) = *SERVER.lock().unwrap() else {
        return;
    };
    let mut sends = Vec::new();
    {
        let mut clients = CLIENTS.lock().unwrap();
        for client in clients.iter_mut() {
            let fd = client.fd;
            let mut budget = FLUSH_FRAMES_MAX;
            // The initial snapshot always goes out before any live delta.
            let take = client.snapshot.len().min(budget);
            if take > 0 {
                for bytes in client.snapshot.drain(..take) {
                    client.snapshot_bytes -= bytes.len();
                    sends.push((fd, bytes));
                }
                budget -= take;
            }
            while budget > 0 {
                let Some(bytes) = client.queue.pop_front() else {
                    break;
                };
                client.bytes -= bytes.len();
                sends.push((fd, bytes));
                budget -= 1;
            }
        }
    }
    let mut dead = Vec::new();
    for (fd, bytes) in sends {
        if dead.contains(&fd) {
            continue;
        }
        let mut frame = ws_frame(&bytes);
        // Blocking variant queues the send on the httpd task, so it is
        // serialized with handlers and `bytes` stays alive until it is done.
        if unsafe { httpd_ws_send_data(handle as httpd_handle_t, fd, &mut frame) } != ESP_OK {
            dead.push(fd);
        }
    }
    if !dead.is_empty() {
        let mut clients = CLIENTS.lock().unwrap();
        clients.retain(|client| !dead.contains(&client.fd));
        drop(clients);
        for fd in dead {
            log::warn!("ws: send failed, closing {fd}");
            unsafe { httpd_sess_trigger_close(handle as httpd_handle_t, fd) };
        }
    }
}
