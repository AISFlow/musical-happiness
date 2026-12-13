# fvoci

fvoci is a multi-tenant collaborative workspace platform in one repository.
The repository contains a Rust server (`axum` and `sqlx`), a Svelte 5 web app, one OpenAPI contract, and a PostgreSQL 17–19 schema.

We distribute fvoci under the [MIT License](LICENSE).
All shipped server and web dependencies use permissive licenses.
`cargo deny`, `about.toml` / [NOTICE](NOTICE), and `apps/web/tools/licenses/policy.ts` make sure that distributed artifacts contain no AGPL, GPL, or LGPL code.

## Repository Layout

| Path | Role |
|---|---|
| `crates/model` | Domain types, validation (`Refusals`), rich-text body sanitization, formulas/rollups, and CSV formula/BOM helpers |
| `crates/store` | PostgreSQL 17–19 persistence (`sqlx` offline `.sqlx/`), baseline schema (`0001_baseline.sql`), tenant PostgreSQL RLS (`Scope`), and S3/R2 or local object storage |
| `crates/analyzer` | Rust Korean morphological analyzer and multilingual tokenizer for in-database full-text search |
| `crates/collab` | Sandboxed child-process Yjs body collaboration engine |
| `crates/webdav` | Bounded RFC 4918/4331/5689 WebDAV parser and serializer |
| `crates/pdf-text` | Confined child-process PDF text extractor |
| `crates/anki-collection` | Confined in-memory SQLite reader for Anki `.apkg` decks |
| `crates/confine` | Child-process memory and file-descriptor confinement helpers |
| `crates/ocr-lane` | Standalone `fvoci-ocr-lane` service for scanned Korean, Japanese, and Chinese paper pages |
| `crates/server` | HTTP and WebSocket API, sessions/OIDC/passkeys/API tokens/MCP, mail outbox, hybrid search, AI and geo proxies, `/metrics`, and admin socket |
| `apps/web` | Svelte 5 web app with lazy chunk isolation, 100% `ko`/`en` i18n parity, and sandboxed viewers and studios |
| `vendor/rhwp-studio` | MIT-licensed HWP/HWPX web editor (`@fvoci/rhwp-studio` and `@rhwp/core`) in an opaque-origin `sandbox="allow-scripts"` iframe |
| `contracts/` | Generated `openapi.json`, WebSocket protocol (`websocket.md`, `websocket.json`), and conformance vectors |
| `deploy/oci-embed` | Optional OCI Ampere A1 arm64 `BAAI/bge-m3` two-lane embedding service for hybrid RAG search |
| `xtask` | Zero-exception static checks (`cargo xtask check`), container test runner (`cargo xtask test`), OpenAPI sync, and Docker smoke tests |

## Key Invariants

- **PostgreSQL 17–19 and RLS**: Each database uses a single-writer advisory lock. Superuser `--migrate` creates tables, and the runtime server isolates tenants with PostgreSQL RLS.
- **Personal Space and Diary Isolation**: Personal Space and Diary stay isolated from organization admins, webhooks, AI, MCP, and external geo proxies. Per-trip opt-in `trip_settings.allow_external_geo` (default `false`) is the only exception for personal trips.
- **In-Database Search and Optional Hybrid RAG**: Full-text search runs in PostgreSQL 17–19 with `crates/analyzer` and `pgvector`. Optional semantic search adds a two-lane `BAAI/bge-m3` service (`deploy/oci-embed/README.md`), organization BYOK embeddings, or a private OpenAI-compatible endpoint.
- **AI Providers and OpenCode Rule**: Organizations can select `anthropic`, `openai`, `gemini`, `openrouter`, `openai_compatible`, or `opencode` with AES-256-GCM sealed BYOK keys. The server refuses `opencode.ai` as its default provider. Only the instance organization or an organization with an operator-recorded written approval in `/admin` can use `opencode`.
- **Standalone OCR Lane**: `fvoci-ocr-lane` (`crates/ocr-lane`, `docker/ocr-lane/Dockerfile`) reads scanned Korean, Japanese, and Chinese pages over an internal Docker network without outbound access. The main server does not call this lane yet.
- **Entitlements (`entitlements = off | on`)**: The default `"off"` leaves all quotas unlimited and enables every `can_*` capability. Under `"on"`, the 6-tier (`free`, `edu`, `edu_pro`, `team`, `team_pro`, `enterprise`) plus `flat`/`per_seat` schema enforces quotas and capability gates. When `can_edit_hwp_studio` is `false`, HWP/HWPX files open in read-only preview mode, and edit operations return `403 plan_limit`.
- **Documents, Studios, and Exports**: Sandboxed viewers render PDF, DOCX, PPTX, HWP, and HWPX (`FVOCI_ALLOW_HWP_VIEWER`) in the browser. Browser-local `DocumentStudio`, lazy `rhwp-studio`, and `AcademicRnrStudio` keep edits local until you save. Server and web CSV exports apply a UTF-8 BOM (`EF BB BF`), formula neutralization, and RFC 6266/8187 `Content-Disposition`.
- **R2 Multipart Lifecycle Check**: For Cloudflare R2 buckets, make sure that an active lifecycle rule aborts incomplete multipart uploads after 7 days (behind the server 1-day sweep). Examine the bucket with one read command: `wrangler r2 bucket lifecycle list <bucket>` or `cf r2 buckets lifecycle get <bucket>`. Do not run a lifecycle update command to examine rules, because an update replaces every rule on the bucket.

## Quick Start and Verification

Install these prerequisites before you run commands: Rust `1.100+`, Docker, Node `26`, `pnpm@12.23.0`, `cargo-deny`, and Playwright (`chromium`, `webkit`).

Run the workspace verification commands from the repository root:

```bash
pnpm install --frozen-lockfile
cargo xtask check          # fmt, clippy -D warnings, unit tests, docs, guards, OpenAPI, cargo-deny, NOTICE
cargo xtask test           # Rust + PostgreSQL 18 + S3 integration suite
pnpm --filter web run check
pnpm --filter web run test
pnpm --filter web run build
pnpm --filter web run e2e
```

To deploy with Docker Compose, copy `docker/.env.example` to `docker/.env`.
Set `POSTGRES_PASSWORD`, `FVOCI_DB_PASSWORD`, and `FVOCI_SECRET_KEY` as `HANDOFF.md` Section 3.3 describes.
Then start the stack:

```bash
cp docker/.env.example docker/.env
docker compose -f docker/compose.yaml up -d --wait
```

## Documentation

- [HANDOFF.md](HANDOFF.md) — Maintainer handoff, release runbook, and capability inventory.
- [docs/configuration.md](docs/configuration.md) — Configuration keys, environment variables, Docker operations, and entitlements matrix (test-verified against `crates/server/src/config.rs`).
- [docs/handoff.md](docs/handoff.md) and [apps/web/docs/handoff.md](apps/web/docs/handoff.md) — Server and web development guides.
- [docs/fvoci-cdn.md](docs/fvoci-cdn.md) — Reverse proxy, CloudFront, and Cloudflare CDN/WAF/Tunnel setup.
- [deploy/oci-embed/README.md](deploy/oci-embed/README.md) — Optional OCI Ampere A1 arm64 `BAAI/bge-m3` two-lane embedding service setup.
- [LICENSE](LICENSE) and [NOTICE](NOTICE) — MIT license and generated third-party notices.
