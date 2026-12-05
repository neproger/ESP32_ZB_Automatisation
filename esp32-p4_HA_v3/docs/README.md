# Документация HA V2 → Rust

Главная задача проекта: **портировать проверенную реализацию Home Assistant V2
на Rust**, сохраняя поведение и подключая слои к Domain.

> Статус: **портирование Stages 1–8 завершено**. Сейчас идёт
> пост-миграционная чистка: единый canonical-протокол, границы Domain/storage
> и очередь архитектурных фиксов.

## Активные документы

- [plan/V2_TO_RUST_PORTING_PRINCIPLES.md](plan/V2_TO_RUST_PORTING_PRINCIPLES.md)
  — главный принцип: V2 является эталоном, Rust — реализацией.
- [plan/V3_UNIFIED_PROTOCOL_CLEANUP.md](plan/V3_UNIFIED_PROTOCOL_CLEANUP.md)
  — текущий план: единый язык системы, удаление web-адаптера, порядок фиксов.
- [plan/V3_COMMAND_PROTOCOL.md](plan/V3_COMMAND_PROTOCOL.md) — аудит команд
  и событий, карта дублей и целевой единый протокол.
- [audits/V3_ARCHITECTURE_FINDINGS.md](audits/V3_ARCHITECTURE_FINDINGS.md) —
  реестр проблем пост-миграционного аудита (`F1–F18`, открыты).
- [architecture/V3_LAYERS.md](architecture/V3_LAYERS.md) — контракт слоёв,
  владения и runtime.
- [architecture/TARGET_ARCHITECTURE.md](architecture/TARGET_ARCHITECTURE.md) —
  canonical-модель и потоки данных.

При расхождении по слоям/runtime действует `V3_LAYERS.md`; по canonical-
контракту — `TARGET_ARCHITECTURE.md`; по проверенному поведению — V2.

Исключение: Zigbee — особая реализация на основе V2 и Zigbee2MQTT (Z2M);
её архитектура может отличаться от V2. Полезные Rust-улучшения сохраняются
только после технической оценки.

## Сборка, железо, Zigbee

- [build/BUILD.md](build/BUILD.md) — P4, host workspace, C3 Wi-Fi CP, ZHC.
- [build/BUILD_ENV.md](build/BUILD_ENV.md) — окружение сборки P4.
- [build/WIFI.md](build/WIFI.md) — AUTH_EXPIRE и TX power на C3 CP.
- [hardware/JC4880P443C_I_W.md](hardware/JC4880P443C_I_W.md) — плата
  GUITION JC4880P443C_I_W: распиновка, дисплей, тач, радио.
- [zigbee/Z2M_AUDIT.md](zigbee/Z2M_AUDIT.md) — аудит Z2M перед портом
  `z2m-rs`.
- [zigbee/ZGM_SDK_TRANSPORT.md](zigbee/ZGM_SDK_TRANSPORT.md) — SDK transport
  и модель Request Executor.
- `zigbee/reports/` — инвентаризации ZHC, генератор, color/lighting/property.

## Архив

Завершённые этапы, аудиты и hardware evidence:
[archive/README.md](archive/README.md).

## Внешний эталон

`esp32-p4_HA_v2/docs/` остаётся архитектурным и поведенческим эталоном V2.
Исходный код и тесты V2 не копируются в этот каталог и не заменяются
документацией Rust.
