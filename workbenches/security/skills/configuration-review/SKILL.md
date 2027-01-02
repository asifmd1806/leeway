---
name: configuration-review
description: Review prepared configuration and infrastructure-as-code snapshots against explicitly stated security baselines.
---

Start with the person’s configuration scope and intended deployment context. Never connect to infrastructure, run configuration code, inspect secret stores, apply templates or change live resources.

Review the provided text for:
- access boundaries and default permissions, role scope, workload identity and least privilege;
- encryption, secure transport, backup/retention and logging expectations;
- intended network exposure as stated in configuration (static review only), separation between test and production, and dangerous defaults in templates;
- version pins and provenance for deployed components.

Distinguish the rendered effective state from source defaults and optional overrides. A setting is a finding only where the intended environment requires the property and the supplied evidence shows a conflict. If effective configuration is missing, mark the question unresolved.

Use a corrected synthetic configuration with the same intended functionality as a clean control. Record the exact key, expected value, observed value, version, assumptions and practical impact without reproducing secrets. Recommend a narrow change and owner-run validation (schema, plan, approved integration tests). Include a rollback consideration and an allowed functionality regression case. Do not execute or apply the change.
