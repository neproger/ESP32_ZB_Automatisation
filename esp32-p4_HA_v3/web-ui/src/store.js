import { MSG, COMMAND, decodeFrame, encodeCommand, parseSnapshot } from './proto.js'
import * as model from './model.js'
import { getEvents, setLive } from './events.js'

// Стор: HTML/JS — статика, bootstrap (model+state) — один HTTP-файл, WS — только
// live-дельты. React читает через useSyncExternalStore(store.subscribe, store.getVersion).
//
// Порядок (не теряем изменения):
//   1) WS open → SUBSCRIBE. Сервер регистрирует клиента и копит дельты.
//   2) GET /bootstrap.bin → применяем полный snapshot.
//   3) SYNCED → сервер отдаёт накопленные дельты; дальше live.

let mode = 'live' // 'sync' | 'live'
let version = 0
let status = 'connecting'
let notice = ''
let socket = null
const listeners = new Set()
let lastSeq = -1
let reconnectDelay = 500
let syncId = 0

setLive(false)

const emit = () => {
  version++
  for (const l of listeners) l()
}

function wsUrl() {
  const q = new URLSearchParams(location.search).get('ws')
  if (q) return q
  if (import.meta.env.VITE_WS_URL) return import.meta.env.VITE_WS_URL
  const proto = location.protocol === 'https:' ? 'wss' : 'ws'
  return `${proto}://${location.host}/ws`
}

function applyFrame(type, payload) {
  if (type === MSG.REMOVE) model.applyRemove(payload)
  else model.applyFrame(type, payload)
}

function applyBootstrap(buf) {
  const records = parseSnapshot(buf)
  if (!records) throw new Error('bad bootstrap')
  model.clearAll()
  for (const record of records) model.applyEntity(record.type, record.view)
  mode = 'live'
  reconnectDelay = 500
  setLive(true)
  emit()
  if (socket && socket.readyState === WebSocket.OPEN) {
    socket.send(encodeCommand(COMMAND.SYNCED).bytes)
  }
}

function beginSync() {
  const id = ++syncId
  mode = 'sync'
  setLive(false)
  status = 'syncing'
  emit()
  if (socket && socket.readyState === WebSocket.OPEN) {
    socket.send(encodeCommand(COMMAND.SUBSCRIBE).bytes)
  }
  const ctrl = new AbortController()
  const timer = setTimeout(() => ctrl.abort(), 8000)
  fetch(`${location.origin}/bootstrap.bin`, { cache: 'no-store', signal: ctrl.signal })
    .then((r) => { if (!r.ok) throw new Error(`http ${r.status}`); return r.arrayBuffer() })
    .then((buf) => {
      clearTimeout(timer)
      if (id !== syncId) return
      applyBootstrap(buf)
    })
    .catch((err) => {
      clearTimeout(timer)
      if (id !== syncId) return
      console.warn('bootstrap.bin unavailable:', err)
      status = 'offline'
      emit()
      if (socket) socket.close()
    })
}

function onFrame(buf) {
  const frame = decodeFrame(buf)
  if (!frame) return
  if (frame.seq === lastSeq) return
  lastSeq = frame.seq
  if (mode !== 'live') return
  applyFrame(frame.type, frame.payload)
  emit()
}

function connect() {
  socket = new WebSocket(wsUrl())
  socket.binaryType = 'arraybuffer'
  socket.onopen = () => {
    notice = ''
    lastSeq = -1
    emit()
    beginSync()
  }
  socket.onclose = () => {
    status = 'offline'
    syncId++ // инвалидирует незавершённый bootstrap
    mode = 'live'
    setLive(false)
    emit()
    setTimeout(connect, notice ? 15000 : reconnectDelay)
    if (!notice) reconnectDelay = Math.min(reconnectDelay * 2, 5000)
  }
  socket.onerror = () => socket.close()
  socket.onmessage = (ev) => {
    if (typeof ev.data === 'string') {
      notice = ev.data
      status = 'full'
      emit()
      socket.close()
      return
    }
    onFrame(ev.data)
  }
}

connect()

export const store = {
  subscribe(cb) {
    listeners.add(cb)
    return () => listeners.delete(cb)
  },
  getVersion() {
    return version
  },
  get status() {
    return status
  },
  get notice() {
    return notice
  },
  get locations() {
    return model.locations
  },
  get groups() {
    return model.groups
  },
  get weather() {
    return model.weatherMap
  },
  get wifiStatus() {
    return model.wifiStatusMap
  },
  get settings() {
    return model.settingsMap
  },
  get events() {
    return getEvents()
  },
  get semAutomations() {
    return model.semAutomations
  },
  get semGroupItems() {
    return model.semGroupItems
  },
  get semGroupAutomations() {
    return model.semGroupAutomations
  },
  get semEntities() {
    return model.semEntities
  },
  get semDevices() {
    return model.semDevices
  },
  entityName: model.entityName,
  deviceName: model.deviceName,
  entitiesOfDevice: model.entitiesOfDevice,
  entityProperties: model.entityProperties,
  semState: model.semState,
  capabilities: model.capabilities,
  entityEvents: model.entityEvents,
  send(frame) {
    if (socket && socket.readyState === WebSocket.OPEN) socket.send(frame.bytes)
  },
}
