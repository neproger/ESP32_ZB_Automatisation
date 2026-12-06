# V3 — реестр архитектурных проблем

> Статус: **15 fixed, F8/F16 won't fix, F17 partial (2026-12-06)**.
> Аудит 2026-12-04; реестр обновляется по мере закрытия пунктов.
> Это перечень проблем, а не план рефакторинга.
> План исправлений и порядок шагов:
> [V3_UNIFIED_PROTOCOL_CLEANUP.md](../plan/V3_UNIFIED_PROTOCOL_CLEANUP.md).
> Единый протокол и удаление consumer-адаптера ведутся отдельно, в пакете A
> этого плана.

## 1. Сводка

Всего 18 пунктов: **2 Must fix, 12 Should fix, 4 Nice to have**.
Сейчас: **15 fixed, 2 won't fix, 1 partial**.

| ID | Приоритет | Тип | Модуль | Кратко | Работа | Статус |
|---|---|---|---|---|---|---|
| F1 | Must fix | parity | `ha-web` | Web теряет boolean-команды | A3 | fixed |
| F2 | Must fix | parity | `ha-app`/`ha-automation` | Automation может сработать на boot-фактах | C1 | fixed |
| F3 | Should fix | architecture | `ha-platform`/`native_storage` | Domain storage принадлежит Zigbee | B1 | fixed |
| F4 | Should fix | architecture/perf | `ha-domain` | Dispatcher держит Domain-lock во время рассылки | B2 | fixed |
| F5 | Should fix | reliability | `ha-app` | Ошибки старта сервисов игнорируются | C2 | fixed |
| F6 | Should fix | ABI/modularity | `ha-device`/`ha-model` | Device вручную разбирает canonical records | D1 | fixed |
| F7 | Should fix | correctness | `ha-display` | Подписка идёт после initial read | C3 | fixed |
| F8 | Should fix | ABI/test | `ha-web`/`web-ui` | Схема продублирована в Rust и JS | A2 | won't fix |
| F9 | Should fix | architecture/test | `ha-web-actions`/`ha-web` | Нет общей командной шины; Web-адаптер и отдельный `WEB_CMD` | A1 | fixed |
| F10 | Should fix | perf/doc | `ha-web-service` | `/model.bin` пересобирается на каждый запрос | E1 | fixed |
| F11 | Should fix | memory/parity | `ha-domain` | Payload ring аллоцирует каждый payload | B3 | fixed |
| F12 | Should fix | correctness | `ha-web-service` | Snapshot молча пропускает таблицу | E2 | fixed |
| F13 | Should fix | test/guard | `ha-schema`/`ha-domain` | Нет проверки capacity vs лимит snapshot | D2 | fixed |
| F14 | Should fix | contract/docs | `ha-domain` | Документ и Cargo расходятся по `ha-model` | B4 | fixed |
| F15 | Nice to have | modularity | `ha-device` | Один файл на lifecycle и removal | F1 | fixed |
| F16 | Nice to have | build/lean | `z2m-rs` | Монолит generated-кода | F2 | won't fix |
| F17 | Nice to have | perf | `ha-web-service` | Аллокации на каждый факт в Web | E3 | partial |
| F18 | Nice to have | robustness | `ha-web-service` | Нет проверки версии Web-кадра | E4 | fixed |

## 2. Must fix

### F1. Web теряет boolean-команды

- **Статус:** fixed; bool добавлен в `parse_property_command`, тест есть.
- **Где:** `crates/ha-web/src/lib.rs:181-189`.
- **Что не так:** `parse_property_command` принимает `i32/u32/f32/enum`, но не
  `VALUE_KIND.BOOL`; `CanonicalCommand::decode` в
  `crates/ha-model/src/canonical/command.rs:55-56` bool принимает.
- **Сценарий:** клиент отправляет `COMMAND_VALUE.SCALAR` +
  `VALUE_KIND.BOOL`; Web молча отбрасывает команду, устройство не получает
  intent.
- **Почему важно:** это canonical ABI, а не UI-деталь. V2-совместимый клиент
  или будущий виджет с bool-командой не работает.
- **Исправление:** добавить `1 => Value::bool(bits != 0)` и тест. Шаг A3.

### F2. Automation может сработать на boot-фактах

- **Где:** `crates/ha-app/src/main.rs:57-91`,
  `crates/ha-domain/src/domain.rs:53-54`,
  `crates/ha-automation/src/task.rs:108-122`,
  `crates/ha-automation/src/lib.rs:489`.
- **Что не так:** Zigbee стартует и публикует восстановленные state-факты до
  dispatcher. Dispatcher стартует позже, но до Automation. Cursor Journal
  начинается с `1`, поэтому Automation получает boot-факты. Для
  `EDGE_RISING` первый факт считается изменением (`!known`).
- **Сценарий:** перезагрузка; правило со state-триггером срабатывает на
  восстановленном значении и включает свет/розетку. В V2 dispatcher стартует
  раньше Zigbee, поэтому такого обычно нет.
- **Почему важно:** плавающее поведение «само включилось после reboot».
- **Исправление:** вернуть V2-порядок `dispatcher → Zigbee → Automation` или
  перед подпиской Automation перевести cursor на голову Journal. Шаг C1.

## 3. Should fix

### F3. Domain storage принадлежит Zigbee

- **Статус:** fixed; provider в `ha-platform`, C-доступ в `native_storage`,
  Zigbee store — только `mstore`.
- **Где:** `crates/ha-platform/src/domain_store.rs`,
  `crates/ha-app/native_storage/ha_store.c`,
  `crates/ha-zigbee-service/src/store.rs`.
- **Что не так:** `DomainStorageProvider` и C-функции раздела `domain` лежали
  в Zigbee-сервисе и `native_net`.
- **Сценарий:** отключение Zigbee или замена Wi-Fi-компонента ломает
  Domain persistence; host-тест storage невозможен без Zigbee-крейта.
- **Почему важно:** нарушена граница «Domain не знает adapter».
- **Исправление:** вынести provider и C-обёртки в `ha-platform` или
  `native_storage`; в Zigbee оставить только `mstore`. Шаг B1.

### F4. Dispatcher держит Domain-lock во время рассылки

- **Где:** `crates/ha-domain/src/handle.rs:170-171`,
  `crates/ha-domain/src/dispatch.rs:57-89`.
- **Что не так:** `DomainHandle::dispatch_once` держит `Mutex<Domain>` и
  внутри делает `try_send` всем подписчикам.
- **Сценарий:** burst отчётов; producer ждёт, пока dispatcher разошлёт все
  накопленные факты. `V3_LAYERS.md` §4.2 запрещает держать Domain-lock.
- **Почему важно:** задержки отчётов и Web-команд под нагрузкой.
- **Исправление:** под lock копировать пачку фактов и `SyncSender`, отпускать
  guard, отправлять вне lock. Шаг B2.

### F5. Ошибки старта сервисов игнорируются

- **Где:** `crates/ha-app/src/main.rs:54-91`.
- **Что не так:** ошибки config/Zigbee/Wi-Fi/Display/System/Automation только
  логируются; V2 `start_step` останавливал boot.
- **Сценарий:** отказ C6/UART; Web и Display работают, Zigbee-устройств нет;
  система выглядит полуживой без явного статуса.
- **Почему важно:** отказ оборудования маскируется под «пустой интерфейс».
- **Исправление:** вернуть `Result` из `start`, выбрать fatal/degraded
  политику. Шаг C2.

### F6. Device вручную разбирает canonical records

- **Где:** `crates/ha-device/src/lib.rs:208-219,276,302,327`;
  `crates/ha-model/src/canonical/records.rs:124`.
- **Что не так:** `decode_device` и чтение owner Entity дублируют offsets;
  у `LogicalDeviceRecord` нет `decode`.
- **Сценарий:** изменение ABI нужно править в двух местах; повреждённая
  запись с мусором в reserved принимается как валидная.
- **Почему важно:** один источник истины для ABI.
- **Исправление:** добавить `LogicalDeviceRecord::decode`, использовать
  `EntityRecord::decode`. Шаг D1.

### F7. Display подписывается после initial read

- **Где:** `crates/ha-display/src/state.rs:32-35`.
- **Что не так:** `initial_read` и `rebuild` идут до `subscribe_channel`.
- **Сценарий:** Wi-Fi/weather факт приходит между чтением и подпиской;
  Display показывает старое значение до следующего изменения.
- **Почему важно:** stale-баг на boot, который трудно воспроизвести.
- **Исправление:** сначала подписка, затем initial read. Шаг C3.

### F8. Схема Web продублирована в Rust и JS

- **Статус:** won't fix; протокол меняется редко, JS обновляется вручную.
- **Где:** `crates/ha-web/src/lib.rs:51-124`,
  `web-ui/src/proto.js:20-72`,
  `web-ui/src/model.js:129-133`.
- **Что не так:** ID, размеры и layout заданы дважды; JS ничем не проверяется.
- **Сценарий:** меняем record layout; Rust-тесты зелёные, браузер молча
  читает не то.
- **Почему важно:** ABI-дрейф ловится только глазами.
- **Исправление:** не генерируем; протокол меняется редко, JS обновляется
  вручную при изменении ABI. Шаг A2 закрыт как won't fix.

### F9. `ha-web-actions` — лишний consumer-адаптер

- **Статус:** fixed; crate/`Actions`/`WEB_CMD_*` удалены, Web/Display постят
  общие `SystemCommand`/`COMMAND_*`.
- **Где:** `crates/ha-web-actions/`, `crates/ha-web/src/lib.rs` (`Actions`),
  `crates/ha-app/src/main.rs`.
- **Что не так:** Web Action переводится в Domain/config/Device через
  отдельный адаптер, а Web использует отдельные `WEB_CMD_*` ID вместо
  системных `COMMAND_*`. В V2 `web_commands.c` вызывал Domain/Device
  напрямую; V3 должен сделать CRUD/rename общими командами Domain.
  Дополнительно ID 7 в V3 (`AUTOMATION_ENABLE`) не совпадает с V2
  (`ENTITY_RENAME`).
- **Сценарий:** любое изменение Web-команды требует правок в адаптере;
  маппинг не входит в workspace-тесты, а ID команд расходятся с V2.
- **Почему важно:** нарушает принцип «один язык системы»; Web, Display и
  будущий MQTT не могут переиспользовать один набор команд.
- **Исправление:** общая командная шина Domain: `ENTITY_RENAME=7` как в V2,
  `AUTOMATION_ENABLE=9`, `ENTITY_PUT/REMOVE=10/11`,
  `DEVICE_RENAME/REMOVE=12/13`; Web/Display/MQTT постят одни ID; удалить
  `ha-web-actions` и `ha_web::Actions`. Шаг A1.
  Детали и карта дублей — [V3_COMMAND_PROTOCOL.md](../plan/V3_COMMAND_PROTOCOL.md).

### F10. `/model.bin` пересобирается на каждый запрос

- **Где:** `crates/ha-web-service/src/lib.rs:418-430`.
- **Что не так:** handler каждый раз делает snapshot model-таблиц и собирает
  blob; Stage 6 decision обещал lazy rebuild.
- **Сценарий:** несколько клиентов/reload — повторные аллокации и чтения
  Domain.
- **Почему важно:** лишняя работа и heap-churn на ESP.
- **Исправление:** кэш blob + инвалидация по model-фактам. Шаг E1.

### F11. Payload ring аллоцирует каждый payload

- **Где:** `crates/ha-domain/src/domain.rs:19`,
  `crates/ha-domain/src/journal.rs:18`.
- **Что не так:** `Ring<Box<[u8]>>` вместо V2 fixed `8 × 64 B`.
- **Сценарий:** частые events/weather → heap-аллокации и фрагментация.
- **Почему важно:** V2 специально держал fixed slots.
- **Исправление:** `Ring<PayloadSlot>` с `[u8; 64]` и длиной. Шаг B3.

### F12. Snapshot молча пропускает таблицу

- **Где:** `crates/ha-web-service/src/snapshot.rs:14-15`.
- **Что не так:** при ошибке `entity_snapshot` делается `continue`;
  клиент получает `200` и неполный snapshot. `build_model_blob` в той же
  ситуации отдаёт `500`.
- **Сценарий:** OOM/переполнение одной таблицы → Web показывает неполную
  картину как норму.
- **Почему важно:** скрытая потеря данных на клиенте.
- **Исправление:** вернуть `Result` и отдавать явную ошибку. Шаг E2.

### F13. Нет проверки capacity vs лимит snapshot

- **Где:** `crates/ha-domain/src/entity.rs:29,248`,
  `crates/ha-schema/src/lib.rs:13-23`.
- **Что не так:** `ENTITY_SNAPSHOT_MAX_BYTES = 16 КБ`; `AUTOMATION` уже
  32 × 464 = 14 848 байт.
- **Сценарий:** поднимаем capacity до 36 — snapshot падает, Web (F12)
  молча пропускает таблицу.
- **Почему важно:** «безобидное» увеличение ёмкости ломает Web/Display.
- **Исправление:** тест в `ha-schema` на
  `capacity * (key_size + record_size) <= max`. Шаг D2.

### F14. Документ и Cargo расходятся по `ha-model`

- **Статус:** fixed; `V3_LAYERS` разрешает Domain использовать
  `Value/ValueType`, но не record types.
- **Где:** `crates/ha-domain/Cargo.toml:11`,
  `crates/ha-domain/src/fact.rs:3`,
  `docs/architecture/V3_LAYERS.md:130`.
- **Что не так:** `V3_LAYERS` говорит «Domain не включает ha-model», а
  Domain зависит от `Value/ValueType`.
- **Сценарий:** новый разработчик «исправляет» одно из двух и ломает
  другое.
- **Почему важно:** контракт слоёв должен быть однозначным.
- **Исправление:** перенести `Value/ValueType` в Domain или обновить
  контракт. Шаг B4.

## 4. Nice to have

### F15. `ha-device` — один файл на два job

- **Статус:** fixed; removal вынесен в `crates/ha-device/src/removal.rs`.
- **Где:** `crates/ha-device/src/lib.rs` и `removal.rs`.
- **Что не так:** lifecycle (`register/bind/rename`) и removal
  (`prepare/invoke/remove_canonical`) были смешаны.
- **Сценарий:** ошибка в removal-плане требовала чтения всего файла.
- **Исправление:** `lib.rs` (lifecycle/task) + `removal.rs`; поведение не
  менялось. Шаг F1.

### F16. `z2m-rs` — монолит generated-кода

- **Статус:** won't fix. Это build-only оптимизация; каталог единый, а
  feature-gate без изменения генератора не уменьшает текущий образ.
- **Где:** `crates/z2m-rs/src/generated` (~100 тыс. строк).
- **Что не так:** все профили компилируются одним крейтом.
- **Сценарий:** изменение каталога пересобирает всё.
- **Исправление:** отложено; при необходимости — отдельная задача генератора,
  не в рамках текущей чистки. Шаг F2.

### F17. Web hot path аллоцирует на каждый факт

- **Статус:** partial; record/payload буферы переиспользуются. Frame
  остаётся отдельным `Vec` в per-client очереди.
- **Где:** `crates/ha-web-service/src/lib.rs`.
- **Что не так:** `drain`/`upsert` аллоцировали на каждый факт.
- **Сценарий:** burst отчётов → heap-churn.
- **Исправление:** reusable record/payload buffers; frame-аллокация — часть
  bounded per-client queue. Шаг E3.

### F18. Нет проверки версии Web-кадра

- **Статус:** fixed; `ws_handler` отвергает `buf[0] != ha_web::VER`.
- **Где:** `crates/ha-web-service/src/lib.rs`.
- **Что не так:** проверяется команда, но не `buf[0] == VER`.
- **Сценарий:** кадр чужой версии принимается как текущий; диагностика
  старых клиентов хуже.
- **Исправление:** отвергать чужую версию до разбора. Шаг E4.

## 5. Как закрываем

- Один пункт — один маленький коммит.
- Перед fix — тест или P4 smoke-сценарий, который ловит проблему.
- После каждого шага: `cargo test --workspace`, clippy,
  `tools/check-domain-api.ps1`, при необходимости `build-ha-app.ps1`.
- F1 и F9 связаны с протоколом: F9 закрывается в пакете A
  ([V3_UNIFIED_PROTOCOL_CLEANUP.md](../plan/V3_UNIFIED_PROTOCOL_CLEANUP.md)),
  F1 — как отдельный быстрый fix.
- F3–F14 не меняют canonical ABI и внешнее поведение; их можно делать
  параллельно с протоколом, если не трогают те же файлы.

## 6. Что не входит

- Сам план удаления `ha-web-actions` и перехода на единый canonical-протокол
  описан отдельно; здесь только зафиксирована проблема F9.
- Новые фичи и оптимизации, которых не было в аудите.
- Миграция данных и изменение canonical layout.
