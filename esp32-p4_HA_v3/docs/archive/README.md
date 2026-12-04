# Архив документации

> Статус: **исторические материалы; не нормативные**.
> Актуальные документы: [../README.md](../README.md).
> Архив хранит завершённые этапы, решения и доказательства, чтобы не
> загромождать активную документацию.

## plan/

Завершённые планы, спецификации и architecture decisions:

- `V2_TO_RUST_PORTING_PLAN.md` — завершённый план портирования Stages 1–8;
- `V3_SERVICE_SPLIT_PLAN.md` — разделение крейтов, этапы 1–12;
- `STAGE_1C_ARCHITECTURE_DECISIONS.md`;
- `STAGE_1D_ARCHITECTURE_DECISIONS.md`;
- `STAGE_1D_IMPLEMENTATION_PLAN.md`;
- `STAGE_1D_4_P4_VALIDATION.md`;
- `STAGE_2_ARCHITECTURE_DECISIONS.md`;
- `STAGE_3_IMPLEMENTATION_SPEC.md`;
- `STAGE_4_IMPLEMENTATION_SPEC.md`;
- `STAGE5_OWNERSHIP_DECISION.md`;
- `STAGE6_ARCHITECTURE_DECISIONS.md`.

## audits/

Завершённые аудиты, hardware validation и parity-доказательства:

- `AUTOMATION_LAYER_AUDIT.md`;
- `DEVICE_LAYER_AUDIT.md`;
- `DOMAIN_API_AUDIT.md`;
- `DOMAIN_PERSISTENCE_AUDIT.md`;
- `DOMAIN_RESET_PROCEDURE.md`;
- `FLASH_REGION_AUDIT.md`;
- `HA_MODEL_AUDIT.md`;
- `MICRO_DB_AUDIT.md`;
- `STAGE1_HARDWARE_VALIDATION.md`;
- `STAGE3_HARDWARE_VALIDATION.md`;
- `STAGE4_PARITY_AUDIT.md`;
- `STAGE5_SCOPE_AUDIT.md`;
- `STAGE6_WEB_DISPLAY_AUDIT.md`;
- `STAGE8_ACCEPTANCE.md`;
- `V2_TO_V3_MAPPING.md`;
- `WIFI_LAYER_AUDIT.md`;
- `ZIGBEE_LAYER_AUDIT.md`.

## Корень архива

- `DOMAIN_V2_MAPPING.md` — исторический журнал переноса Domain ↔ z2m-rs.

## Что удалено

- `audits/DOMAIN_PARTITION_DIAGNOSTIC.md` — одноразовая read-only
  диагностика раздела `domain` до Stage 1; выводы уже вошли в
  `DOMAIN_PERSISTENCE_AUDIT.md` и `DOMAIN_RESET_PROCEDURE.md`.
