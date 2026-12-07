# fvoci

Multi-tenant collaborative workspace platform built as a single repository: a Rust (`axum` + `sqlx`) server and a Svelte 5 web app sharing one OpenAPI contract and a PostgreSQL 17–19 database.

Distributed under the [MIT License](LICENSE). All shipped server and web dependencies use permissive licenses verified by `cargo deny`, `about.toml` / [NOTICE](NOTICE), and `apps/web/tools/licenses/policy.ts` (zero AGPL/GPL/LGPL in distributed artifacts).

## Repository Layout

| Path | Role |
|---|---|
| `crates/model` | Domain types, validation (`Refusals`), rich-text body sanitization, CSV formula & UTF-8 BOM helpers |
| `crates/store` | PostgreSQL 17–19 persistence (`sqlx` offline `.sqlx/`), baseline schema (`0001_baseline.sql`), tenant `org_wall` RLS (`Scope`), S3/R2 & local storage |
| `crates/collab` | Sandboxed child-process Yjs body collaboration engine |
| `crates/webdav` | Bounded RFC 4918/4331/5689 WebDAV parser & serializer |
| `crates/server` | HTTP + WebSocket API, sessions/OIDC/API tokens/MCP, mail outbox, search sync, AI & geo proxies, `/metrics`, admin socket |
| `apps/web` | Svelte 5 web app with strict lazy chunk isolation (`+0 B` on boot, pre-auth, and board closures), 100% `ko`/`en` i18n parity, and sandboxed document viewers & studios |
| `vendor/rhwp-studio` | MIT-licensed HWP/HWPX web editor (`@fvoci/rhwp-studio` + `@rhwp/core`), isolated in an opaque-origin `sandbox="allow-scripts"` iframe behind lazy `import()` |
| `contracts/` | Generated `openapi.json`, WebSocket protocol (`websocket.md`, `websocket.json`), and conformance vectors |
| `xtask` | Zero-exception static checks (`cargo xtask check`), container test runner (`cargo xtask test`), OpenAPI sync, and Docker build smoke tests |

## Key Invariants

- **PostgreSQL 17–19 & RLS**: single-writer advisory lock per database, two-role separation (superuser `--migrate`, unprivileged runtime `fvoci` with `FORCE ROW LEVEL SECURITY` `org_wall`), and strict Personal Space / Diary isolation from org admins, webhooks, AI, and external geo (except per-trip opt-in `allow_external_geo`).
- **Entitlements (`entitlements = off | on`)**: default `"off"` leaves all quotas unlimited and all `can_*` capabilities enabled. Under `"on"`, the 6-tier (`free`, `edu`, `edu_pro`, `team`, `team_pro`, `enterprise`) + `flat`/`per_seat` entitlement schema seeds `can_edit_hwp_studio` as `false` on `free`/`edu` and `true` on `edu_pro`/`team`/`team_pro`/`enterprise` (with per-org overrides): when `false`, HWP/HWPX files stay viewable in read-only preview mode while edit leases, version saves, and version restores return `403 plan_limit` (enforced by extension and magic-byte sniffing).
- **Documents & Exports**: sandboxed preview for PDF/DOCX/PPTX/HWP/HWPX (`FVOCI_ALLOW_HWP_VIEWER`), lazy `rhwp-studio` editing with live design-token theme sync, and UTF-8 BOM (`EF BB BF`) + formula neutralization + RFC 6266/8187 `Content-Disposition` across server and web CSV exports.

## Quick Start & Verification

Prerequisites: Rust `1.100+`, Docker, Node `26`, `pnpm@12.23.0`, `cargo-deny`, and Playwright (`chromium`, `webkit`).

```bash
pnpm install --frozen-lockfile
cargo xtask check          # fmt, clippy -D warnings, unit tests, docs, guards, OpenAPI, cargo-deny, NOTICE
cargo xtask test           # Rust + PostgreSQL 18 + S3 integration suite
pnpm --filter web run check
pnpm --filter web run test
pnpm --filter web run build
pnpm --filter web run e2e
```

```bash
# Docker Compose deployment
cp docker/.env.example docker/.env
# Populate required secrets (POSTGRES_PASSWORD, FVOCI_DB_PASSWORD, FVOCI_SECRET_KEY) per HANDOFF.md §3.3
docker compose -f docker/compose.yaml up -d --wait
```

## Documentation

- [HANDOFF.md](HANDOFF.md) — Maintainer handoff, release runbook, and full capability inventory
- [docs/configuration.md](docs/configuration.md) — Configuration keys, environment variables, Docker ops, and entitlements matrix (test-verified against `crates/server/src/config.rs`)
- [docs/handoff.md](docs/handoff.md) & [apps/web/docs/handoff.md](apps/web/docs/handoff.md) — Server and web development guides
- [docs/fvoci-cdn.md](docs/fvoci-cdn.md) — Reverse proxy, CloudFront, and Cloudflare CDN/WAF/Tunnel setup
- [LICENSE](LICENSE) & [NOTICE](NOTICE) — MIT license and generated third-party notices
