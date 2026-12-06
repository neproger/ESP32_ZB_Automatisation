# V3 — единый протокол и архитектурная чистка

> Статус: **A1/A3 implemented; A2 (генерация JS-констант) закрыт как won't fix; B1 done**.
> Основание: аудит V3 от 2026-12-04 и решение оператора: система должна
> работать на одном языке, без адаптеров между потребителями и Domain.
> Команды, события и подписки — общие для Web, Display, Automation и будущего
> MQTT; различается только транспорт.
> Полный перечень проблем: [V3_ARCHITECTURE_FINDINGS.md](../audits/V3_ARCHITECTURE_FINDINGS.md).
> Детальный аудит команд и событий: [V3_COMMAND_PROTOCOL.md](V3_COMMAND_PROTOCOL.md).
> Базовый план портирования Stages 1–8 закрыт:
> [V2_TO_RUST_PORTING_PLAN.md](../archive/plan/V2_TO_RUST_PORTING_PLAN.md).

## 0. Главное решение

**Единый язык системы — canonical `ha-model` + Domain semantics.**

Это тот же язык, что в V2:

- `Entity`, `Property`, `State`, `Event`, `Command`, `Capability`, `Rule`;
- стабильные числовые ID и fixed record layout;
- `Fact` / `FactKind` / `CanonicalCommand`;
- `PROPERTY_STATE`, `ENTITY`, `GROUP`, `AUTOMATION` и остальные canonical records.

Web, Display, Automation и System говорят на этом языке. Меняется только
транспорт: WebSocket/HTTP, LVGL, внутренняя очередь. Транспорт не переводит
смысл в другой словарь.

**Адаптер допустим только на границе Zigbee ↔ Domain:**

```text
ZCL / EUI64 / endpoint / cluster / attribute
        │  zigbee-devices / ha-zigbee-service
        ▼
canonical Entity / Property / State / Event / Command
        │
        ├── Display
        ├── Web
        ├── Automation
        └── System
```

Web не является адаптером. Web — клиент, который передаёт canonical forms
байтами. Команда браузера — это тот же `CanonicalCommand`, что команда
Display или Automation, а не отдельный `Actions`-словарь.

## 0.1. Команда — intent, а не вызов

Это правило нельзя размывать при переходе на общую командную шину.

```text
client → Domain.post(COMMAND_*) → короткий executor → очередь сервиса
                                                        │
                                                        ▼
                                          применение / radio / flash
                                                        │
                                                        ▼
                                      Domain state + Journal fact
                                                        │
                                                        ▼
                                             subscribers (Web/Display/MQTT)
```

- Команда не создаёт `future`, `oneshot`, pending-запись или ожидание ACK.
- `Domain.post` возвращает только локальный результат: команда известна и
  принята исполнителем, либо отвергнута. Это не подтверждение применения.
- Executor короткий: проверить args и сделать `try_send` в bounded-очередь
  сервиса. Flash/radio/socket — в задаче сервиса, не в executor и не в
  transport task.
- `COMMAND_SENT` — audit-факт, а не state и не ACK. Он не означает, что
  устройство что-то применило.
- Результат применения — обычный факт: `ENTITY_UPSERTED`/`ENTITY_REMOVED`
  или report от устройства. Подписчики читают state из Domain.
- Domain — единственный canonical state в рантайме. Клиент не хранит
  source of truth и не ждёт ответа, чтобы показать новое состояние.
- Pending/retry/timeout, если нужны, живут внутри сервиса/adapter и не
  протекают в Domain API.

Различие по типам команд:

- `COMMAND_PROPERTY`, `COMMAND_DISCOVERY`, `COMMAND_WIFI_*` — intent к
  устройству/радио. State меняется только report/фактом, не командой.
- `COMMAND_ENTITY_PUT/REMOVE`, `COMMAND_*_RENAME`, `COMMAND_DEVICE_REMOVE` —
  config mutation. Когда сервис применил её, он пишет Domain и публикует
  `ENTITY_UPSERTED`/`ENTITY_REMOVED`. Клиент узнаёт результат из факта.
- `COMMAND_AUTOMATION_ENABLE` — config mutation правила; automation task
  пишет запись и публикует факт. Срабатывание правила — отдельный факт.

Никто в системе никого не ждёт: ни transport, ни Domain, ни сервис.

## 1. Что сейчас не так

Сейчас в consumer-пути появился второй смысловой слой:

```text
browser
  → ha-web (frames + Actions trait)
  → ha-web-service
  → ha-web-actions  ← адаптер: Action → Domain/config/Device
  → Domain / config / Device
```

`ha-web-actions` — это не транспорт. Он переводит один API в другой. Именно
это оператор называет костылём: система работает через адаптер, хотя должна
работать на одном протоколе.

Вторая проблема — отдельный набор `WEB_CMD_*` в браузере. Display и Automation
посылают системные `COMMAND_*`, а Web — свои `WEB_CMD_*`, которые нужно
переводить. Это второй словарь команд.

В V2 `web_commands.c` хотя бы вызывал `domain_post`, `domain_entity_put`,
`device_rename` напрямую. V3 должен пойти дальше: **не просто убрать
`ha-web-actions`, а сделать CRUD и rename такими же командами Domain, как
`COMMAND_PROPERTY`**. Тогда Web, Display, Automation и будущий MQTT будут
посылать один и тот же набор команд.

## 2. Целевая картина

```text
                         canonical ha-model
                                  │
      ┌───────────────┬───────────┼───────────┬──────────────┐
      ▼               ▼           ▼           ▼              ▼
   Display          Web        Automation    System        Zigbee
   client         client        service     service       adapter
      │               │           │           │              │
      └───────────────┴───────────┴───────────┘              │
                       Domain / config / Device               │
                                  ▲                          │
                                  └──────── canonical ───────┘
```

Правила:

- `ha-model` — единственный словарь команд, событий и записей.
- Domain — единственный вход для команд клиентов и единственный writer state.
- Web/Display — клиенты. Они читают Domain и постят общие команды в Domain.
- Config/Device/Zigbee/Wi-Fi/Automation — исполнители команд, зарегистрированные
  в Domain. Клиент не знает, кто именно исполнит команду.
- Automation/System — сервисы. Они не вызывают Web/Display/Zigbee.
- Zigbee — единственный адаптер: ZCL ↔ canonical.
- Никакой второй модели, DTO, JSON-схемы, `Actions`-словаря или
  `WEB_CMD_*`-словаря в consumers.

## 3. Правила зависимостей (поправка к V3_LAYERS)

Текущий `V3_LAYERS.md` говорит «сервисы не зависят друг от друга». Это
остаётся. Клиенты Web/Display вообще не должны знать config/Device: они знают
только Domain и общий набор команд.

Предлагаемая формулировка:

- `Web/Display → Domain + ha-model`: единственный путь.
- `Web/Display → Domain::post(COMMAND_*)` — все мутации.
- `Web/Display → Domain::entity_*` — только чтение/snapshot.
- `config/Device → Domain`: исполнители команд и обычные сервисные операции.
- `services → services`: запрещено.
- `adapter → Domain + ha-model`: разрешено.
- `Domain → Zigbee/Web/Display`: запрещено.
- `ha-web` не знает Domain/config/Device; он знает только framing.
- `ha-web-service` знает Domain + framing; он не знает config/Device.
- `ha-config`/`ha-device` регистрируют команды и выполняют их в своих задачах.

Эту поправку нужно внести в `V3_LAYERS.md` до удаления `ha-web-actions`.

## 4. Пакеты работ

Приоритеты:

- **P0** — поведение и главный архитектурный долг.
- **P1** — границы, runtime, ABI.
- **P2** — данные, тесты, скорость.
- **P3** — модульность и размер.

### A. Единый протокол

#### A1. Общая командная шина Domain

> Статус: **implemented for Domain/Web/Display**.
> ID 7 и 9–13, `SystemCommand`, `post_system`, config/Device executors,
> Web `VER=4` и единый `COMMAND_*` для Display сделаны.
> `ha-web-actions`/`Actions`/`WEB_CMD_*` удалены. Осталась только генерация
> JS-констант (A2/F8).

**Проблема.** Сейчас два адаптера подряд:

1. `ha-web-actions` переводит Web Action в Domain/config/Device.
2. Web использует отдельные `WEB_CMD_*` ID, а Display/Automation — системные
   `COMMAND_*`. Это второй командный словарь.

Дополнительно V3 уже разошёлся с V2 по ID: в V2 `HA_CMD_ENTITY_RENAME = 7`,
а в V3 `7 = COMMAND_AUTOMATION_ENABLE`. Это надо исправить в рамках A1.

**Решение.** Все клиенты посылают в Domain один набор команд. Клиент не
знает, кто исполнит команду: Zigbee, Wi-Fi, config, Device или Automation.

Канонические ID:

| ID | Команда | Args | Исполнитель |
|---:|---|---|---|
| 3 | `COMMAND_DISCOVERY` | `u8 seconds` | Zigbee |
| 4 | `COMMAND_WIFI_SCAN` | — | Wi-Fi |
| 5 | `COMMAND_WIFI_CONNECT` | canonical Wi-Fi args | Wi-Fi |
| 6 | `COMMAND_PROPERTY` | `ha_property_command_t` (32) | Zigbee |
| 7 | `COMMAND_ENTITY_RENAME` | `ha_entity_rename_t` (40) | Device |
| 8 | `COMMAND_SETTINGS` | `u8 brightness` | config |
| 9 | `COMMAND_AUTOMATION_ENABLE` | `u64 id + u8 enabled` | Automation |
| 10 | `COMMAND_ENTITY_PUT` | `u32 entity + key + record` | config |
| 11 | `COMMAND_ENTITY_REMOVE` | `u32 entity + key` | config |
| 12 | `COMMAND_DEVICE_RENAME` | `u64 device + name[32]` | Device |
| 13 | `COMMAND_DEVICE_REMOVE` | `u64 device` | Device |

Правила:

- `COMMAND_ENTITY_PUT/REMOVE` принимают только config-типы: `AUTOMATION`,
  `GROUP`, `GROUP_ITEM`, `GROUP_AUTOMATION`, `LOCATION`, `SETTINGS`.
  `PROPERTY_STATE`, `ENTITY`, `LOGICAL_DEVICE`, `CAPABILITIES`, `WEATHER`,
  `WIFI_*` клиентам запрещены.
- `COMMAND_ENTITY_REMOVE` для `GROUP`/`AUTOMATION` использует существующий
  cascade в `ha-config`.
- `COMMAND_ENTITY_RENAME` — только `ENTITY`; `COMMAND_DEVICE_*` — только
  `LOGICAL_DEVICE`.
- Flash-запись выполняет не transport task, а задача config/Device:
  executor только копирует args и делает `try_send` в bounded-очередь.
- `Domain.post` возвращает только локальный accept/reject. Это не ACK и не
  ожидание применения; pending/future в Domain не появляются.
- `COMMAND_SENT` означает «команда принята исполнителем», а не «применена».
  Результат — `ENTITY_UPSERTED`/`ENTITY_REMOVED` или report/`ERROR`-факт.
  Клиент не ждёт ответа: он обновляется по факту.

Транспортная граница:

- `SNAPSHOT` и `SNAPSHOT_STATE` остаются transport control, не командами
  системы.
- Web `COMMAND` frame: `[cmd u8][args]`, где `cmd` — системный ID 3–13.
- `VER` Web-протокола поднимается до `4`: старые `WEB_CMD_*` больше не
  принимаются.

**Решение (пошагово, без big-bang).**

1. Добавить ID 9–13 в `ha-model`; восстановить `COMMAND_ENTITY_RENAME = 7`;
   перенести `COMMAND_AUTOMATION_ENABLE` с 7 на 9.
2. `ha-config::start` регистрирует `COMMAND_ENTITY_PUT/REMOVE` и выполняет их
   в своей задаче; `ha-device::start` регистрирует `COMMAND_ENTITY_RENAME`,
   `COMMAND_DEVICE_RENAME`, `COMMAND_DEVICE_REMOVE` и выполняет их в своей
   задаче.
3. `ha-web` оставить codec: `SNAPSHOT` control + `COMMAND` frame. Удалить
   `WEB_CMD_*` и `Actions`.
4. `ha-web-service` вызывает `DomainHandle::post(cmd, args, None, SOURCE_UI)`
   для всех системных команд. Никаких `Actions`/config/Device.
5. Перевести Web UI на системные ID и generic `ENTITY_PUT/REMOVE`.
6. Display/Automation выровнять по тем же константам (`AUTOMATION_ENABLE`
   теперь 9).
7. Удалить `ha-web-actions`; обновить Cargo, `ha-app`, `V3_LAYERS`.

**Файлы.**

- `crates/ha-model/src/canonical/ids.rs` — ID 7, 9–13.
- `crates/ha-config/src/lib.rs` — команды 10/11 + task queue.
- `crates/ha-device/src/lib.rs` — команды 7/12/13 + task queue.
- `crates/ha-web/src/lib.rs` — codec, transport controls, `VER=4`.
- `crates/ha-web-service/src/lib.rs` — `domain.post` для всех команд.
- `crates/ha-web-actions/` — удалить.
- `web-ui/src/proto.js` — системные ID.
- `crates/ha-app/src/main.rs` — убрать `WebActions`, запустить
  `ha_device::start`.
- `docs/architecture/V3_LAYERS.md` — клиенты знают только Domain.

**Приёмка.**

- После шага 2: build/flash, P4 smoke toggle/discovery.
- После шага 5: P4 smoke CRUD/rename/remove.
- `ha_web::Actions` и `ha-web-actions` больше не существуют.
- Web/Display/Automation используют один набор `COMMAND_*`.
- `ha-web-service` зависит только от Domain + framing.
- `cargo test --workspace`, clippy, P4 smoke.

**Риск.** Меняются ID команд и Web `VER`; старый браузер несовместим.
Это осознанный protocol bump, потому что UI встраивается в прошивку.
Flash-запись уходит в задачи config/Device, иначе вернётся старый crash
httpd-задачи.

#### A2. Один словарь для browser и Rust

> Статус: **won't fix**. Протокол меняется редко; JS обновляется вручную
> при изменении ABI. Генератор не вводим.

**Проблема.** `web-ui/src/proto.js` и `web-ui/src/model.js` вручную
повторяют ID, размеры и layout из `ha-model`. Это уже не адаптер, но это
второй источник истины.

**Решение.**

1. Оставить wire-формат canonical verbatim.
2. Генерировать `web-ui/src/canonical.js` из `ha-model`:
   - `ENTITY_*`;
   - `COMMAND_*` (системные ID) + transport controls `SNAPSHOT*`;
   - `SIZES`;
   - `PROPERTY_*`, `ACTION_*`, `EVENT_*`, `VALUE_KIND_*`.
3. `proto.js` и `model.js` импортируют сгенерированные константы.
4. `semantics.js` остаётся только UI-подписями и виджетами; он не задаёт
   wire-семантику.
5. Добавить тест: Rust печатает JSON, JS-константы сравниваются с ним.

**Приёмка.** Изменение `ha-model` либо обновляет JS автоматически, либо
ломает тест. Молчаливого расхождения нет.

#### A3. Boolean в Web-командах

> Статус: **done** (2026-12-05). `VALUE_KIND.BOOL` добавлен в
> `parse_property_command`; тест на true/false есть.

**Проблема.** `ha-web::parse_property_command` не принимает
`VALUE_KIND.BOOL`, хотя `CanonicalCommand::decode` его поддерживает.

**Решение.** Добавить `1 => Value::bool(bits != 0)` и тест на
`COMMAND_VALUE.SCALAR` + `VALUE_KIND.BOOL`.

**Приёмка.** Web-парсер и `CanonicalCommand::decode` принимают один и тот же
набор `ValueType`.

### B. Границы Domain и storage

#### B1. Domain storage — не собственность Zigbee

**Проблема.** `DomainStorageProvider` и C-функции раздела `domain` лежат в
`ha-zigbee-service` и `native_net`. Domain — ядро; Zigbee — адаптер.

**Решение.**

1. Вынести `DomainStorageProvider` в `ha-platform` или отдельный
   `native_storage`.
2. Вынести `ha_domain_*` C-функции из `native_net/ha_store.c` в
   platform/storage-компонент.
3. В `ha-zigbee-service/store.rs` оставить только `mstore`-реестр устройств.
4. `ha-app` создаёт Domain storage через platform, а не через Zigbee.

**Приёмка.** `ha-app` не импортирует storage из Zigbee. Отключение Zigbee не
ломает Domain persistence. Host-тест storage не требует Zigbee-крейта.

#### B2. Dispatcher не держит Domain-lock во время рассылки

**Проблема.** `DomainHandle::dispatch_once` держит `Mutex<Domain>` и внутри
делает `try_send` всем подписчикам. `V3_LAYERS.md` §4.2 это запрещает.

**Решение.**

1. Под lock скопировать пачку фактов и клоны `SyncSender`.
2. Отпустить lock.
3. Сделать `try_send`/wake вне lock.
4. Сохранить семантику: `try_send` — локальная потеря, `drop` считается.

**Приёмка.** Producer не ждёт рассылку. `p4-lock-metrics` показывает
снижение hold time. Тест: медленный подписчик не блокирует `entity_put`.

#### B3. Payload ring — fixed slots, как в V2

**Проблема.** `Ring<Box<[u8]>>` аллоцирует каждый payload. V2 держал
фиксированные `8 × 64 B`.

**Решение.** `Ring<PayloadSlot>` с `[u8; 64]` и длиной; `payload_get`
копирует из слота. Ёмкость и размер — из manifest.

**Приёмка.** Нет heap-аллокации на `payload_put`. Тест на 8 слотов и
переполнение.

#### B4. Решить контракт `Domain → ha-model`

**Проблема.** `V3_LAYERS.md` говорит, что Domain не включает `ha-model`, а
`ha-domain` зависит от него через `Value`/`ValueType`.

**Решение — один из двух, выбрать явно:**

- **Вариант 1 (рекомендуется):** перенести generic `Value`/`ValueType` в
  `ha-domain`, а `ha-model` реэкспортирует. Domain не зависит от record types.
- **Вариант 2:** разрешить Domain зависеть от value-vocabulary и обновить
  `V3_LAYERS.md`.

**Приёмка.** Документ и `Cargo.toml` говорят одно и то же.

### C. Runtime и порядок

#### C1. Automation не должна получать boot-факты

**Проблема.** Zigbee публикует восстановленные state-факты до dispatcher.
Dispatcher стартует позже, но до Automation. Automation получает старые
факты и может сработать на первом значении.

**Решение — выбрать:**

- **V2-порядок:** dispatcher → Zigbee → Automation. Display/System делают
  initial read, поэтому не теряют state.
- **Или:** перед подпиской Automation перевести cursor на текущую голову
  Journal.

**Приёмка.** Boot не публикует `COMMAND_PROPERTY` от Automation, если правило
не должно срабатывать на старое состояние. Тест на boot-facts.

#### C2. Ошибки старта сервисов

**Проблема.** `main` логирует ошибки `start`, но продолжает работу. V2
останавливался.

**Решение.** Вернуть `Result` из `start`-функций; выбрать явную политику:

- fatal для Domain/Zigbee/Wi-Fi;
- degraded для необязательных клиентов (Display/Web).

**Приёмка.** Нет полуживого состояния без видимой причины. Ошибка C6 не
выглядит как пустой Web.

#### C3. Display: подписка до initial read

**Проблема.** `initial_read` и `rebuild` идут до `subscribe_channel`. Факт
Wi-Fi/weather в этом окне теряется.

**Решение.** Сначала подписаться, затем прочитать Domain и построить экран.

**Приёмка.** Обновление Wi-Fi/weather сразу после старта не теряется.

### D. ABI и Device

#### D1. Device service не должен разбирать records вручную

**Проблема.** `decode_device` и чтение owner Entity дублируют offsets
`ha-model`; `LogicalDeviceRecord` не имеет `decode`.

**Решение.**

1. Добавить `LogicalDeviceRecord::decode` с проверкой длины и reserved.
2. Использовать его в `ha-device`.
3. Использовать `EntityRecord::decode` вместо `current[..8]`.
4. Убрать ручные offsets из `ha-device`.

**Приёмка.** Один decode на форму; повреждённая запись отвергается.

#### D2. Capacity vs `ENTITY_SNAPSHOT_MAX_BYTES`

**Проблема.** `AUTOMATION` уже 32 × 464 = 14 848 байт при лимите 16 КБ. Ещё
4 правила — и snapshot начнёт падать.

**Решение.** В `ha-schema` тест: для каждой таблицы
`capacity * (key_size + record_size) <= ENTITY_SNAPSHOT_MAX_BYTES`.

**Приёмка.** Увеличение capacity ломает тест, а не Web.

### E. Web data path

#### E1. `/model.bin` — lazy cache

**Проблема.** Blob собирается на каждый HTTP-запрос. Stage 6 decision обещал
lazy rebuild.

**Решение.** Кэш blob + инвалидация по фактам model-типов, которые Web уже
получает.

**Приёмка.** Один GET после изменения модели пересобирает; повторные GET
идут из кэша.

#### E2. Snapshot не должен молча терять таблицу

**Проблема.** `snapshot_records` при ошибке `entity_snapshot` делает
`continue`, клиент получает 200 и неполный snapshot.

**Решение.** Вернуть `Result`; отдавать 500 или явную ошибку, как
`build_model_blob`.

**Приёмка.** Ошибка snapshot видна клиенту и в логе, а не маскируется.

#### E3. Web hot path без лишних аллокаций

**Проблема.** `drain` делает `vec![0; record_len]`, `upsert` — новый `Vec`,
`broadcast_one` — frame.

**Решение.** Переиспользовать буфер в `web_client`; собирать payload в
bounded-буфере; frame отдавать в очередь без лишней копии.

**Приёмка.** Нет per-fact heap-аллокации в обычном upsert.

#### E4. Проверка версии Web-кадра

**Проблема.** `ws_handler` проверяет команду, но не `buf[0] == VER`.

**Решение.** Отвергать чужую версию до разбора команды.

### F. Модульность и тесты

#### F1. Разделить `ha-device`

**Проблема.** Один файл на lifecycle (`register/bind/rename`) и removal
(`prepare/invoke/remove_canonical`).

**Решение.** `lifecycle.rs` и `removal.rs`; поведение не меняется.

#### F2. `z2m-rs` — feature-gate каталога

**Проблема.** ~100 тыс. generated-строк компилируются одним крейтом.

**Решение.** Feature-gate по семействам устройств или генерировать только
используемый каталог. Не срочно, но ускорит сборку и уменьшит образ.

## 4.1. Карта пунктов аудита

| ID | Пункт аудита | Работа |
|---|---|---|
| F1 | Web теряет boolean-команды | A3 |
| F2 | Automation получает boot-факты | C1 |
| F3 | Domain storage принадлежит Zigbee | B1 |
| F4 | Dispatcher держит Domain-lock | B2 |
| F5 | `ha-app` игнорирует ошибки старта | C2 |
| F6 | `ha-device` разбирает records вручную | D1 |
| F7 | Display подписывается после initial read | C3 |
| F8 | Схема Web продублирована в Rust/JS | A2 |
| F9 | `ha-web-actions` вне workspace и без тестов | A1 |
| F10 | `/model.bin` без кэша | E1 |
| F11 | Payload ring аллоцирует каждый payload | B3 |
| F12 | Snapshot молча пропускает таблицу | E2 |
| F13 | Нет проверки capacity vs snapshot max | D2 |
| F14 | `ha-domain` зависит от `ha-model` | B4 |
| F15 | `ha-device` — один файл на два job | F1 |
| F16 | `z2m-rs` — монолит generated-кода | F2 |
| F17 | Web hot path аллоцирует на каждый факт | E3 |
| F18 | `ws_handler` не проверяет версию | E4 |

## 5. Порядок работ

| Шаг | Работа | Зависит от | Статус | Результат |
|---|---|---|---|---|
| 1 | A1 + A2 + A3 | — | done (A2 won't fix) | Удалён `ha-web-actions`; один canonical язык |
| 2 | B1 | — | done | Domain storage в platform |
| 3 | B2 | — | done | Dispatcher без Domain-lock |
| 4 | C1 | — | done | Нет boot-срабатываний Automation |
| 5 | D1 | — | done | Device читает records через `ha-model` |
| 6 | C2 + C3 | — | done | Явные ошибки старта и корректный Display |
| 7 | E2 + D2 | — | done | Snapshot не теряет данные |
| 8 | E1 | A1 | done | Кэш `/model.bin` |
| 9 | B3 + B4 | B1 | done | Fixed payload, единый контракт Domain |
| 10 | E3 + E4 | A1 | E4 done; E3 partial | Web hot path и версия кадра |
| 11 | F1 + F2 | — | done (F15 fixed; F16 won\x27t fix) | Модульность и сборка |

Правило: один шаг — один маленький коммит. После каждого шага:

```powershell
cargo test --workspace
cargo clippy --workspace --all-targets -- -D warnings
powershell tools/check-domain-api.ps1
.\tools\build-ha-app.ps1
```

P4 smoke — после шагов, которые меняют Web/Display/Zigbee/runtime.

## 6. Definition of Done

- В consumer-пути нет адаптеров: только canonical `ha-model`.
- `ha-web-actions` и `ha_web::Actions` удалены.
- Web, Display, Automation используют один набор `COMMAND_*`/Domain API.
- Web/Display не вызывают config/Device напрямую.
- Команда не создаёт pending/ожидание; результат — факт в Journal.
- Domain — единственный canonical state в рантайме.
- Zigbee — единственный адаптер ZCL ↔ canonical.
- Domain storage не зависит от Zigbee.
- Dispatcher не держит Domain-lock во время рассылки.
- Boot не вызывает скрытых Automation-команд.
- Повреждённые/неполные records не принимаются как валидные.
- Snapshot либо полный, либо явная ошибка.
- Все host-тесты, clippy, `check-domain-api` и P4 smoke зелёные.

## 7. Non-goals

- Не менять canonical ABI и V2-поведение без отдельного решения.
- Не добавлять новый слой, DTO, JSON-протокол или event sourcing.
- Не переносить бизнес-логику в Web/Display.
- Не делать Zigbee «как в V2» механически; Zigbee остаётся V2+Z2M.
- Не добавлять миграцию данных в рамках этой чистки.

## 8. Открытые решения

1. **C1:** вернуть V2-порядок dispatcher → Zigbee → Automation или
   перевести cursor Automation на голову Journal?
2. **B4:** перенести `Value/ValueType` в Domain или разрешить зависимость
   Domain → value-vocabulary?
3. **A1:** подтвердить ID команд и protocol bump `VER=4`. Рекомендация —
   таблица выше: `ENTITY_RENAME=7` как в V2, `AUTOMATION_ENABLE=9`,
   CRUD/Device — 10–13.
4. **A1:** нужен ли `COMMAND_SENT` target для CRUD (entity/key в audit-факте)
   или достаточно `args`? Это влияет только на диагностику.
5. **A2:** закрыт как won't fix; JS-константы поддерживаются вручную.
