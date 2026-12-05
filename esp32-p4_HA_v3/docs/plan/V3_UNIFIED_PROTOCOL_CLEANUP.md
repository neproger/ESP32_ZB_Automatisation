# V3 — единый протокол и архитектурная чистка

> Статус: **план; код ещё не меняется**.
> Основание: аудит V3 от 2026-12-04 и решение оператора: система должна
> работать на одном языке, без адаптеров между потребителями и Domain.
> Полный перечень проблем: [V3_ARCHITECTURE_FINDINGS.md](../audits/V3_ARCHITECTURE_FINDINGS.md).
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

В V2 такого слоя не было. `web_commands.c` напрямую вызывал:

- `domain_post(HA_CMD_PROPERTY)`;
- `domain_entity_put` / `domain_entity_remove`;
- `device_rename` / `device_remove`.

То есть Web был клиентом Domain/Device, а не отдельной семантической
прослойкой.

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

- `ha-model` — единственный словарь.
- Domain — единственный writer canonical state.
- Web/Display — клиенты. Они могут читать Domain и вызывать общие
  Domain/Device/config операции.
- Automation/System — сервисы. Они не вызывают Web/Display/Zigbee.
- Zigbee — единственный адаптер: ZCL ↔ canonical.
- Никакой второй модели, DTO, JSON-схемы или `Actions`-словаря в consumers.

## 3. Правила зависимостей (поправка к V3_LAYERS)

Текущий `V3_LAYERS.md` говорит «сервисы не зависят друг от друга». Это
остаётся. Но клиенты Web/Display — не сервисы в этом смысле: им разрешено
вызывать Domain, Device и config, как в V2 `web_commands.c`.

Предлагаемая формулировка:

- `Web/Display → Domain + ha-model`: обязательно.
- `Web → Device/config`: разрешено, потому что Web — клиент, а не сервис.
- `services → services`: запрещено.
- `adapter → Domain + ha-model`: разрешено.
- `Domain → Zigbee/Web/Display`: запрещено.
- `ha-web` не знает config/Device/Domain; он знает только framing.
- `ha-web-service` знает Domain/Device/config; он не содержит бизнес-логики,
  только transport dispatch.

Эту поправку нужно внести в `V3_LAYERS.md` до удаления `ha-web-actions`.

## 4. Пакеты работ

Приоритеты:

- **P0** — поведение и главный архитектурный долг.
- **P1** — границы, runtime, ABI.
- **P2** — данные, тесты, скорость.
- **P3** — модульность и размер.

### A. Единый протокол

#### A1. Убрать `ha-web-actions` и `ha_web::Actions`

**Проблема.** `ha-web-actions` переводит Web Action в Domain/config/Device.
Это второй смысловой язык. `ha_web::Actions` заставляет транспорт знать о
callback-интерфейсе потребителя.

**Решение (пошагово, без big-bang).**

1. В `ha-web-service` добавить `commands.rs` — прямой dispatcher по образцу
   V2 `web_commands.c`, рядом со старым `Actions`-путём.
2. Перевести первые команды на прямой путь: `PROPERTY_COMMAND`,
   `DISCOVERY`. P4 smoke: toggle и открытие сети.
3. Перевести CRUD/rename/remove: `GROUP_PUT/REMOVE`,
   `GROUP_ITEM_PUT/REMOVE`, `GROUP_AUTOMATION_PUT/REMOVE`,
   `AUTOMATION_PUT/REMOVE`, `LOCATION_PUT`, `ENTITY_RENAME`,
   `DEVICE_RENAME`, `LOGICAL_DEVICE_REMOVE`. P4 smoke после каждой группы.
4. Удалить `Actions`/`ActionRequest` и `crates/ha-web-actions`.
5. `ha-web` оставить чистым codec: header, frame, `parse_property_command`,
   `parse_key_record`, `parse_rename`.
6. Dispatcher вызывает:
   - `DomainHandle::post(COMMAND_PROPERTY, canonical_args, …)`;
   - `DomainHandle::entity_put/remove` или `ha-config` для CRUD;
   - `ha-device::rename` / `ha-device::remove`.
7. `ha-web-service` валидирует длину canonical form и вызывает систему
   напрямую. Никаких `ActionRequest`/`Actions`.

**Файлы.**

- `crates/ha-web/src/lib.rs` — удалить `Actions`, оставить codec.
- `crates/ha-web-service/src/lib.rs` — заменить `actions()` на прямой вызов.
- `crates/ha-web-service/src/commands.rs` — новый transport dispatcher.
- `crates/ha-web-actions/` — удалить.
- `crates/ha-app/Cargo.toml` — убрать зависимость.
- `Cargo.toml` — убрать `ha-web-actions` из `exclude`.
- `docs/architecture/V3_LAYERS.md` — обновить владение и зависимости.

**Приёмка.**

- После подшагов 2 и 3: build/flash, P4 smoke соответствующей группы команд.
- `ha_web::Actions` больше не существует.
- `ha-web-actions` больше не существует.
- `ha-web-service` вызывает Domain/Device/config напрямую.
- Browser-команда и Display-команда используют один `CanonicalCommand`.
- `cargo test --workspace`, clippy, P4 smoke: Web CRUD/rename/toggle.

**Риск.** `ha-web-service` станет зависеть от config/Device. Это допустимо
для клиента и соответствует V2. Важно не переносить туда бизнес-логику:
dispatcher только разбирает canonical args и вызывает существующую операцию.

#### A2. Один словарь для browser и Rust

**Проблема.** `web-ui/src/proto.js` и `web-ui/src/model.js` вручную
повторяют ID, размеры и layout из `ha-model`. Это уже не адаптер, но это
второй источник истины.

**Решение.**

1. Оставить wire-формат canonical verbatim.
2. Генерировать `web-ui/src/canonical.js` из `ha-model`:
   - `ENTITY_*`;
   - `CMD_*`;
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
| 1 | A1 + A2 + A3 | — | todo | Удалён `ha-web-actions`; один canonical язык |
| 2 | B1 | — | todo | Domain storage в platform |
| 3 | B2 | — | todo | Dispatcher без Domain-lock |
| 4 | C1 | — | todo | Нет boot-срабатываний Automation |
| 5 | D1 | — | todo | Device читает records через `ha-model` |
| 6 | C2 + C3 | — | todo | Явные ошибки старта и корректный Display |
| 7 | E2 + D2 | — | todo | Snapshot не теряет данные |
| 8 | E1 | A1 | todo | Кэш `/model.bin` |
| 9 | B3 + B4 | B1 | todo | Fixed payload, единый контракт Domain |
| 10 | E3 + E4 | A1 | todo | Web hot path и версия кадра |
| 11 | F1 + F2 | — | todo | Модульность и сборка |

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
- Web, Display, Automation используют один `CanonicalCommand`/Domain API.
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
3. **A1:** Web вызывает `ha-config`/`ha-device` напрямую, или CRUD тоже
   становится Domain-командой? Рекомендация — напрямую, как V2
   `web_commands.c`.
4. **A2:** генерация JS-констант на build-шаге Rust или отдельный
   `npm`-скрипт из JSON?
