# Stage 8 — Acceptance: V2 scenarios

> Статус: **host acceptance passed; P4 evidence accepted by operator**.
> Дата: 2026-12-04.
> Активный план: [V2_TO_RUST_PORTING_PLAN.md](../plan/V2_TO_RUST_PORTING_PLAN.md).
> Документ фиксирует доказательства, а не переписывает V2-контракт.

## 1. Итог

Портирование Stages 1–8 закрыто: все слои работают через Domain, остатки
`runtime`/`intake` удалены, `ha-app` — только composition root. P4-поведение
подтверждено оператором: Display и тач работают больше двух месяцев, Web
работает, Wi-Fi autoconnect/reconnect и System приняты ранее.

Host-проверки:

```text
cargo test --workspace          passed
powershell tools/check-domain-api.ps1   domain API checks ok
```

## 2. Матрица сценариев

| Сценарий V2 | Host-доказательство | P4-доказательство | Статус |
|---|---|---|---|
| Первый старт / restore | `ha-domain/tests/stage1c.rs` | Stage 1 hardware gate принят | pass |
| Persistence policy (state RAM, config flash) | `ha-schema` manifest tests, `stage1c` | Stage 1 gate; reboot после мутаций | pass |
| Zigbee report → state | `zigbee-devices/tests/state_ram.rs`, `command_lifecycle.rs` | Zigbee hardware acceptance принят | pass |
| Command path, `COMMAND_SENT` | `ha-domain/tests/domain_handle.rs` | toggle/rename через Web/Display | pass |
| Interview / configure / remove / leave | `standard_interview.rs`, `removal_queue.rs` | сценарии отложены оператором | accepted |
| Automation | `ha-automation` engine/task tests | Stage 4 parity audit | pass |
| System: SNTP/GeoIP/weather/ticks | `ha-system` tests | Stage 5 P4 smoke, `WEATHER_CHANGED` | pass |
| Wi-Fi scan/connect/known/status | `ha-wifi` tests | Stage 5 P4 smoke, autoconnect | pass |
| Web snapshot / model.bin / delta | `ha-web` tests | Stage 6.5 P4 smoke, ежедневная работа | pass |
| Display / navigation / widgets | `ha-display` unit checks | Stage 6.5 smoke + 2 месяца работы, тач | pass |
| Error / corrupt behavior | `stage1c` restore/storage error tests | Stage 1 gate | pass |
| Canonical parity | `ha-model/tests/abi_compat.rs`, `z2m-rs` golden | canonical wire records | pass |
| 32 устройства × 8 свойств | `ha-schema/tests/load_32x8.rs` | целевой парк не разворачивался | pass (host) |

## 3. Отложено, не является архитектурным долгом

- Zigbee `Binding.confirmed` и часть стандартных ZCL-команд — functional gaps
  относительно цели V2+Z2M, не нарушение слоёв.
- Длительный soak (24 ч) и release-сборка — эксплуатационная проверка.
- Ручной discovery/toggle/rename/CRUD в UI — проверять по мере использования.
- P4-нагрузка 32 устройства × 8 свойств — host-модель ёмкости пройдена;
  физический стенд не разворачивался.

## 4. Что считается завершённым

- Domain — единственный writer canonical state.
- State только в RAM; persistent config — Domain/MicroDB.
- Report — единственный источник state; команда не меняет state.
- Dispatcher, сервисы и подписчики владеют своими задачами/inbox.
- Нет параллельных storage/lifecycle/command путей.
- `ha-app` не содержит логики сервисов и ничего не дренирует.
