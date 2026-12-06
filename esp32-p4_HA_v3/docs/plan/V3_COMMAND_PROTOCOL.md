# V3 — аудит команд и единый протокол

> Статус: **внедрён для Domain/Web/Display**. Web использует `VER=4` и
> системные `COMMAND_*`; `ha-web-actions`/`Actions`/`WEB_CMD_*` удалены.
> Генерация JS-констант закрыта как won't fix: JS обновляется вручную.
> Дата: 2026-12-05.
> Связанные документы:
> [V3_UNIFIED_PROTOCOL_CLEANUP.md](V3_UNIFIED_PROTOCOL_CLEANUP.md),
> [V3_ARCHITECTURE_FINDINGS.md](../audits/V3_ARCHITECTURE_FINDINGS.md) (F9).

## 1. Что аудируем

Три разные вещи нельзя смешивать:

| Категория | Что это | Где живёт |
|---|---|---|
| Command | intent: «сделай» | `Domain.post(COMMAND_*)`, executor, очередь сервиса |
| State fact | подтверждённое изменение | `Journal`: `EntityUpserted` / `EntityRemoved` |
| Event | «что-то произошло», не state | `Journal`: `FactKind::Event` + `ha_event_t` |
| Transport control | доставка/синхронизация клиента | Web `SNAPSHOT`, WebSocket/HTTP |

Единый протокол — это общий **Command + State fact + Event**. Transport
control не обязан быть командой Domain.

## 2. Текущая карта команд

### 2.1. Системные команды (`ha-model`)

| ID | Constant | Кто посылает | Executor | Args | Effect |
|---:|---|---|---|---|---|
| 3 | `COMMAND_DISCOVERY` | Web (через adapter) | Zigbee | `u8 seconds` | permit join |
| 4 | `COMMAND_WIFI_SCAN` | Display | Wi-Fi | — | scan → `WIFI_SCAN` state |
| 5 | `COMMAND_WIFI_CONNECT` | Display | Wi-Fi | canonical Wi-Fi args | connect + known AP |
| 6 | `COMMAND_PROPERTY` | Display, Automation, Web | Zigbee | `ha_property_command_t` (32) | device intent; state only by report |
| 7 | `COMMAND_ENTITY_RENAME` | — | — | `ha_entity_rename_t` (40) | **не используется** |
| 8 | `COMMAND_SETTINGS` | Display | config | `u8 brightness` | patch `SETTINGS` |
| 9 | `COMMAND_AUTOMATION_ENABLE` | Display | Automation | `u64 id + u8 enabled` | patch rule enabled |
| 10 | `COMMAND_ENTITY_PUT` | — | — | `u32 entity + key + record` | **не используется** |
| 11 | `COMMAND_ENTITY_REMOVE` | — | — | `u32 entity + key` | **не используется** |
| 12 | `COMMAND_DEVICE_RENAME` | — | — | `u64 device + name[32]` | **не используется** |
| 13 | `COMMAND_DEVICE_REMOVE` | — | — | `u64 device` | **не используется** |

Код: `crates/ha-model/src/canonical/ids.rs:73-85`.
Регистрация: `ha-zigbee-service` (3, 6), `ha-wifi` (4, 5),
`ha-config` (8), `ha-automation` (9). Команды 7, 10–13 пока не имеют
executor'ов.

### 2.2. Web-команды до миграции (`ha-web`, отдельный namespace)

> Исторический срез: `WEB_CMD_*`, `Actions` и `ha-web-actions` удалены.

| Web ID | Constant | Что делает сейчас | Кому соответствует в системе |
|---:|---|---|---|
| 1 | `SNAPSHOT` | transport control | — |
| 2 | `SNAPSHOT_STATE` | transport control | — |
| 4 | `AUTOMATION_PUT` | `ha_config::put_record(AUTOMATION)` | `ENTITY_PUT(AUTOMATION)` |
| 5 | `AUTOMATION_REMOVE` | `ha_config::remove(AUTOMATION)` | `ENTITY_REMOVE(AUTOMATION)` |
| 8 | `DISCOVERY` | `Domain.post(COMMAND_DISCOVERY)` | `COMMAND_DISCOVERY` |
| 9 | `GROUP_PUT` | `ha_config::put_record(GROUP)` | `ENTITY_PUT(GROUP)` |
| 10 | `GROUP_REMOVE` | `ha_config::remove(GROUP)` | `ENTITY_REMOVE(GROUP)` |
| 13 | `LOCATION_PUT` | `ha_config::put_record(LOCATION)` | `ENTITY_PUT(LOCATION)` |
| 16 | `GROUP_ITEM_PUT` | `ha_config::put_record(GROUP_ITEM)` | `ENTITY_PUT(GROUP_ITEM)` |
| 17 | `GROUP_ITEM_REMOVE` | `ha_config::remove(GROUP_ITEM)` | `ENTITY_REMOVE(GROUP_ITEM)` |
| 18 | `ENTITY_RENAME` | `ha_device::rename_entity` | `COMMAND_ENTITY_RENAME` |
| 19 | `PROPERTY_COMMAND` | `Domain.post(COMMAND_PROPERTY)` | `COMMAND_PROPERTY` |
| 20 | `DEVICE_RENAME` | `ha_device::rename` | `COMMAND_DEVICE_RENAME` |
| 21 | `LOGICAL_DEVICE_REMOVE` | `ha_device::remove` | `COMMAND_DEVICE_REMOVE` |
| 22 | `GROUP_AUTOMATION_PUT` | `ha_config::put_record(GROUP_AUTOMATION)` | `ENTITY_PUT(GROUP_AUTOMATION)` |
| 23 | `GROUP_AUTOMATION_REMOVE` | `ha_config::remove(GROUP_AUTOMATION)` | `ENTITY_REMOVE(GROUP_AUTOMATION)` |

Код: `crates/ha-web/src/lib.rs:136-153`,
`crates/ha-web-service/src/lib.rs:473-536`,
`crates/ha-web-actions/src/lib.rs:22-78`.

### 2.3. Прямые операции вне Domain (до миграции)

`ha-web-actions` (удалён) вызывал не команды, а функции сервисов:

| Вызов | Кто | Что заменяет |
|---|---|---|
| `ha_config::put_record` | Web | `ENTITY_PUT` |
| `ha_config::remove` | Web | `ENTITY_REMOVE` |
| `ha_device::rename_entity` | Web | `ENTITY_RENAME` |
| `ha_device::rename` | Web | `DEVICE_RENAME` |
| `ha_device::remove` | Web | `DEVICE_REMOVE` |

Код: `crates/ha-web-actions/src/lib.rs:46-68`,
`crates/ha-config/src/lib.rs:71,134`,
`crates/ha-device/src/lib.rs:338,356,641`.

## 3. Что дублирует что

### 3.1. Точные дубли команд

| Дубль | Оригинал | Решение |
|---|---|---|
| Web `PROPERTY_COMMAND` (19) | `COMMAND_PROPERTY` (6) | Web шлёт 6 |
| Web `DISCOVERY` (8) | `COMMAND_DISCOVERY` (3) | Web шлёт 3 |
| Web `ENTITY_RENAME` (18) | `COMMAND_ENTITY_RENAME` (7) | Web шлёт 7 |
| Web `DEVICE_RENAME` (20) | `COMMAND_DEVICE_RENAME` (12) | Web шлёт 12 |
| Web `LOGICAL_DEVICE_REMOVE` (21) | `COMMAND_DEVICE_REMOVE` (13) | Web шлёт 13 |
| Web `*_PUT` (4, 9, 13, 16, 22) | `COMMAND_ENTITY_PUT` (10) | Web шлёт 10 + entity |
| Web `*_REMOVE` (5, 10, 17, 23) | `COMMAND_ENTITY_REMOVE` (11) | Web шлёт 11 + entity |

### 3.2. Не дубли, но пересекаются

| Пара | Почему оставить |
|---|---|
| `COMMAND_SETTINGS` (8) vs `ENTITY_PUT(SETTINGS)` | SETTINGS — patch одного поля; generic PUT — полная запись. Не давать SETTINGS в `ENTITY_PUT`; UI не должен делать read-modify-write. |
| `COMMAND_AUTOMATION_ENABLE` (9) vs `ENTITY_PUT(AUTOMATION)` | enable — patch одного бита; PUT — полная замена правила. Оставить оба. |
| `COMMAND_WIFI_CONNECT` (5) vs `ENTITY_PUT(WIFI_KNOWN)` | connect — intent к радио; known AP — следствие. `WIFI_KNOWN` клиентам не писать. |
| `COMMAND_PROPERTY` (6) vs `PROPERTY_STATE` fact | command — intent; state — report. Команда не меняет state. |
| `COMMAND_DISCOVERY` (3) | один на всех; не дублировать Web-версией. |

### 3.3. Команды, которых не должно быть у клиентов

Клиент не пишет напрямую:

- `PROPERTY_STATE` — только report/адаптер;
- `ENTITY`, `LOGICAL_DEVICE`, `CAPABILITIES` — lifecycle через Device/adapter;
- `WEATHER` — System;
- `WIFI_SCAN`, `WIFI_STATUS` — Wi-Fi service;
- `WIFI_KNOWN` — Wi-Fi service (connect/provisioning).

Поэтому `ENTITY_PUT/REMOVE` — не «любая сущность», а только config-набор.

## 4. Аудит событий

### 4.1. Что публикуется

| Fact/Event | Источник | Смысл |
|---|---|---|
| `EntityUpserted` | Domain | state/config изменился |
| `EntityRemoved` | Domain | запись удалена |
| `Event` id 1–3 | Zigbee | single/double/hold кнопки |
| `Event` id 4–7 | System | minute/half-hour/hour/day tick |
| `Event` id 8 | System | `WEATHER_CHANGED` |
| `CommandSent` | Domain | audit принятой команды |
| `Error` | Domain | ошибка storage/get/put |

Код: `crates/ha-domain/src/fact.rs`, `crates/ha-model/src/canonical/ids.rs:88-95`,
`crates/ha-system/src/lib.rs:159-166`,
`crates/ha-system/src/geo.rs:60-65`,
`crates/ha-zigbee-service/src/lib.rs:636`.

### 4.2. Точные дубли событий

**Не найдено.** Event ID уникальны.

### 4.3. Пересечения, которые надо сохранить

| Пара | Почему не дубль |
|---|---|
| `WEATHER_CHANGED` event + `WEATHER` upsert | event только при смене condition; state обновляется всегда. |
| `MINUTE/HALF_HOUR/HOUR/DAY` + `SYSTEM_*` state | event — trigger; state — текущее время. |
| Кнопочные `EVENT_*` + `PROPERTY_STATE` | action — событие, не состояние. |
| `COMMAND_SENT` + `EntityUpserted` | audit vs state. |
| `ERROR` + `CommandSent` | ошибка vs принятая команда. |
| `WIFI_STATUS` + `WIFI_SCAN` | статус соединения vs список сетей. |

Вывод: события уже на едином языке. Дубли есть только в командах.

## 5. Целевой единый протокол

### 5.1. Команды

| ID | Constant | Args | Executor | Allowed |
|---:|---|---|---|---|
| 3 | `COMMAND_DISCOVERY` | `u8 seconds` | Zigbee | all clients |
| 4 | `COMMAND_WIFI_SCAN` | — | Wi-Fi | all clients |
| 5 | `COMMAND_WIFI_CONNECT` | canonical Wi-Fi args | Wi-Fi | all clients |
| 6 | `COMMAND_PROPERTY` | `ha_property_command_t` | Zigbee | all clients |
| 7 | `COMMAND_ENTITY_RENAME` | `u64 entity + name[32]` | Device | `ENTITY` only |
| 8 | `COMMAND_SETTINGS` | `u8 brightness` | config | all clients |
| 9 | `COMMAND_AUTOMATION_ENABLE` | `u64 id + u8 enabled` | Automation | all clients |
| 10 | `COMMAND_ENTITY_PUT` | `u32 entity + key + record` | config | `AUTOMATION`, `GROUP`, `GROUP_ITEM`, `GROUP_AUTOMATION`, `LOCATION` |
| 11 | `COMMAND_ENTITY_REMOVE` | `u32 entity + key` | config | `AUTOMATION`, `GROUP`, `GROUP_ITEM`, `GROUP_AUTOMATION` |
| 12 | `COMMAND_DEVICE_RENAME` | `u64 device + name[32]` | Device | `LOGICAL_DEVICE` only |
| 13 | `COMMAND_DEVICE_REMOVE` | `u64 device` | Device | `LOGICAL_DEVICE` only |

Правила:

- `COMMAND_ENTITY_PUT/REMOVE` — config-набор; lifecycle/state/Wi-Fi запрещены.
- `COMMAND_SETTINGS` не входит в `ENTITY_PUT`; это patch.
- `COMMAND_AUTOMATION_ENABLE` не входит в UI как `ENTITY_PUT`; это patch.
- `ENTITY_RENAME`/`DEVICE_*` — lifecycle, не generic PUT.
- Для `ENTITY_PUT/REMOVE` используется `ConfigEntity::geometry()` в
  `ha-model`; Web/config/MQTT не дублируют размеры.

### 5.2. Транспорт

- Web `COMMAND` frame: `[cmd u8][args]`.
- `cmd` 3–13 — системные команды; 1–2 — transport controls
  (`SNAPSHOT`, `SNAPSHOT_STATE`).
- `ha-web` не знает `Actions`; он только кодирует/декодирует.
- `ha-web-service` для системных команд вызывает
  `DomainHandle::post_system(command, SOURCE_UI)`.
- `VER` поднимается до `4`; старые `WEB_CMD_*` не принимаются.
- Display/Automation/MQTT используют те же ID и payload'ы.

### 5.3. Семантика

- Command — intent; `Domain.post` возвращает только accept/reject.
- Executor короткий: validate + `try_send`.
- Config/Device task применяет и публикует `EntityUpserted`/`EntityRemoved`.
- Устройство меняет state только report'ом.
- `COMMAND_SENT` — audit, не ACK и не state.
- Pending/retry/timeout — внутри сервиса/adapter, не в Domain.

## 6. План внедрения

1. **ID** — сделано: 7, 9–13 в `ha-model`.
2. **Domain protocol** — сделано: `SystemCommand`, `ConfigEntity`,
   `ConfigEntity::geometry`, `DomainHandle::post_system`,
   `register_command_with_source`.
3. **Geometry** — сделано внутри `ConfigEntity::geometry`; тесты
   roundtrip/размеров есть.
4. **Executors** — сделано: `ha-config` (8, 10, 11), `ha-device`
   (7, 12, 13); обе задачи с bounded-очередями, flash вне transport task.
5. **Web codec** — сделано: `VER=4`, системные ID, `ENTITY_PUT/REMOVE`;
   `WEB_CMD_*` удалены.
6. **Web service** — сделано: `Domain.post_system` для всех команд;
   `Actions` и `ha-web-actions` удалены.
7. **Web UI** — сделано вручную: системные `COMMAND_*`, generic entity,
   `SNAPSHOT` сохранён. Генерация констант — F8/A2.
8. **Display/Automation** — сделано: те же `SystemCommand`/`COMMAND_*`;
   `AUTOMATION_ENABLE=9` применён.
9. **P4 smoke** — не выполнен: toggle, discovery, group put/remove,
   automation put/remove, rename, device remove.

## 7. Открытые решения

1. Где `config_geometry`: `ha-model` или `ha-schema`?
2. `COMMAND_SENT` target для CRUD: entity/key в audit-факте или нет?
3. `ENTITY_PUT` для `SETTINGS`: запретить (рекомендуется) или разрешить
   как full replace?
4. Web `VER=4`: подтвердить protocol bump.
5. MQTT source ID: добавить `SOURCE_MQTT` сейчас или позже?

## 8. Вывод

- События уже едины; дублей нет.
- Команды были раздвоены: системные `COMMAND_*` и Web `WEB_CMD_*`; сейчас один набор.
- Почти все Web-команды — точные дубли системных команд или прямых
  config/Device операций.
- Целевой протокол: 11 команд (3–13), из них 7, 10–13 — новые/неиспользуемые;
  `SNAPSHOT` остаётся транспортом.
- После внедрения `ha-web-actions`, `WEB_CMD_*` и прямые вызовы
  config/Device из Web исчезают.
