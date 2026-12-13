# fvoci Maintainer Handoff and Release Runbook

> **Snapshot**: `2026-12-13`  
> **Companion guides**: [README.md](README.md) (project overview and quick start), [docs/handoff.md](docs/handoff.md) (server development guide), [apps/web/docs/handoff.md](apps/web/docs/handoff.md) (web tooling and ports), [docs/configuration.md](docs/configuration.md) (authoritative key and environment table, test-verified against `crates/server/src/config.rs`), [docs/fvoci-cdn.md](docs/fvoci-cdn.md) (reverse proxy, Amazon CloudFront, and Cloudflare CDN/WAF/Tunnel rules), [deploy/oci-embed/README.md](deploy/oci-embed/README.md) (optional OCI arm64 `BAAI/bge-m3` embedding service).

---

## 1. Architecture Map (Server Crates, Contracts, and Svelte 5 Web App)

`fvoci` is a single-repository multi-tenant SaaS workspace platform.
The repository holds a Rust server and a Svelte 5 web app on one default branch (`master`) with one generated API contract.
Read package versions in `Cargo.toml` and `apps/web/package.json`.

### 1.1 Rust Workspace (`Cargo.toml`)

| Crate / Directory | Role and Architectural Boundaries |
|---|---|
| `crates/model` (`fvoci-model`) | Pure domain types and validation (`Refusals`), rich-text `Body` schema and sanitization, card properties, formulas/rollups, board forms, and CSV formula hardening. No I/O, database, or HTTP. |
| `crates/store` (`fvoci-store`) | PostgreSQL 17–19 persistence (`sqlx`, offline `.sqlx/`), baseline and migration runner, tenant-scoped `Scope` (`SET LOCAL fvoci.org`), cross-org directory lookups (`directory/`), object storage (local disk, S3/R2), and `REPEATABLE READ READ ONLY` snapshot reads. |
| `crates/analyzer` (`fvoci-analyzer`) | Rust Korean morphological analyzer and multilingual tokenizer for PostgreSQL full-text search. |
| `crates/collab` (`fvoci-collab`) | Yjs body engine. Confined child worker processes pre-scan (`scan.rs`) and decode untrusted binary updates without database, socket, or file access. |
| `crates/webdav` (`fvoci-webdav`) | Bounded RFC 4918, 4331, and 5689 WebDAV codecs, `CleanFilename` NFC/Windows boundary checks, streaming `PROPFIND`, and lock serialization. |
| `crates/pdf-text` (`fvoci-pdf-text`) | Confined child-process PDF text extractor. |
| `crates/anki-collection` (`fvoci-anki-collection`) | Confined in-memory SQLite reader for Anki `.apkg` decks. |
| `crates/confine` (`fvoci-confine`) | Child-process memory and file-descriptor confinement helpers. |
| `crates/ocr-lane` (`fvoci-ocr-lane`) | Standalone ONNX Runtime OCR service for scanned Korean, Japanese, and Chinese paper pages (`docker/ocr-lane/Dockerfile`). |
| `crates/server` (`fvoci-server`) | Axum HTTP and WebSocket API (`api/`), services and authorization (`app/`), session/OIDC/passkey/API token/MCP auth, embedded templates (`assets/templates/`), hybrid search, mail outbox, AI and geo proxies, `/metrics` listener, and Unix admin socket. |
| `xtask` | `cargo xtask check` (zero-exception static gate), `test` (containers), `openapi [--write]`, `docker`, and `guards`. |
| `contracts/` | Generated `openapi.json`, WebSocket protocol (`websocket.md`, `websocket.json`), and conformance vectors (`*-vectors.json`). |

### 1.2 Svelte 5 Web App (`apps/web/`)

- `pnpm --filter web run api:types` generates `src/lib/api/contract.ts` from `contracts/openapi.json`.
- Pre-auth routes (`/login`, `/register`, `/shared/...`, `/forms/...`) stay small through chunk isolation (`tools/build/chunk-isolation.ts`, `LAZY_FEATURES`).
- Studios, charts, viewers, and the signed-in workspace load on demand.
- Feature modules live in `src/lib/features/`, and layer rules live in `src/lib/README.md`.
- The vendored HWP/HWPX editor lives separately in `vendor/rhwp-studio/` (`@fvoci/rhwp-studio` and `@rhwp/core`).
- Explicit Save publishes a new file or body version. `DocumentStudio` keeps bounded browser-local drafts (`localStorage`) for eligible shared-workspace documents and excludes Personal Space and Diary.

---

## 2. PostgreSQL 18 Baseline Schema (`0001_baseline.sql`)

All database state starts from one baseline migration, `crates/store/schema/postgres/0001_baseline.sql`, while the product stays pre-launch.
The server supports PostgreSQL 17, 18, and 19.
The server refuses PostgreSQL 16 or older at startup and refuses SQLite before it touches disk.
Store catalog tests (`crates/store/tests/store/`) verify `org_wall` RLS, `org_id` composite keys, foreign-key indexes, and database role flags.
`cargo xtask check` verifies the migration files against `STEPS`.

### 2.1 Role and Isolation Model

- **Two-role separation**: Superuser (`postgres`, table owner) runs `fvoci-server --migrate`. The runtime server connects as unprivileged role **`fvoci`** (`NOSUPERUSER NOBYPASSRLS`, DML privileges only). A compromised application process cannot disable RLS or alter policies.
- **Organization kinds**: `organizations.kind` is `'shared'` (collaborative organizations) or `'personal'` (`My Space`, isolated from organization admins and `/admin`).
- **Single-writer advisory lock**: Each `fvoci-server` process acquires a session-level PostgreSQL advisory lock on a dedicated connection outside the pool. Use direct PostgreSQL connections or session-mode pooling, never transaction-mode PgBouncer.
- **PIPA immutable ledgers**: The schema keeps `operator_audit_log` (2-year retention), `admin_privilege_log` (3-year retention), `privacy_destruction_log` (3-year de-identified proof), and `user_consent_log` (policy version, timestamp, IP, and User-Agent).

---

## 3. Clean-Room Boot, Verification, and Production Runbook

### 3.1 Clean-Room Local Bootstrap and Full Verification

Install these prerequisites before you run verification commands: Rust `1.100+`, Docker, Node `26`, `pnpm@12.23.0`, Playwright (`chromium`, `webkit`), `cargo-deny`, and `sqlx-cli` `0.9.1`.
Use the `pgvector` PostgreSQL 18 image from `xtask/src/containers/images.rs` (`POSTGRES_IMAGE`) and the S3 test container.
Install `sqlx-cli` only for step 5: `cargo install sqlx-cli --version 0.9.1 --locked --no-default-features --features postgres,rustls`.

```bash
# 1. Verify clean-room PG18 0001_baseline.sql bootstrap from an empty database
docker run -d --name fvoci-pg-clean -e POSTGRES_PASSWORD=fvoci-test -e POSTGRES_DB=fvoci -p 127.0.0.1:15434:5432 \
  "$(sed -n "s/^POSTGRES_IMAGE='\(.*\)'$/\1/p" .github/scripts/test-services.sh)"
until docker exec fvoci-pg-clean pg_isready -h 127.0.0.1 -U postgres -d fvoci; do sleep 1; done
docker exec -i fvoci-pg-clean psql -U postgres -d fvoci -v ON_ERROR_STOP=1 < crates/store/schema/postgres/0001_baseline.sql
docker rm -f fvoci-pg-clean

# 2. Rust static gate (12/12 steps: fmt, clippy -D warnings, unit tests, doc, names, secrets, layers, lengths, ratchet, OpenAPI, zotero, cargo-deny)
cargo xtask check

# 3. Full Rust + PostgreSQL 18 + S3 integration suite (auto-manages fvoci-test-postgres :15434 and fvoci-test-s3 :18333)
cargo xtask test
# Override container names/ports for isolated parallel runs:
# FVOCI_TEST_PG_CONTAINER=... FVOCI_TEST_PG_PORT=... FVOCI_TEST_S3_CONTAINER=... FVOCI_TEST_S3_PORT=... cargo xtask test

# 4. Install workspace JS dependencies once (required before `api:types` and all `pnpm --filter web` commands)
pnpm install --frozen-lockfile

# 5. Contract & SQLx regeneration (only when routes or checked queries change)
#    Note: `cargo xtask test` creates the unprivileged `fvoci` role inside `fvoci-test-postgres`
#    and stops the container on exit; start it before running `sqlx-prepare.sh` or `e2e:live`.
cargo xtask openapi --write
pnpm --filter web run api:types
docker start fvoci-test-postgres
until docker exec fvoci-test-postgres pg_isready -U postgres -d fvoci; do sleep 1; done
FVOCI_STORE_TEST_SUPERUSER_CONN_STRING="postgres://postgres:fvoci-test@127.0.0.1:15434/fvoci?sslmode=disable" \
  .github/scripts/sqlx-prepare.sh

# 6. Web app verification (typecheck, lint, prettier, licenses, i18n, lengths, Svelte autofixer, 3-TZ unit tests, build, E2E)
pnpm --filter web run check
pnpm --filter web run test            # runs Vitest across UTC, Asia/Seoul, Pacific/Kiritimati
pnpm --filter web run build
pnpm --filter web run e2e             # Chromium desktop + mobile
pnpm --filter web run e2e:apple       # WebKit Safari / iPhone / iPad
pnpm --filter web run test:storybook

# 7. Live full-stack E2E (requires built server binary + web dist + running `fvoci-test-postgres` with `fvoci` role)
cargo build -p fvoci-server --bins --examples
docker start fvoci-test-postgres
until docker exec fvoci-test-postgres pg_isready -U postgres -d fvoci; do sleep 1; done
FVOCI_STORE_TEST_CONN_STRING="postgres://fvoci:fvoci-test@127.0.0.1:15434/fvoci?sslmode=disable" \
FVOCI_STORE_TEST_SUPERUSER_CONN_STRING="postgres://postgres:fvoci-test@127.0.0.1:15434/fvoci?sslmode=disable" \
  pnpm --filter web run e2e:live
docker stop fvoci-test-postgres
```

### 3.2 CI Pipeline (`.github/workflows/ci.yml`)

Every pull request and push to `master` runs the verification commands above.
`.github/scripts/plan.sh` decides which jobs a run can skip.
`ci-done` must conclude `SUCCESS` before you merge.

### 3.3 Production Docker Compose Deployment (`docker/compose.yaml`)

```bash
# 1. Configure secrets (never commit docker/.env)
cp docker/.env.example docker/.env
# Generate required secrets:
#   POSTGRES_PASSWORD      = openssl rand -hex 24
#   FVOCI_DB_PASSWORD      = openssl rand -hex 24
#   FVOCI_SECRET_KEY       = openssl rand -base64 32   (seals OIDC / BYOK keys; back up separately!)
#   FVOCI_METRICS_TOKEN    = openssl rand -hex 32

# 2. Build & smoke-test full stack (server + web + PG18 with pgvector; search runs in PostgreSQL)
cargo xtask docker

# 3. Production boot with machine-sized Postgres override (see docs/configuration.md "PostgreSQL 컨테이너 튜닝")
docker compose -f docker/compose.yaml -f override.yaml up -d --wait
# Optional profiles: --profile proxy (Traefik v3 on HTTPS :443 only),
#                    --profile s3 (SeaweedFS), --profile mail (Mailpit),
#                    --profile tunnel (cloudflared), --profile observability (Prometheus on 127.0.0.1:9090)

# 4. Safe backup, offsite mirror (rclone), and zero-leak update
#    Local backup works out of the box; for `--offsite`, first copy `docker/offsite.conf.example`
#    to `~/.config/fvoci/offsite.conf` (`chmod 600`) and configure your destination bucket.
docker/backup.sh -f docker/compose.yaml -f override.yaml
# With `~/.config/fvoci/offsite.conf` configured:
# docker/backup.sh -f docker/compose.yaml -f override.yaml --offsite
# Before updating: place the release's updated `docker/` files and set `FVOCI_IMAGE`
# in `docker/.env`; `--commit <sha>` verifies `/api/v1/ping` after pull/up.
docker/update.sh -f docker/compose.yaml -f override.yaml --commit <sha>

# 5. Clean-room restore into fresh volumes (refuses any existing fvoci container, non-empty DB, or non-empty volume):
#    First take a safety backup above if preserving an existing host, then tear down and remove project volumes
#    (`docker compose -f docker/compose.yaml -f override.yaml down` + remove `postgres-data` and `fvoci-data`),
#    place the matching `docker/.env` (same `FVOCI_SECRET_KEY`), and run:
docker/restore.sh -f docker/compose.yaml -f override.yaml <backup-folder>
#    When `FVOCI_FILE_STORAGE=s3` (e.g., Cloudflare R2), `restore.sh` restores only the database (not bucket
#    objects). If `files/reconcile` reports missing objects, copy them back without overwriting before re-checking:
# docker/offsite.sh -f docker/compose.yaml -f override.yaml restore-files
```

### 3.4 Key Environment Variables and Secrets (`docs/configuration.md`)

`docs/configuration.md` lists every configuration key, environment variable, and default value.
Unit tests in `crates/server/src/config/tests.rs` verify that table against `crates/server/src/config.rs`.
`docker/compose.yaml` mounts every secret as a `/run/secrets/*` file instead of a plain environment variable.

---

## 4. Shipped Capability Inventory

- **Identity, Multi-Tenancy, and Security**:
  - Accounts use email login, an auto-generated mutable `@handle`, Argon2id password hashes, and FIDO2/WebAuthn passkeys with 1-tap Step-Up.
  - Lifecycle flows cover email verification, password reset, email change with 7-day revert, self-service organization deletion, and 30-day grace account deletion.
  - Organizations (`shared` and `personal`), Workspaces, Teams, Guests, OIDC SSO with dual-provider migration grace, scoped API tokens, and an embedded MCP server (`37` tools: `25` read, `12` write) enforce tenant boundaries.
  - The `/admin` operator console mandates Step-Up verification and an audited reason for every action in immutable PIPA ledgers (`operator_audit_log`, `admin_privilege_log`, `privacy_destruction_log`, `user_consent_log`).
  - Users can export personal data as JSON or portable PIPA Article 35 `.zip` archives.
  - PIPA Article 20 and 20-2 notices record typed collection sources (`direct`, `oidc`, `invitation`), include invitation footers, and support opt-in annual notices (`FVOCI_ANNUAL_PRIVACY_NOTICE` with `FVOCI_PRIVACY_NOTICE_PROVISION`).
- **In-Database Search, Hybrid RAG (`oci-embed`), and OCR Lane**:
  - Full-text search runs inside PostgreSQL 17–19 with the Rust Korean morphological analyzer (`crates/analyzer`), `pg_trgm` fallback, and `pgvector` `halfvec(1024)` semantic vectors.
  - Optional semantic search uses the OCI Ampere A1 arm64 `BAAI/bge-m3` two-lane service (`deploy/oci-embed/README.md`), organization BYOK embeddings (OpenAI, Gemini, Voyage), or a private OpenAI-compatible endpoint.
  - `fvoci-ocr-lane` (`crates/ocr-lane`, `docker/ocr-lane/Dockerfile`) is a standalone CJK OCR service meant to run on an internal Docker network without an outside route (`docker network create --internal`). The main server does not call this lane yet.
- **Boards, Real-Time Collaboration, and Analytics**:
  - Boards offer 6 views (Kanban, Table, Gallery, Calendar with time-grid, Gantt with auto-shift and milestones, Canvas) plus self-hosted `PMTiles` vector maps.
  - Cards support hierarchies, `PREFIX-123` unique IDs, card templates, recurring generation, two-way relations, inline comments, Suggest Edits, activity logs, bulk edits, and CSV/Markdown/archive exports.
  - Confined Yjs worker processes handle collaborative card, page, unit, journal, and trip bodies with WebSocket presence, body versions, and line diff/restore.
  - `GET /api/v1/w/{workspaceId}/boards/{boardId}/snapshot` serves an atomic `REPEATABLE READ READ ONLY` board snapshot with strong `ETag` (`304`) and `SNAPSHOT_USERS_MAX` (`500`).
  - Board Insights Studio loads lazily with KPIs, charts, workload matrices, deadline buckets, robust statistics, SVG export, and `/shared/...` support.
  - Public Intake Forms (`/forms/{token}`) create cards atomically with conditional fields, random assignment, `30/10m` per-`/64` rate limits, `64 KiB` body caps, and SHA-256 `consentDigest` records.
- **Formulas, Rollups, AoE Deadlines, and Office Hours**:
  - A pure-Rust engine (`crates/model/src/formula/`, `computed/`) computes typed `formula` and `rollup` properties up to 16 levels and 128 nodes, and rejects cycles at save time.
  - `deadlineTzMode` (`local`, `utc`, `aoe`) maps due dates and exam deadlines accurately into Today, reminders, automations, and `.ics` feeds.
  - Office-hours booking pages (`/book/{token}`) let guests reserve weekly slots in one transaction under board and host locks, with `409 slot_taken` conflict protection.
- **Organization Webhooks and Automations**:
  - Organization admins can register up to 10 webhook endpoints (`/api/v1/org/{orgId}/webhooks`) with `fvoci`, `slack`, or `discord` payload presets and `HMAC-SHA256` `fvoci-signature` headers.
  - The server delivers events fairly with exponential backoff, secret rotation grace, automatic disable after consecutive failures, and strict public-HTTPS egress checks.
  - Personal spaces and diaries never emit webhook events.
  - Board automations run rules atomically inside card transactions when status, assignee, or due-date fields change.
- **Wikis, Knowledge Graph, Public Sites, and Migration Hub**:
  - Wikis support up to depth 10 and 5,000 pages, YAML frontmatter properties, `#hierarchical/tags`, stub `[[Uncreated Note]]` links, and Unlinked Mentions.
  - Wiki editors also provide `/노트 쿼리`, `![[문서]]` transclusion, split panes, local graph, Source Mode, line diff/restore, and SHA-256 ELN revision sealing with counter-sign.
  - Multi-column `/2단`/`/3단` layouts, page icons/covers, SSRF-safe `/북마크` previews, bi-directional Synced Blocks, and 1-click `/버튼` workflow blocks work across rich-text editors.
  - Wikis export to and import from Obsidian Vault `.zip`. A board Canvas view exports to JSON Canvas 1.0 `.canvas` with card text, positions, and relation edges. Card properties do not round-trip.
  - `/s/{slug}` Public Sites publish boards and wikis with scoped search, SEO metadata, and 1-click template cloning.
  - `/w/{ws}/migrate` provides the Soft-Landing Migration Hub with auto-detection, dry-run preview, author mapping, and duplicate skip.
  - Supported migration sources cover Notion, Obsidian, Confluence, Jira, Linear, GitHub Issues, Asana, Trello, Evernote, Google Keep, Bear, Apple Notes, Logseq, and Roam.
  - The hub also imports `.ics`, Todoist, TickTick, MS To Do, Day One, OPML/bookmarks, Google Maps Saved Places, Anki `.apkg`, EndNote XML, and Canvas/Moodle `.imscc`.
- **Vertical Modules and Personal Space**:
  - **Courses**: Chapters, units, participant-scoped progress and private notes, meetings, exams (class averages disclosed only after close with at least 5 participants), FSRS Cloze/Q&A flashcards with lazy KaTeX, and study timers.
  - **Library**: DOI/arXiv ingestion, Zotero sync, WebDAV PDF storage, Lab Citation Backlinks, `[@citekey]` resolution, BibTeX/RIS, and Overleaf export.
  - **Trips**: Multi-day itineraries with collaborative Yjs day notes, multi-currency expense settlement, self-hosted `PMTiles` maps, `.xlsx` round-trip, and optional server-proxied Google Maps (`allow_external_geo` default `false` in Personal Space).
  - **Goals and Reader**: Goals provide OKR alignment trees, automatic KR rollups, and weekly check-ins. Reader provides an SSRF-safe web clipper, RSS/Atom feeds, and 1-click FSRS highlights.
  - **Routines and Catalog**: Routines track habits and lifelogs with 53-week heatmaps. Catalog keeps photo and place archives with taste maps and annual recaps.
  - **Diary versus Journal**: Personal `Diary` stays in Personal Space with no external egress. `Journal` (`ContainerKind::Journal`) works in Personal Space and shared workspaces as a chronological logbook.
  - Shared-workspace journals support tags, search, `[[references]]`, AI, MCP, optional `/shared/{token}` links, and SHA-256 ELN revision sealing. Personal Space journals return `403 ai_disabled` for AI and do not support public links.
- **Organization Entitlements (`entitlements = off | on`)**:
  - Six data-driven tiers (`free`, `edu`, `edu_pro`, `team`, `team_pro`, `enterprise`) plus `flat`/`per_seat` billing enforce quotas and capability flags under `FVOCI_ENTITLEMENTS=on`.
  - Features include EDU self-verification, usage meters, signup valve and waitlist, streaming JSONL audit export, and k-anonymous (`k >= 5`) `product_daily_stats`.
- **File Viewers, Lazy `rhwp-studio`, and Browser-Local Studios**:
  - Sandboxed in-browser viewers render HWP, HWPX (`FVOCI_ALLOW_HWP_VIEWER`), DOCX, PPTX, PDF, and images with up to 50 file versions and text diffs.
  - Lazy `vendor/rhwp-studio` edits HWP and HWPX inside an opaque-origin `sandbox="allow-scripts"` iframe gated by `can_edit_hwp_studio` under `entitlements = on`.
  - `DocumentStudio` and `AcademicRnrStudio` publish versions only on explicit Save. `DocumentStudio` keeps bounded browser-local drafts (`localStorage`) for eligible shared-workspace documents and excludes Personal Space and Diary.
- **Built-in AI Assistant and OpenCode Rule**:
  - Organizations can enable `anthropic`, `openai`, `gemini`, `openrouter`, `openai_compatible`, or `opencode` with operator defaults or AES-256-GCM sealed BYOK keys.
  - Features cover card, wiki, course unit, and journal assist, `⌘J` workspace-wide cited Q&A, and board database AI autofill (`Diary` excluded).
  - The server refuses `opencode.ai` as the server default. Only the instance organization or an organization with an active written approval recorded in `/admin` can select `opencode`.
- **Mail Outbox and Bounce/Complaint Suppression**:
  - Durable `mail_outbox` drains under the PostgreSQL server lock with `FOR UPDATE SKIP LOCKED`, exponential backoff, AES-256-GCM sealed bearer links (`FVOCI_SECRET_KEY`), and `mail_outbox_retention_days` (default 7 days after outcome).
  - Rotating `FVOCI_SECRET_KEY` marks prior sealed outbox entries `given_up` (`unreadable`) and stops suppression-list digests from matching. It also leaves webhooks `secret_unreadable` and makes sealed organization AI keys return `503 ai_key_unreadable` without operator-key fallback.
  - Metrics and alerts track `fvoci_mail_outcomes_total`, `fvoci_mail_outbox_waiting`, `fvoci_mail_outbox_oldest_due_seconds`, `fvoci_mail_path_down`, and `fvoci_mail_suppression_unread_total`.
  - Amazon SES via SNS (`POST /api/v1/mail-events/sns`) and signed relays (`POST /api/v1/mail-events/signed`) feed a keyed-digest suppression list with `/admin` Step-Up management.
- **WebDAV and Unified TUS over WebDAV**:
  - `crates/server` serves RFC 4918, 4331, and 5689 WebDAV plus TUS v1.0.0 resumable uploads over `/dav/personal/**` and `/dav/w/{workspaceId}/**` using `crates/webdav` codecs.
  - WebDAV uses per-device HTTP Basic tokens (`fvoci_dav_...`) and refcounted `blobs`.
  - `docker/litmus/run-litmus.sh` verifies official `litmus 0.18` compliance.
- **Container Logs**:
  - `docker/compose.yaml` caps every service log (`driver: local`, `FVOCI_LOG_MAX_SIZE=20m` × `FVOCI_LOG_MAX_FILE=5` = `100 MB`) except `offsite` (`driver: none`), defaults to `FVOCI_LOG_FORMAT=json`, and controls client IP display with `log_client_address` (`full`, `hmac`, `off`).

---

## 5. Known Operational Limits and Intentional Non-Goals

1. **Single-process writer per database**: Do not run multiple `fvoci-server` replicas against one PostgreSQL database. WebSocket state, rate limiters, mail pacing, upload tracking, and collab worker routing stay in server memory under the session advisory lock. Stop the old container before you start the new container (`docker/update.sh`).
2. **PostgreSQL 17–19 only**: The server rejects SQLite and PostgreSQL 16 or older. Schema migrations are forward-only. Roll back schema upgrades with `docker/restore.sh` from a pre-update `pg_dump -Fc` backup.
3. **Mail delivery crash and duplicate caveats**: A crash before the request commits a row to `mail_outbox` loses that unsaved mail. A crash or lock loss between provider acceptance and outcome commit can cause one duplicate send. Every mail type is safe to receive twice. OCI Email Delivery and Cloudflare Email Service need an operator relay to post signed bounce/complaint events.
4. **Stripped release binary symbols**: `[profile.release]` compiles with `lto = "thin"`, `codegen-units = 1`, and `strip = "symbols"`. Panic logs keep message, file, and line number, while backtraces show addresses only.
5. **Public Intake Form boundaries**: Anonymous submissions cap at `64 KiB` JSON and `30` attempts per 10 minutes per IPv6 `/64`. Forms reject file uploads, user pickers, cross-board relations, personal organizations, diaries, and templates.
6. **Office-hours booking boundaries**: Availability checks only the host bookings inside fvoci. Each guest address can hold at most 3 upcoming slots per page, and each host can create at most 10 pages.
7. **Object storage and Cloudflare R2 lifecycle**: Permanently deleted attachments purge from object storage within 1 hour. For point-in-time recovery on non-versioned buckets such as Cloudflare R2, run `docker/backup.sh --offsite` into a versioned secondary bucket. Never expire or overwrite current objects under `files/`, and keep previous versions and `backups/` for at least 35 days (longer than database backups). Make sure that each R2 bucket keeps the 7-day incomplete-multipart-abort lifecycle rule behind the server's abort of unowned multipart uploads older than 24 h. Examine the rule with `wrangler r2 bucket lifecycle list <bucket>` (Cloudflare R2 docs, verified `2026-12-08`), and do not run a lifecycle update command to examine rules because an update replaces every rule.
8. **CDN and reverse-proxy rules (`docs/fvoci-cdn.md`)**: Production HTTPS runs on TCP `:443` behind host Traefik, `--profile proxy` (Traefik v3), or `--profile tunnel` (`cloudflared`). Traefik sets `readTimeout: 0s` and `idleTimeout: 180s` with no buffering, compresses `zstd`/`br`/`gzip` via `includedContentTypes`, and passes `/dav/` and `/api/geo/` uncompressed. Use ACME DNS-01 behind a CloudFront-only NSG. Disable caching on `/api/*`, `/dav/*`, and `/ws`, and forward `Cookie`, `Origin`, `X-Requested-With`, and `Authorization`. Set CloudFront origin read timeout to at least `120s`, exempt `/api/` from WAF 8 KB body limits, and firewall direct origin access.
9. **Automated browser test matrix**: Automated E2E runs on headless Chromium (desktop and mobile) and WebKit (Safari, iPhone, iPad). Physical mobile hardware, Firefox, screen readers, and native Apple apps stay outside automated CI.
10. **At-least-once webhook delivery**: Receivers must deduplicate on `fvoci-event-id` and check the `t` timestamp in `fvoci-signature`. Event order is not guaranteed, and webhooks have no MCP tools.
11. **Pre-commercial sign-offs**: Before paid public registration opens, populate corporate entity and CPO fields in legal pages and complete legal counsel review. Also verify `@rhwp/core` font-metric redistribution rights for commercial HWP edits and add billing integration.

---

## 6. Next-Session Cold-Start Prompts

Use one of the two coordinator kickoff prompts below to cold-start a new coordinator session.
Choose Mode A only while the database stays pre-launch and disposable.
Switch permanently to Mode B as soon as a live production database exists.

### 6.1 Mode A — Pre-Launch Wave Resume (`22x+`, `0001_baseline.sql` Squash Permitted)

> **When to use**: Resuming autonomous feature and hardening waves (`22A`+) before commercial launch, while the single baseline schema `crates/store/schema/postgres/0001_baseline.sql` can still be squashed cleanly from scratch.

**Coordinator Kickoff Prompt (copy and paste):**

```text
This codebase is yours: what it's for and how it's built are your call, and you'll keep building on it.

You are cold-starting as the fvoci coordinator session in Mode A (Pre-Launch Wave Resume, Wave 22x+). First read `HANDOFF.md`, `docs/handoff.md`, `apps/web/docs/handoff.md`, and `AGENTS.md`, then verify the repository is on clean `origin/master` (PostgreSQL 18 `0001_baseline.sql` with 91 tables, 70 `org_wall` RLS policies, 23 triggers, 196 indexes; OpenAPI 312 paths / 418 operations; 25 Svelte 5 feature modules; zero length exceptions).

Operating rules to preserve strictly:
1. Worktrees & Git Hygiene: Spawn every implementation lane in its own conflict-isolated ORCA worktree off `origin/master` (never commit directly to `master`, never force-push or amend/rebase pushed commits, omit co-author trailers, and keep every `orca-ide` command suffixed with `< /dev/null`). Open every worker prompt with the exact ownership line and instruct workers to read `.agents/skills/` before editing Rust, store, or Svelte files.
2. Pre-Launch Schema & Contract Discipline: Because no live production database exists yet, squash any new tables, columns, indexes, triggers, and `ENABLE` + `FORCE ROW LEVEL SECURITY` (`org_wall` bound to `current_setting('fvoci.org', true)`) directly into `crates/store/schema/postgres/0001_baseline.sql` (keep zero `0002+` files). Regenerate `.sqlx/` via `.github/scripts/sqlx-prepare.sh` on PostgreSQL 18, regenerate `contracts/openapi.json` (`cargo xtask openapi --write`) and `apps/web/src/lib/api/contract.ts` (`pnpm --filter web run api:types`), register every new route in `crates/server/tests/organization_boundary_round2/` and `crates/server/tests/api/visibility.rs`, and preserve `+0 B` pre-auth boot bundle growth.
3. Verification & Reactive Monitoring: Run `cargo xtask check` (9/9, zero exceptions), isolated-port PostgreSQL 18 `cargo xtask test`, and `pnpm --filter web run check`, `pnpm --filter web run test`, `pnpm --filter web run build` + `env -u DISPLAY -u WAYLAND_DISPLAY` Playwright checks. Keep reactive background monitoring armed (`watch-events.sh < /dev/null`) instead of polling.
4. 3-Way PR Gate & Immediate Cleanup: Before merging any PR to `origin/master`, require (a) a context-isolated R1 Blue-Team review in a fresh `review-<slug>` worktree against its own PostgreSQL 18 container, (b) `@codex review` and `CodeRabbit` triage (log non-blocking design opinions as issues rather than stalling merges beyond two review rounds), and (c) GitHub Actions `ci-done == SUCCESS`. Immediately release dispatches and remove merged feature and `review-<slug>` worktrees, branches, and test Docker containers.

Wave 23 as it stands (confirm priorities before dispatching):
- In flight: 23-1A (slop diet and measured runtime optimization, Rust and PostgreSQL 18) and 23-1B (the same for `apps/web/`).
- 23A — Board automations: rules on a board that act when a card changes (status, assignee, due date), run in the card's transaction behind `org_wall`.
- 23B — Organization webhooks: in review as a stack, `fvoci/org-webhooks-t1` (server, store, contract; merge first) then `fvoci/org-webhooks-t2` (web). Inventory in section 4, limits in section 5.
- 23C — Durable PostgreSQL mail outbox: move the in-memory mail queue into a table drained under the server lock, so a restart loses no mail; with it Docker log rotation, the JSON log default in compose, the client-address setting and the mail area's hand-written hex encoders.
- Diet & Perf sweep every three waves: 26-1, then 29-1.
```

**Matching `/goal` Spec (Mode A):**

```text
/goal Coordinate pre-launch Wave 22x+ on fvoci from clean origin/master using conflict-isolated ORCA worktrees, squashing schema changes cleanly into 0001_baseline.sql, monitoring reactively via watch-events.sh, and merging each PR only after cargo xtask check 9/9, isolated PG18 tests, context-isolated R1 Blue-Team review, Codex/CodeRabbit triage, and GitHub ci-done == SUCCESS with immediate worktree and container cleanup.
```

---

### 6.2 Mode B — Post-Launch Production Evolution (`0002+` Forward-Only, Zero-Downtime)

> **When to use**: Resuming development **after** a live production database is serving real users. From this point onward, `0001_baseline.sql` is immutable forever.

**Coordinator Kickoff Prompt (copy and paste):**

```text
This codebase is yours: what it's for and how it's built are your call, and you'll keep building on it.

You are cold-starting as the fvoci coordinator session in Mode B (Post-Launch Production Evolution — Strict Forward-Only Migrations). First read `HANDOFF.md`, `docs/handoff.md`, `apps/web/docs/handoff.md`, `docs/configuration.md`, and `AGENTS.md`, then verify clean `origin/master` and inspect `crates/store/src/schema/steps.rs` and `crates/store/schema/postgres/`.

NON-NEGOTIABLE POST-LAUNCH INVARIANTS:
1. Permanent `0001_baseline.sql` Lock (Squash Authority Revoked): NEVER modify `crates/store/schema/postgres/0001_baseline.sql` or any previously shipped migration file by even a single byte — live databases validate `_sqlx_migrations` checksums and refuse startup on any mismatch.
2. Strict `0002+` Forward-Only Migrations & Zero-Data-Loss Evolution:
   - Add every schema change as a new numbered forward-only SQL file (`crates/store/schema/postgres/0002_<slug>.sql`, `0003_...`) registered in `crates/store/src/schema/steps.rs` (`STEPS`).
   - Any migration touching organization-scoped rows must begin with `SELECT set_config('fvoci.system', 'on', true);` as its first non-comment line (verified by `schema.rs` tests).
   - Every new tenant table must define composite `(org_id, ...)` foreign keys, leading-column FK indexes (`foreign_key_indexes.rs`), and both `ENABLE` and `FORCE ROW LEVEL SECURITY` (`org_wall` reading `current_setting('fvoci.org', true)`).
   - Follow expand-then-contract discipline: add nullable or defaulted columns first, keep stored JSONB and wire API decoding backward-compatible across at least one release for existing rows and clients, avoid long table locks on hot tables (`blocks`, `containers`, `sessions`), and never drop live columns or tables in the same release that introduces their replacement.
   - Verify every migration upgrades cleanly from the prior shipped schema snapshot (`fvoci-server --migrate --check` and `--migrate`), passes PostgreSQL 17, 18, and 19 store suites + `.github/scripts/sqlx-prepare.sh`, and remains compatible with `docker/backup.sh`, `docker/update.sh`, and `docker/restore.sh` (including `docker/offsite.sh restore-files` for S3/R2 storage).
3. Retained Engineering, Security & Release Gates:
   - Maintain conflict-isolated ORCA worktrees off `origin/master`, exact ownership prompt opener, `.agents/skills/` pre-read, `< /dev/null` on every `orca-ide` call, `env -u DISPLAY -u WAYLAND_DISPLAY` on Playwright, reactive `watch-events.sh < /dev/null` monitoring, zero length/lint exceptions (`cargo xtask check` 9/9, `pnpm --filter web run check`), `organization_boundary_round2` + `tests/api/visibility.rs` route registration, and omit co-author trailers.
   - Require context-isolated R1 Blue-Team verification (`review-<slug>` on dedicated PG18 container testing upgrade-from-previous-schema + RLS boundary probes), `@codex review`, `CodeRabbit`, and GitHub Actions `ci-done == SUCCESS` before merging any PR, followed by immediate worktree, branch, and container cleanup.

Start by auditing current `origin/master` HEAD, the latest deployed migration step in `crates/store/src/schema/steps.rs`, and open production issues, then present a backward-compatible release plan before spawning any implementation worktrees.
```

**Matching `/goal` Spec (Mode B):**

```text
/goal Coordinate post-launch fvoci production evolution from origin/master with 0001_baseline.sql permanently locked, enforcing strict 0002+ forward-only backward-compatible migrations, expand-then-contract zero-data-loss discipline, PG 17/18/19 upgrade and backup/restore compatibility, isolated ORCA worktrees, watch-events.sh reactive monitoring, and 3-way Blue-Team/Codex/CodeRabbit + ci-done == SUCCESS verification on every PR.
```
