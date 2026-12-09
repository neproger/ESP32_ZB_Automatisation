// Кадры протокола v4 (canonical ha-model + системные COMMAND_*). Little-endian, заголовок 8 байт.
//
// Web — тупой транспорт canonical-модели: кадры несут canonical structs verbatim
// (layout = ha_model, LE, fixed-width, reserved=0), а интерпретация живёт в браузере.
//   UPSERT: [type=ha_entity_t][key][record]
//   REMOVE: [type][key]
//   EVENT:  [WEB_MSG_EVENT][ha_event_t]
//   COMMAND:[WEB_MSG_COMMAND][cmd][args]   (args — canonical struct verbatim)
import { COMMAND_VALUE, VALUE_KIND } from './semantics.js'

export const MSG = {
  SYNC_BEGIN: 0x01,
  SYNC_END: 0x02,
  REMOVE: 0x03, // server → browser: [entity_type][key]
  EVENT: 0xE0, // device → browser: payload = ha_event_t verbatim (вне диапазона ha_entity_t)
  COMMAND: 0x20,
}

// Тип сущности = числовое значение ha_entity_t (стабильный canonical ABI, не переиспользуется).
export const ENTITY = {
  AUTOMATION: 4,
  LOCATION: 6,
  GROUP: 7,
  GROUP_ITEM: 8,
  WEATHER: 9,
  WIFI_SCAN: 10,
  WIFI_KNOWN: 11,
  WIFI_STATUS: 12,
  SETTINGS: 13,
  ENTITY: 14,
  PROPERTY_STATE: 15,
  CAPABILITIES: 16,
  LOGICAL_DEVICE: 17,
  GROUP_AUTOMATION: 18,
}

// Системные ID из ha_model. 1–2 — transport controls, 3–13 — Domain commands.
export const COMMAND = {
  SNAPSHOT: 1,
  SNAPSHOT_STATE: 2,
  SUBSCRIBE: 0x10,
  SYNCED: 0x11,
  DISCOVERY: 3,
  WIFI_SCAN: 4,
  WIFI_CONNECT: 5,
  PROPERTY: 6,
  ENTITY_RENAME: 7,
  SETTINGS: 8,
  AUTOMATION_ENABLE: 9,
  ENTITY_PUT: 10,
  ENTITY_REMOVE: 11,
  DEVICE_RENAME: 12,
  DEVICE_REMOVE: 13,
}

export const HDR = 8
export const VER = 4

// Размеры canonical форм (ключ+запись, verbatim layout ha_model) для bulk-файлов.
// Зеркало canonical-форм (ключ+запись). Источник истины — ha_model; размеры там
// зафиксированы _Static_assert, поэтому правка структуры в C ломает сборку прошивки —
// при этом обнови и этот список (иначе страница молча читает не то).
export const SIZES = {
  17: { key: 8, rec: 80 },   // LOGICAL_DEVICE
  14: { key: 8, rec: 40 },   // ENTITY
  15: { key: 16, rec: 8 },   // PROPERTY_STATE
  16: { key: 8, rec: 216 },  // CAPABILITIES
  4: { key: 8, rec: 456 },   // AUTOMATION
  8: { key: 16, rec: 36 },   // GROUP_ITEM
  18: { key: 16, rec: 36 },  // GROUP_AUTOMATION
  7: { key: 8, rec: 32 },    // GROUP
  6: { key: 8, rec: 60 },    // LOCATION
  9: { key: 8, rec: 16 },    // WEATHER
  12: { key: 8, rec: 36 },   // WIFI_STATUS
  13: { key: 1, rec: 8 },    // SETTINGS
}

// HTTP bulk-файл: 'HASM' (model) или 'HAS1' (полный) + ver u8 + flags u8 + reserved u16 +
// count u32, затем count × [type u8][key][record]. Возвращает [{ type, view }] или null.
export function parseSnapshot(buffer) {
  const dv = new DataView(buffer)
  if (dv.byteLength < 12) return null
  const magic = String.fromCharCode(dv.getUint8(0), dv.getUint8(1), dv.getUint8(2), dv.getUint8(3))
  if ((magic !== 'HASM' && magic !== 'HAS1') || dv.getUint8(4) !== 1) return null
  const count = dv.getUint32(8, true)
  const out = []
  let off = 12
  for (let i = 0; i < count; i++) {
    if (off + 1 > dv.byteLength) return null
    const type = dv.getUint8(off)
    off += 1
    const s = SIZES[type]
    if (!s || off + s.key + s.rec > dv.byteLength) return null
    out.push({ type, view: new DataView(dv.buffer, dv.byteOffset + off, s.key + s.rec) })
    off += s.key + s.rec
  }
  return out
}

export function snapshotState() {
  return encodeCommand(COMMAND.SNAPSHOT_STATE)
}

export function decodeFrame(buf) {
  const dv = new DataView(buf)
  if (dv.byteLength < HDR || dv.getUint8(0) !== VER) return null
  const len = dv.getUint16(2, true)
  if (HDR + len > dv.byteLength) return null
  return { type: dv.getUint8(1), seq: dv.getUint16(4, true), payload: new DataView(buf, HDR, len) }
}

let seqCounter = 0

export function encodeCommand(cmd, args = new Uint8Array(0)) {
  const payload = new Uint8Array(1 + args.length)
  payload[0] = cmd
  payload.set(args, 1)
  return encodeFrame(MSG.COMMAND, payload)
}

export function encodeFrame(type, payload, seq) {
  const s = (seq === undefined ? ++seqCounter : seq) & 0xffff
  const out = new Uint8Array(HDR + payload.length)
  const dv = new DataView(out.buffer)
  dv.setUint8(0, VER)
  dv.setUint8(1, type)
  dv.setUint16(2, payload.length, true)
  dv.setUint16(4, s, true)
  out.set(payload, HDR)
  return { seq: s, bytes: out }
}

const enc = new TextEncoder()
function putText(out, off, text, max) {
  out.set(enc.encode(text || '').subarray(0, max - 1), off)
}

// HA_ENTITY_ID_SOURCE: «то же, что источник триггера».
export const ENTITY_SOURCE = 0xFFFFFFFFFFFFFFFFn

// --- canonical structs verbatim (layout = ha_model) --------------------------

// ha_property_command_t (32): entity u64@0, property i32@8, action u8@12, reserved[3],
// ha_command_value_t@16 {kind i32, scalar{kind i32@+4, value@+8} | xy{x@+4, y@+8}},
// reserved2[4]@28 (явный tail padding; wire = sizeof(struct)).
export function propertyCommand({ entity, property, action, value }) {
  const kind = value == null ? COMMAND_VALUE.NONE : value.xy ? COMMAND_VALUE.XY : COMMAND_VALUE.SCALAR
  const out = new Uint8Array(32)
  const dv = new DataView(out.buffer)
  dv.setBigUint64(0, BigInt(entity), true)
  dv.setInt32(8, Number(property) || 0, true)
  dv.setUint8(12, Number(action) || 0)
  dv.setInt32(16, kind, true)
  if (kind === COMMAND_VALUE.SCALAR) {
    dv.setInt32(20, VALUE_KIND.FLOAT, true)
    dv.setFloat32(24, Number(value) || 0, true)
  } else if (kind === COMMAND_VALUE.XY) {
    dv.setFloat32(20, Number(value.xy.x) || 0, true)
    dv.setFloat32(24, Number(value.xy.y) || 0, true)
  }
  return encodeCommand(COMMAND.PROPERTY, out)
}

// ha_entity_rename_t (40): entity u64@0, name[32]@8.
export function entityRename(entityId, name) {
  const out = new Uint8Array(40)
  new DataView(out.buffer).setBigUint64(0, BigInt(entityId), true)
  putText(out, 8, name, 32)
  return encodeCommand(COMMAND.ENTITY_RENAME, out)
}

// DEVICE_RENAME: ha_device_id_t + char name[32].
export function deviceRename(deviceId, name) {
  const out = new Uint8Array(40)
  new DataView(out.buffer).setBigUint64(0, BigInt(deviceId), true)
  putText(out, 8, name, 32)
  return encodeCommand(COMMAND.DEVICE_RENAME, out)
}

// LOGICAL_DEVICE_REMOVE: ha_device_id_t.
export function deviceRemove(deviceId) {
  const out = new Uint8Array(8)
  new DataView(out.buffer).setBigUint64(0, BigInt(deviceId), true)
  return encodeCommand(COMMAND.DEVICE_REMOVE, out)
}

function u64Key(id) {
  const out = new Uint8Array(8)
  new DataView(out.buffer).setBigUint64(0, BigInt(id), true)
  return out
}

// Generic config mutation: args = u32 entity + key + record.
function entityPut(entityType, key, record) {
  const out = new Uint8Array(4 + key.length + record.length)
  new DataView(out.buffer).setUint32(0, entityType, true)
  out.set(key, 4)
  out.set(record, 4 + key.length)
  return encodeCommand(COMMAND.ENTITY_PUT, out)
}

// Generic config removal: args = u32 entity + key.
function entityRemove(entityType, key) {
  const out = new Uint8Array(4 + key.length)
  new DataView(out.buffer).setUint32(0, entityType, true)
  out.set(key, 4)
  return encodeCommand(COMMAND.ENTITY_REMOVE, out)
}

export function snapshot() {
  return encodeCommand(COMMAND.SNAPSHOT)
}

// DISCOVERY args = u8 seconds (0 — стоп). Транспорт решает adapter.
export function startDiscovery(seconds = 180) {
  return encodeCommand(COMMAND.DISCOVERY, new Uint8Array([Math.max(0, Math.min(255, seconds))]))
}

// GROUP: ha_group_key_t + ha_group_record_t (8+32).
export function groupPut(id, title) {
  const record = new Uint8Array(32)
  putText(record, 0, title, 32)
  return entityPut(ENTITY.GROUP, u64Key(id), record)
}

export function groupRemove(id) {
  return entityRemove(ENTITY.GROUP, u64Key(id))
}

// GROUP_ITEM: key (16) = group_id + entity; record (36) = order + title.
export function groupItemPut(groupId, item) {
  const key = new Uint8Array(16)
  const keyView = new DataView(key.buffer)
  keyView.setBigUint64(0, BigInt(groupId), true)
  keyView.setBigUint64(8, BigInt(item.entity), true)
  const record = new Uint8Array(36)
  new DataView(record.buffer).setUint16(0, Number(item.order) || 0, true)
  putText(record, 4, item.title, 32)
  return entityPut(ENTITY.GROUP_ITEM, key, record)
}

export function groupItemRemove(groupId, entity) {
  const key = new Uint8Array(16)
  const dv = new DataView(key.buffer)
  dv.setBigUint64(0, BigInt(groupId), true)
  dv.setBigUint64(8, BigInt(entity), true)
  return entityRemove(ENTITY.GROUP_ITEM, key)
}

// GROUP_AUTOMATION: key (16) = group_id + automation_id; record (36).
export function groupAutomationPut(groupId, item) {
  const key = new Uint8Array(16)
  const keyView = new DataView(key.buffer)
  keyView.setBigUint64(0, BigInt(groupId), true)
  keyView.setBigUint64(8, BigInt(item.automationId), true)
  const record = new Uint8Array(36)
  new DataView(record.buffer).setUint16(0, Number(item.order) || 0, true)
  putText(record, 4, item.title, 32)
  return entityPut(ENTITY.GROUP_AUTOMATION, key, record)
}

export function groupAutomationRemove(groupId, automationId) {
  const key = new Uint8Array(16)
  const dv = new DataView(key.buffer)
  dv.setBigUint64(0, BigInt(groupId), true)
  dv.setBigUint64(8, BigInt(automationId), true)
  return entityRemove(ENTITY.GROUP_AUTOMATION, key)
}

// ha_location_record_t (60): latitude f32@0, longitude f32@4, tz_offset_min i16@8,
// flags u8@10, reserved u8@11, name[48]@12.
export function encodeLocationRecord(r) {
  const out = new Uint8Array(60)
  const dv = new DataView(out.buffer)
  dv.setFloat32(0, Number(r.latitude) || 0, true)
  dv.setFloat32(4, Number(r.longitude) || 0, true)
  dv.setInt16(8, Math.round(Number(r.tzOffsetMin) || 0), true)
  let flags = 0
  if (r.tzAuto) flags |= 1
  if (r.posAuto) flags |= 2
  dv.setUint8(10, flags)
  putText(out, 12, r.name, 48)
  return out
}

// LOCATION: ha_device_id_t + ha_location_record_t (8+60).
export function locationPut(uid, r) {
  return entityPut(ENTITY.LOCATION, u64Key(uid), encodeLocationRecord(r))
}

export function automationRemove(id) {
  return entityRemove(ENTITY.AUTOMATION, u64Key(id))
}

// ha_rule_t (456) — плоский POD (offsetof-инварианты ha_rule.h):
//   triggers[4](32 each)@0   {entity u64, event_id i32@8, property i32@12, value f32@16,
//                             value2 f32@20, minutes_of_day u16@24, kind u8@26, op u8@27,
//                             edge u8@28, weekday_mask u8@29, reserved[2]@30}
//                             kind: 0 event, 1 time, 2 legacy state(op/edge),
//                             3 change (fires on any update; op/edge ignored)
//   actions[4](32 each)@128  {ref(16){entity u64, property i32@8, reserved u32@12},
//                             value(12)@16 {kind i32, scalar{i32 kind@+4, f32 value@+8} | xy{f32 x@+4,y@+8}},
//                             action u8@28, branch u8@29 (0=then, 1=else), reserved[2]@30}
//   conditions[4](32 each)@256 {ref(16), cmp{op u8@16, reserved[3], value f32@20, value2 f32@24}, reserved u32@28}
//   enabled u8@384, trigger_count u8@385, action_count u8@386, conditions_count u8@387, reserved[4]@388,
//   name[64]@392
const RULE_TRIGGERS_OFF = 0
const RULE_ACTIONS_OFF = 128
const RULE_CONDITIONS_OFF = 256
const RULE_OFF_ENABLED = 384
const RULE_OFF_TRIGGER_COUNT = 385
const RULE_OFF_ACTION_COUNT = 386
const RULE_OFF_CONDITIONS_COUNT = 387
const RULE_OFF_NAME = 392
const RULE_NAME_MAX = 64
const RULE_TRIGGER_SIZE = 32
const RULE_ACTION_SIZE = 32
const CONDITION_SIZE = 32
const RULE_MAX_TRIGGERS = 4
const RULE_MAX_ACTIONS = 4
const RULE_MAX_CONDITIONS = 4
const RULE_SIZE = 456

function encodeTrigger(dv, o, t) {
  const kind = Number(t.kind) || 0
  const state = kind === 2 || kind === 3
  dv.setBigUint64(o, kind === 0 || state ? BigInt(t.entity ?? ENTITY_SOURCE) : 0n, true)
  dv.setInt32(o + 8, kind === 0 ? Number(t.eventId) || 0 : 0, true)
  dv.setInt32(o + 12, state ? Number(t.property) || 0 : 0, true)
  dv.setFloat32(o + 16, kind === 2 ? Number(t.value) || 0 : 0, true)
  dv.setFloat32(o + 20, kind === 2 ? Number(t.value2) || 0 : 0, true)
  dv.setUint16(o + 24, kind === 1 ? Number(t.minutesOfDay) || 0 : 0, true)
  dv.setUint8(o + 26, kind)
  dv.setUint8(o + 27, kind === 2 ? Number(t.op) || 1 : 0)
  dv.setUint8(o + 28, kind === 2 ? Number(t.edge) || 0 : 0)
  dv.setUint8(o + 29, kind === 1 ? Number(t.weekdayMask) || 0 : 0)
}

function encodeAction(dv, o, a) {
  dv.setBigUint64(o, BigInt(a.entity ?? ENTITY_SOURCE), true)
  dv.setInt32(o + 8, Number(a.property) || 0, true)
  const v = o + 16
  const vk = a.valueKind ?? (a.value == null ? COMMAND_VALUE.NONE : a.x != null ? COMMAND_VALUE.XY : COMMAND_VALUE.SCALAR)
  dv.setInt32(v, vk, true)
  if (vk === COMMAND_VALUE.SCALAR) {
    dv.setInt32(v + 4, VALUE_KIND.FLOAT, true)
    dv.setFloat32(v + 8, Number(a.value) || 0, true)
  } else if (vk === COMMAND_VALUE.XY) {
    dv.setFloat32(v + 4, Number(a.x) || 0, true)
    dv.setFloat32(v + 8, Number(a.y) || 0, true)
  }
  dv.setUint8(o + 28, Number(a.action) || 0)
  dv.setUint8(o + 29, Number(a.branch) || 0)
}

function encodeRule(dv, base, rule) {
  const triggers = (rule.triggers || []).slice(0, RULE_MAX_TRIGGERS)
  const actions = (rule.actions || []).slice(0, RULE_MAX_ACTIONS)
  const conds = (rule.conditions || []).slice(0, RULE_MAX_CONDITIONS)
  for (let i = 0; i < triggers.length; i++) {
    encodeTrigger(dv, base + RULE_TRIGGERS_OFF + i * RULE_TRIGGER_SIZE, triggers[i])
  }
  for (let i = 0; i < actions.length; i++) {
    encodeAction(dv, base + RULE_ACTIONS_OFF + i * RULE_ACTION_SIZE, actions[i])
  }
  for (let i = 0; i < conds.length; i++) {
    const p = base + RULE_CONDITIONS_OFF + i * CONDITION_SIZE
    const c = conds[i]
    dv.setBigUint64(p, BigInt(c.entity ?? ENTITY_SOURCE), true)
    dv.setInt32(p + 8, Number(c.property) || 0, true)
    dv.setUint8(p + 16, Number(c.op) || 1)
    dv.setFloat32(p + 20, Number(c.value) || 0, true)
    dv.setFloat32(p + 24, Number(c.value2) || 0, true)
  }
  dv.setUint8(base + RULE_OFF_ENABLED, rule.enabled ? 1 : 0)
  dv.setUint8(base + RULE_OFF_TRIGGER_COUNT, triggers.length)
  dv.setUint8(base + RULE_OFF_ACTION_COUNT, actions.length)
  dv.setUint8(base + RULE_OFF_CONDITIONS_COUNT, conds.length)
  /* name[32] — байтовый лимит: режем UTF-8, не разрывая символ (иначе RangeError). */
  let name = enc.encode(rule.name || '')
  if (name.length > RULE_NAME_MAX - 1) {
    let n = RULE_NAME_MAX - 1
    while (n > 0 && (name[n] & 0xc0) === 0x80) n--
    name = name.subarray(0, n)
  }
  new Uint8Array(dv.buffer, dv.byteOffset + base + RULE_OFF_NAME, name.length).set(name)
}

// AUTOMATION: ha_automation_key_t + ha_rule_t (8+456).
export function automationPut(id, rule) {
  const record = new Uint8Array(RULE_SIZE)
  encodeRule(new DataView(record.buffer), 0, rule)
  return entityPut(ENTITY.AUTOMATION, u64Key(id), record)
}
