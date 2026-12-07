# fvoci

Multi-tenant collaborative workspace platform built as a single repository: a Rust (`axum` + `sqlx`) server and a Svelte 5 web app sharing one OpenAPI contract and a PostgreSQL 17–19 database.

Distributed under the [MIT License](LICENSE). All shipped server and web dependencies use permissive licenses verified by `cargo deny`, `about.toml` / [NOTICE](NOTICE), and `apps/web/tools/licenses/policy.ts` (zero AGPL/GPL/LGPL in distributed artifacts).

## Architecture

| Path | Role |
|---|---|
| `crates/model` | Pure domain types, validation (`Refusals`), rich-text body sanitization, CSV formula & UTF-8 BOM helpers |
| `crates/store` | PostgreSQL 17–19 persistence (`sqlx` offline `.sqlx/`), baseline schema (`0001_baseline.sql`), tenant `org_wall` RLS (`Scope`), S3/R2 & local object storage |
| `crates/collab` | Sandboxed child-process Yjs body collaboration engine |
| `crates/webdav` | Bounded RFC 4918/4331/5689 WebDAV protocol parser & serializer |
| `crates/server` | HTTP + WebSocket API, sessions/OIDC/API tokens/MCP server, durable mail outbox, search sync, AI & geo proxies, `/metrics`, admin socket |
| `apps/web` | Svelte 5 web app with strict chunk isolation (`+0 B` core entry growth), 100% `ko`/`en` i18n parity, and sandboxed document viewers & studios |
| `vendor/rhwp-studio` | MIT-licensed HWP/HWPX web editor (`@fvoci/rhwp-studio` + `@rhwp/core`), isolated in an opaque-origin `sandbox="allow-scripts"` iframe behind lazy `import()` |
| `contracts/` | Generated `openapi.json`, WebSocket protocol (`websocket.md`, `websocket.json`), and conformance vectors |
| `xtask` | Zero-exception static checks (`cargo xtask check`), container test runner (`cargo xtask test`), OpenAPI sync, and Docker build smoke tests |

### Database & Isolation

- **PostgreSQL 17–19 only** (PostgreSQL 18 baseline `crates/store/schema/postgres/0001_baseline.sql`; PostgreSQL ≤ 16 and SQLite are refused at startup).
- **Two-role RLS separation**: superuser runs `fvoci-server --migrate`; runtime connects as unprivileged role `fvoci` (`NOSUPERUSER NOBYPASSRLS`) with `ENABLE` + `FORCE ROW LEVEL SECURITY` (`org_wall` bound to `current_setting('fvoci.org', true)`) on every organization table.
- **Personal Space (`My Space`) & Diary isolation**: private spaces and 3-year diaries are isolated from org administrators, `/admin`, webhooks, external AI, and external geo proxies (except per-trip opt-in `allow_external_geo`).
- **Single-writer session advisory lock**: one `fvoci-server` process per database (use direct PostgreSQL or session-mode pooling, never transaction-mode pooling).

### Entitlements (`entitlements = off | on`)

- Controlled by `entitlements` / `FVOCI_ENTITLEMENTS` (default `"off"`).
- When `"off"`, all quotas are unlimited and all `can_*` capabilities are enabled (only server-wide safety limits apply).
- When `"on"`, organizations resolve capabilities from `entitlement_tiers` (`free`, `edu`, `team`, `enterprise`) plus per-org operator overrides in `org_entitlements` (`403 plan_limit` on enforcement):
  - Quotas: `max_members`, `max_storage_bytes`, `max_file_bytes`, `form_submissions_per_month`, `workspace_mail_per_month`, `max_api_tokens_per_member`, `max_org_webhooks`.
  - Capabilities: `can_require_sso`, `can_hide_form_badge`, `can_export_audit_log`, `can_edit_hwp_studio` (when `false`, HWP/HWPX files remain viewable in read-only preview mode while edit leases and version saves return `403 plan_limit`).

## Core Capabilities

- **Identity & Compliance**: Email-first sign-in, Argon2id, OIDC SSO (verified domains + dual-issuer migration grace), scoped API tokens, MCP server, PIPA immutable ledgers (`operator_audit_log`, `admin_privilege_log`, `privacy_destruction_log`, `user_consent_log`), and `/admin` operator console with step-up auth.
- **Workspaces & Views**: Boards (Kanban, Table, Gallery, Calendar, Gantt, Timeline, Map), hierarchical Wikis + Knowledge Graph, Courses, Trips, Public Intake Forms, Board Insights, Board Automations, and Organization Webhooks.
- **Documents & Exports**:
  - Sandboxed preview for PDF, DOCX, PPTX, images, and HWP/HWPX (toggleable via `FVOCI_ALLOW_HWP_VIEWER`), plus up to 50 file versions and plain-text version diffs.
  - Lazy-chunked `rhwp-studio` HWP/HWPX editing with canonical design-token theming, cancellable async lifecycle, and lossless/loss-reporting saves.
  - Zero-upload browser studios (`DocumentStudio`, `AcademicStudio`, `FilingCompareStudio`, `AcademicRnrStudio`).
  - UTF-8 BOM (`EF BB BF`) + spreadsheet formula neutralization + RFC 6266/8187 `Content-Disposition` across server and web CSV exports so Korean Hangul opens cleanly in Excel on Windows and macOS.
- **Self-Hosted Vector Maps**: Same-origin `MapLibre GL JS` + `PMTiles` basemap streaming (`/api/geo/*` or edge `/tiles/*`) with zero browser third-party requests.

## Quick Start & Verification

Prerequisites: Rust `1.100+`, Docker, Node `26`, `pnpm@12.23.0`, `cargo-deny`, and Playwright (`chromium`, `webkit`).

```bash
# 1. Install JS workspace dependencies
pnpm install --frozen-lockfile

# 2. Rust static gate (fmt, clippy -D warnings, unit tests, docs, guards, OpenAPI, cargo-deny, NOTICE)
cargo xtask check

# 3. Rust + PostgreSQL 18 + S3 integration suite
cargo xtask test

# 4. Web static checks (i18n, contract, svelte-check, eslint, prettier, licenses, lengths, autofixer, colors)
pnpm --filter web run check

# 5. Web tests (3 timezones), production build (with chunk-isolation gate), and E2E
pnpm --filter web run test
pnpm --filter web run build
pnpm --filter web run e2e
pnpm --filter web run e2e:apple
```

### Docker Compose Deployment

```bash
cp docker/.env.example docker/.env
# Fill POSTGRES_PASSWORD, FVOCI_DB_PASSWORD, FVOCI_SECRET_KEY, FVOCI_SEARCH_PASSWORD, FVOCI_METRICS_TOKEN
docker compose -f docker/compose.yaml up -d --wait
```

See [docs/configuration.md](docs/configuration.md) for PostgreSQL container tuning (`override.yaml`), backup/restore/update scripts (`docker/backup.sh`, `docker/update.sh`, `docker/restore.sh`), and every configuration key and environment variable.

## Documentation

- [HANDOFF.md](HANDOFF.md) — Maintainer handoff, release runbook, and capability inventory
- [docs/configuration.md](docs/configuration.md) — Complete configuration keys, environment variables, and entitlements table (test-verified against `crates/server/src/config.rs`)
- [docs/handoff.md](docs/handoff.md) — Server development guide
- [apps/web/docs/handoff.md](apps/web/docs/handoff.md) — Web tooling, ports, and testing guide
- [docs/fvoci-cdn.md](docs/fvoci-cdn.md) — Reverse proxy, CloudFront, and Cloudflare CDN/WAF/Tunnel configuration
- [LICENSE](LICENSE) & [NOTICE](NOTICE) — MIT license and generated third-party notices
