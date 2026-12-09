# fvoci Maintainer Handoff & Release Runbook

> **Snapshot**: `2026-12-07`  
> **Companion guides**: [README.md](README.md) (project overview & quickstart), [docs/handoff.md](docs/handoff.md) (server development guide), [apps/web/docs/handoff.md](apps/web/docs/handoff.md) (web tooling & ports), [docs/configuration.md](docs/configuration.md) (authoritative key/env table, test-verified against `crates/server/src/config.rs`), [docs/fvoci-cdn.md](docs/fvoci-cdn.md) (reverse proxy, Amazon CloudFront & Cloudflare CDN/WAF/Tunnel rules).

---

## 1. Architecture Map (Server Crates, Contracts & Svelte 5 Web App)

`fvoci` is a single-repository multi-tenant SaaS workspace platform: a Rust server and a Svelte 5 web app on one default branch (`master`) and one generated API contract. Versions are in `Cargo.toml` and `apps/web/package.json`.

### 1.1 Rust Workspace (`Cargo.toml`)

| Crate / Directory | Role & Architectural Boundaries |
|---|---|
| `crates/model` (`fvoci-model`) | Pure domain types and validation (`Refusals`), the rich-text `Body` schema and sanitization, card properties, board forms, CSV formula hardening. No I/O, no database or HTTP. |
| `crates/store` (`fvoci-store`) | PostgreSQL 17–19 persistence (`sqlx`, offline `.sqlx/`), the baseline and migration runner, tenant-scoped `Scope` (`SET LOCAL fvoci.org`), cross-org directory lookups (`directory/`), object storage (local disk, S3/R2), `REPEATABLE READ READ ONLY` snapshot reads. |
| `crates/collab` (`fvoci-collab`) | Yjs body engine. Untrusted binary updates are pre-scanned (`scan.rs`) and decoded in child worker processes with no database, socket or file access. |
| `crates/webdav` (`fvoci-webdav`) | WebDAV as RFC 4918, 4331 and 5689 write it, without input or output: methods, `Depth`/`Overwrite`/`Timeout`/`Lock-Token`, the `If` header, `<D:href>`, NFC + Windows-safe `DavSegment` (`CleanFilename` boundary), and bounded `quick-xml` request/response codecs. One reader refuses document types, deep or large bodies, and bodies whose values would hold more than eight times their cap once read; `PROPFIND` streams `<D:response>` elements one by one with a per-response cap (handling 100k+ members in constant memory), `MultiStatus::finish` consumes the writer into a `Result` with exact end-tag capacity reservation, and `lock_response` bounds shared-lock count and owner XML size. |
| `crates/server` (`fvoci-server`) | Axum HTTP + WebSocket API (`api/`), services and authorization (`app/`), session/OIDC/API token/MCP authentication, embedded templates (`assets/templates/`), search indexing, mail, AI and geo proxies, the `/metrics` listener and the Unix admin socket. |
| `xtask` | `cargo xtask check` (zero-exception static gate), `test` (containers), `openapi [--write]`, `docker`, `guards`. |
| `contracts/` | Generated `openapi.json`, the WebSocket protocol (`websocket.md`, `websocket.json`), conformance vectors (`*-vectors.json`). |

### 1.2 Svelte 5 Web App (`apps/web/`)

- `src/lib/api/contract.ts` is generated from `contracts/openapi.json` (`pnpm --filter web run api:types`).
- Pre-auth routes (`/login`, `/register`, `/shared/...`, `/forms/...`) stay small through chunk isolation (`tools/build/chunk-isolation.ts`, `LAZY_FEATURES`); studios, charts, viewers and the signed-in workspace load on demand.
- Screens are the feature modules of `src/lib/features/`; the layers and their rules are `src/lib/README.md`. The browser-local studios (`document-studio`, `academic`, `filing-compare`, `academic-rnr`) keep files in memory until the user saves.

---

## 2. PostgreSQL 18 Baseline Schema (`0001_baseline.sql`)

All database state starts from one baseline migration, `crates/store/schema/postgres/0001_baseline.sql`, while the database is pre-launch. PostgreSQL 17, 18 and 19 are supported (16 and older are refused at startup; SQLite is refused before touching disk). The store's tests read the schema from the catalog: every organization table behind `org_wall`, keys that begin with `org_id`, an index per foreign key, the role's flags (`crates/store/tests/store/`); `cargo xtask check` holds the migrations against `STEPS`.


### 2.1 Role & Isolation Model

- **Two-role separation**: Superuser (`postgres`, table owner) runs `fvoci-server --migrate`. The runtime server connects as unprivileged role **`fvoci`** (`NOSUPERUSER NOBYPASSRLS`, DML privileges only). Even a compromised app process cannot disable RLS or alter policies.
- **Organization kinds**: `organizations.kind` is `'shared'` (collaborative organizations) or `'personal'` (`My Space`, strictly isolated from org admins and `/admin`).
- **Single-writer advisory lock**: Each `fvoci-server` process acquires a session-level PostgreSQL advisory lock on a dedicated connection outside the pool (requiring direct PostgreSQL or session-mode pooling — never transaction-mode PgBouncer).
- **PIPA immutable ledgers**: `operator_audit_log` (2-year retention), `admin_privilege_log` (3-year retention), `privacy_destruction_log` (3-year de-identified proof), and `user_consent_log` (policy version/timestamp/IP/UA).

---

## 3. Clean-Room Boot, Verification & Production Runbook

### 3.1 Clean-Room Local Bootstrap & Full Verification

Prerequisites: Rust `1.100+`, Docker (for the PostgreSQL 18 image with pgvector's `vector` available, `POSTGRES_IMAGE` in `xtask/src/containers/images.rs`, and S3 test containers), Node `26`, `pnpm@12.23.0`, Playwright browsers (`chromium`, `webkit`), `cargo-deny`, and `sqlx-cli` `0.9.1` (only for step 5: `cargo install sqlx-cli --version 0.9.1 --locked --no-default-features --features postgres,rustls`).

```bash
# 1. Verify clean-room PG18 0001_baseline.sql bootstrap from an empty database
docker run -d --name fvoci-pg-clean -e POSTGRES_PASSWORD=fvoci-test -e POSTGRES_DB=fvoci -p 127.0.0.1:15434:5432 \
  "$(sed -n "s/^POSTGRES_IMAGE='\(.*\)'$/\1/p" .github/scripts/test-services.sh)"
until docker exec fvoci-pg-clean pg_isready -h 127.0.0.1 -U postgres -d fvoci; do sleep 1; done
docker exec -i fvoci-pg-clean psql -U postgres -d fvoci -v ON_ERROR_STOP=1 < crates/store/schema/postgres/0001_baseline.sql
docker rm -f fvoci-pg-clean

# 2. Rust static gate (9/9 steps: fmt, clippy -D warnings, unit tests, doc, names/banned, layers, lengths, OpenAPI, cargo-deny)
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

Every PR and push to `master` runs the commands above; `.github/scripts/plan.sh` says what a run may skip, and `ci-done` must conclude `SUCCESS` before merge.


### 3.3 Production Docker Compose Deployment (`docker/compose.yaml`)

```bash
# 1. Configure secrets (never commit docker/.env)
cp docker/.env.example docker/.env
# Generate required secrets:
#   POSTGRES_PASSWORD      = openssl rand -hex 24
#   FVOCI_DB_PASSWORD      = openssl rand -hex 24
#   FVOCI_SECRET_KEY       = openssl rand -base64 32   (seals OIDC / BYOK keys; back up separately!)
#   FVOCI_SEARCH_PASSWORD  = openssl rand -hex 24
#   FVOCI_METRICS_TOKEN    = openssl rand -hex 32

# 2. Build & smoke-test full stack (server + web + PG18 + OpenSearch nori)
cargo xtask docker

# 3. Production boot with machine-sized Postgres override (see docs/configuration.md "PostgreSQL 컨테이너의 튜닝")
docker compose -f docker/compose.yaml -f override.yaml up -d --wait
# Optional profiles: --profile s3 (SeaweedFS), --profile mail (Mailpit),
#                    --profile tunnel (cloudflared), --profile observability (Prometheus on 127.0.0.1:9090)

# 4. Safe backup, offsite mirror (rclone), and zero-leak update
#    Local backup works out of the box; for `--offsite`, first copy `docker/offsite.conf.example`
#    to `~/.config/fvoci/offsite.conf` (`chmod 600`) and configure your destination bucket.
docker/backup.sh -f docker/compose.yaml -f override.yaml
# With `~/.config/fvoci/offsite.conf` configured:
# docker/backup.sh -f docker/compose.yaml -f override.yaml --offsite
# Before updating: place the release's updated `docker/` files and set `FVOCI_IMAGE`
# (and `FVOCI_SEARCH_IMAGE` if changed) in `docker/.env`; `--commit <sha>` verifies `/api/v1/ping` after pull/up.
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

### 3.4 Key Environment Variables & Secrets (`docs/configuration.md`)

Every key, its environment variable and default is in `docs/configuration.md` (its table is test-verified against `crates/server/src/config.rs`). `docker/compose.yaml` mounts every secret as a `/run/secrets/*` file, never a plain environment variable.

---

## 4. Shipped Capability Inventory

- **Identity, Multi-Tenancy & Security**:
  - Email-first login with auto-generated mutable `@handle`, Argon2id password hashing, optional email verification, password reset, email-change confirmation, 30-day grace account deletion with automatic hourly erasure & de-identification.
  - Organizations (`shared` + `personal`), Workspaces, Teams, Guests (scoped per-container invites & child links), OIDC SSO (with dual-provider migration grace window), scoped API tokens, and MCP server (`31` tools including Journal read/write; Diary excluded).
  - `/admin` SaaS operator console requiring Step-Up password confirmation + mandatory access reason logging into immutable PIPA ledgers (`operator_audit_log`, `admin_privilege_log`, `privacy_destruction_log`, `user_consent_log`), plus self-service JSON personal-data export.
  - **PIPA Art. 20 / 20-2 notices**: typed collection sources per account (`direct` / `oidc` / `invitation`, `users.origin*`) in `GET /api/v1/users/me/personal-data` (`collectionNotice`, Art. 37 pointer) and Account Settings → Privacy (`/?settings=privacy`); Art. 20 footer in member/guest invitation mail; opt-in yearly notice (`FVOCI_ANNUAL_PRIVACY_NOTICE`, sent only with `FVOCI_PRIVACY_NOTICE_PROVISION`; claimed in `user_privacy_notice_log` with its delivered or refused outcome, owed again a day after a claim whose message ended unsent; de-identified on erasure) and the admin socket's `POST /api/v1/admin/privacy-notices/send`.
- **Boards, Real-Time Collab & Analytics**:
  - 6 views (Kanban, Table, Gallery, Calendar with time-grid/DST handling, Gantt with cycle-safe auto-shift & milestones, Timeline) plus Map view (self-hosted same-origin `MapLibre GL JS` + `PMTiles` vector basemaps), card hierarchy, comments/versions, emoji reactions, activity history, favorites, bulk edits, quick/compound filters, CSV (UTF-8 BOM `EF BB BF` + formula neutralization + RFC 6266/8187 `Content-Disposition`), Markdown, and archive import/export.
  - Real-time collaborative card/page bodies via sandboxed Yjs worker processes + WebSocket presence & notifications, plus body version history and diff/restore.
  - **Atomic Board Snapshot**: `GET /api/v1/w/{workspaceId}/boards/{boardId}/snapshot` serves the complete board state in a single `REPEATABLE READ READ ONLY` transaction behind `org_wall` with `Sight::InWorkspace` guest visibility boundaries; a strong `ETag` (SHA-256 of the body and the reader) answers `If-None-Match` with `304` (`Cache-Control: private, no-cache`, `Vary: Cookie, Authorization`), and `users` is capped at `SNAPSHOT_USERS_MAX` (500, card-named people first) with `usersComplete: false` while the web reads the rest by id.
  - **Board Insights Studio**: Lazy-loaded analytics studio (KPIs, Bar/Donut, Assignee×Status workload, 6-bucket Deadline horizon, power-of-two rescaled numeric stats + R-7 IQR, drill-down view filtering, Markdown copy, standalone sRGB SVG export, read-only public `/shared/...` support).
  - **Public Intake Forms**: `board_forms` table in `0001_baseline.sql` with `org_wall` RLS and `board_forms_of_shared_boards` trigger; anonymous `/forms/{token}` intake creating board cards inside a single board-locked transaction, conditional fields, hidden defaults, OS CSPRNG uniform/balanced random assignment, constant-time token lookup, uniform `404`, `30/10m` per-IPv6-`/64` rate limit, `64 KiB` body cap, and stale-property pruning; consent pinned by `consentDigest` (SHA-256 of the text, `409 consent_changed` on mismatch, words kept per card in `board_form_consents` for admins via `getCardFormConsent`), the organization policy held `FOR SHARE` while a card is taken, the public read in one `REPEATABLE READ READ ONLY` snapshot, and a replaced select option refused as `unknown_option` so the page reads the form again keeping the other answers.
- **Formulas & Rollups**: `formula` and `rollup` card properties computed by one pure-Rust engine (`crates/model/src/formula/`, `computed/`): typed, deterministic, at most 16 levels and 128 nodes, `prop()` by unique name then id, cycles and unknown or ambiguous references refused when the board is saved (`400 computed_cycle` / `invalid_formula` / `invalid_rollup`). Rollups over sub-cards (count, completed %, sum, average, min, max) and over the reader's own finished time entries (logged, remaining, variance hours). Values come from `GET …/boards/{boardId}/computed` (not the snapshot), `POST …/formula-preview` tries a formula on the board's first 20 cards, and the same values go to the board CSV (blank for an error) and MCP `list_cards`.
- **Deadlines Anywhere on Earth & Office Hours**: a `date` property's `deadlineTzMode` (`local`/`utc`/`aoe`) turns a card's whole due day into the moment it ends (AoE = UTC−12), kept as `due_at` for today, reminders, rules and `.ics`, with `deadlineTzMode` on the `/today` item and `(AoE)`/`(UTC)` in the card's `.ics` summary; a course exam's `deadlineTzMode` does the same for its `.ics` event. `booking_pages`/`booking_slots` (`org_wall`, shared boards only by trigger): a member's weekly windows in a time zone, offered at `/book/{token}` (uniform `404`, `shared_reads`, `30/10m` per `/64`, `64 KiB`, constant-time token, `book` redacted from request logs), a claim stored with its card (made by nobody, due at the slot, given to the host through the board's first person property so their `.ics` and `/today` show it) and its `booking_confirmation` mail in one transaction under the board lock and the host's advisory turn (pages of one host on two boards serialize), overlapping slots of the host refused `409 slot_taken`, the partial unique index as backstop; the host cancels a slot or gives the page a new token.
- **Organization Webhooks**: an organization's administrators register up to 10 endpoints (`/api/v1/org/{orgId}/webhooks`, the organization or one workspace) for a closed set of events (`card.created`/`updated`/`deleted`, `comment.added`, `form.submitted`, `member.joined`/`left`) whose payloads are identifiers only. Each event is written to `webhook_deliveries` in the transaction of its write (an unsent `card.updated` coalesces; a batch notes its cards' changes in one statement), claimed `FOR UPDATE SKIP LOCKED` under a lease by the server holding the lock, fairly (16 posts at once, 2 to one endpoint, 4 to one organization's, the organization served the longest ago first, refilled as posts end), and POSTed as JSON with `fvoci-event-id` and `fvoci-signature: t=<unix>,v1=<hex HMAC-SHA256(secret, t "." body)>`, with a second `v1` by the replaced secret for a day after a rotation. The `whsec_` secret is shown once and sealed with `FVOCI_SECRET_KEY` (AES-256-GCM). Retries back off from 30 s to 6 h with jitter up to `webhook_max_attempts`; an endpoint is turned off after `webhook_disable_after_failures` failures in a row and its administrators are notified (`webhook_disabled`); while it is off its rows are due at no time, and turned on they are due at once. Settled deliveries are kept `webhook_retention_days` from when they settled, the rows of an endpoint that is off, which nothing settles, from when they were noted. A board, page or template copied whole posts nothing of what it brings. Administrators can rotate, test (one test pending at a time), read the paged log and redeliver one event (429 past 100 pending redeliveries in the organization; 409 for a test while another test is pending). Every outbound address goes through one guard (`crates/server/src/egress.rs`): public `https` only, the checked address pinned for the connection, redirects not followed, `webhook_allow_private_addresses` for development. Personal organizations and diaries produce no event. The web's Integrations → Webhooks section loads lazily on the organization screen.
- **Wikis, Knowledge Graph & Cross-Module Navigation**:
  - Hierarchical Wikis (depth up to 10, up to 5,000 pages, backlinks, page versions, Markdown/ZIP import/export), interactive Knowledge Graph & Canvas, Unified `⌘K` Search, and Workspace Entry / Today / Time tracking.
- **Vertical Modules & Personal Space**:
  - **Courses (`Course/Unit`)**: Lectures, studies, meetings, attendance/progress (participant-scoped), quizzes/exams (class averages disclosed only after close with `>= 5` participants), spaced reviews, and study time logs.
  - **Trips (`Trip`)**: Multi-day itineraries, multi-currency expense settlement, built-in vector maps + optional server-proxied Google Maps Platform (zero client IP/cookie forwarding).
  - **Personal Space (`My Space`), 3-Year `Diary`, & Chronological `Journal`**: Multi-volume personal diaries stay inside personal space with no external egress (excluded from org admins, `/admin`, `.ics` feeds, MCP/API tokens, webhooks, external AI, external map proxies, and public links). `Journal` (`ContainerKind::Journal`) works in both personal space and shared workspaces (`open` default, optional `private` invited-only) as a reverse-chronological multi-entry logbook with timestamps, tags, keyset pagination, workspace search, backlinks, knowledge graph, optional AI assist, MCP tools, optional read-only `/shared/{token}` links, and `can_seal_revisions` SHA-256 ELN revision sealing.
- **Organization Entitlements (`entitlements = off | on`)**:
  - Data-driven 6-tier model (`free`, `edu`, `edu_pro`, `team`, `team_pro`, `enterprise` in `entitlement_tiers`) with orthogonal `flat`/`per_seat` billing (`billing_mode`, `licensed_seats`), per-org operator overrides (`org_entitlements`, `/admin` Plans tab), and `403 plan_limit` enforcement when `FVOCI_ENTITLEMENTS=on` (unlimited when `off`).
  - Covers quotas (`max_members`, `max_storage_bytes`, `max_file_bytes`, `form_submissions_per_month`, `workspace_mail_per_month`, `trash_retention_days`, `max_api_tokens_per_member`, `max_org_webhooks`) and capabilities (`can_require_sso`, `can_hide_form_badge`, `can_export_audit_log`, `can_edit_hwp_studio`, `can_use_board_automations`, `can_use_org_webhooks`, embeddings/RAG/academic/enterprise gates), plus EDU self-verification, streaming JSONL audit export, and k-anonymous (`k >= 5`) `product_daily_stats`.
- **File Viewers, Lazy `rhwp-studio` & 4 Browser-Local Studios**:
  - Sandboxed in-browser preview for HWP/HWPX (`@rhwp/core 0.9.0`, toggleable via `FVOCI_ALLOW_HWP_VIEWER`), DOCX, PPTX, PDF, and images, with up to 50 file versions and plain-text version diffs.
  - Strictly lazy-chunked `vendor/rhwp-studio` HWP/HWPX web editor (`apps/web/tools/build/chunk-isolation.ts`, `{@attach}` + `AbortController` mount lifecycle, `$state.raw()` imperative handle, `ResizeObserver` & theme `MutationObserver` teardown, canonical design-token CSS variable sync, opaque-origin `sandbox="allow-scripts"` iframe), server-gated by `can_edit_hwp_studio` under `entitlements = on` with clean read-only preview fallback.
  - 4 dedicated zero-upload local studios (`DocumentStudio`, `AcademicStudio`, `FilingCompareStudio`, `AcademicRnrStudio`) running 100% in browser memory until the user explicitly saves to a board or wiki.
- **Permissive Licenses & Bilingual `ko`/`en` Parity**:
  - MIT project license with permissive-only Cargo and npm/pnpm dependencies enforced by `cargo deny check`, `about.toml`/`NOTICE`, and `apps/web/tools/licenses/policy.ts` (zero AGPL/GPL/LGPL in shipped artifacts), plus 100% `ko`/`en` i18n key parity (`apps/web/tools/i18n/check-keys.ts`).
- **Built-in AI Assistant**:
  - Card, wiki page, course unit, and journal entry summarization/drafting/checklists/self-check quizzes via operator key or org-level AES-256-GCM sealed BYOK (`Diary` excluded).
- **Mail Bounce/Complaint Suppression**: SES via SNS (`POST /api/v1/mail-events/sns`, SignatureVersion 1 & 2, region-pinned certificate fetch, configured topics only) and relay-signed OCI/Cloudflare events (`POST /api/v1/mail-events/signed`, HMAC-SHA256 ±5 min) feed a global keyed-digest suppression list the outbox's drain checks before every send (a listed recipient's message ends `suppressed`), with soft-bounce thresholds and `/admin` list/lookup/suppress/lift behind step-up + audited reason.
- **Durable Mail Outbox**: every message is one row of `mail_outbox` (global, no `org_wall`: recovery mail has no organization and the drain reads across all), inserted in the same transaction as its cause where the cause is the store's (signup and a registration by an invitation link, the address-change request, its notice and revert, due reminders, the yearly privacy notice with its ledger), drained by the server-lock holder with `FOR UPDATE SKIP LOCKED` claims and a 1 h lease (claims, link renewals, and pre-send checks ask the database for the lock's session, `ServerFence`, and the claim's `leased_by`, so a server that lost its lock or lease never overwrites a reclaimed link or sends anything more; its retry and every outcome but `sent` are written only under that mark), exponential backoff with jitter up to `mail_attempts` (default 8), recovery first (`email_changed` keeps recovery priority without the 15-minute expiry so its 7-day revert link delivers across outages) and per-organization shares of `mail_drain_concurrency`. One write-once outcome per row (`sent`/`refused`/`suppressed`/`given_up`/`withdrawn`, a trigger keeps it); bearer links are minted at each attempt or AES-256-GCM sealed (`mail-outbox/v1` from `FVOCI_SECRET_KEY`, required at startup whenever outbound mail is enabled; rotating the key makes queued sealed payloads `unreadable`), guest child links survive uncertain delivery timeouts and are reused on retry, and recipients go `mail_outbox_retention_days` (default 7) after the outcome (pruning runs on the lock holder even when outbound mail is disabled). Logs: `mail queued` with `mail_id` in the span of the request that queued it (released recovery work included), and every line of a sending in a span `mail{mail_id}`. Metrics: `fvoci_mail_outcomes_total{kind,outcome}`, `fvoci_mail_outbox_waiting{lane}`, `fvoci_mail_outbox_oldest_due_seconds{lane}` (alert `FvociMailOutboxBehind`).
- **WebDAV & Unified TUS over WebDAV (`crates/webdav`, `/dav/**`, `/api/v1/users/me/dav-tokens`)**:
  - RFC 4918 Class 1, 2, 3 (`OPTIONS`, `PROPFIND`, `PROPPATCH`, `MKCOL` + RFC 5689 extended `MKCOL`, `GET`, `HEAD`, `PUT`, `DELETE`, `COPY`, `MOVE`, `LOCK`, `UNLOCK`) + RFC 4331 `quota-available-bytes` / `quota-used-bytes` over personal (`/dav/personal/**`) and single-workspace (`/dav/w/{workspaceId}/**`) roots behind `org_wall` RLS (`dav_nodes`, `blobs`, `dav_props`, `dav_locks`, `dav_tokens`, `library_items` in `0001_baseline.sql`).
  - Per-device HTTP Basic tokens (`fvoci_dav_…`, SHA-256 constant-time lookup, scopes `dav` / `library_sync`, per-IP rate limiting, org integrations/entitlement gates, lazy Svelte 5 management UI in Account Settings with `+0 B` pre-auth boot growth). Request logs redact all path segments after `/dav/personal/` and `/dav/w/{workspaceId}/`.
  - Refcounted PG18 + S3/disk blob storage (`blobs`): `COPY` is O(1) (`refcount` increment, no S3 copy), 0-byte uploads commit without touching S3, `PUT`/`GET` stream in constant memory (1 GiB verified), `PROPFIND Depth: 1` streams chunked `207` responses (100k members verified in constant memory), NFC canonicalization via `CleanFilename`, strict Windows projection refusal (`400`), and Finder AppleDouble (`._*`, `.DS_Store`) quarantine from `library_items`.
  - Unified oCIS TUS v1.0.0 resumable uploads over WebDAV (`OPTIONS` `Tus-*` discovery, `POST` collection -> `Location` / immediate 0-byte commit, `HEAD`/`PATCH`/`DELETE` + `X-HTTP-Method-Override: PATCH`, strict `10 MiB` S3 multipart parts, lock `423` enforcement, expired lock/upload sweep). Official `litmus 0.18` compliance harness lives in `docker/litmus/` (`docker/litmus/run-litmus.sh` for `basic`, `copymove`, `props`, `locks`, `http`).
- **Logs**: compose caps the log of every service but `offsite`, which keeps none (`driver: none`): `logging: *logging`, `driver: local`, `FVOCI_LOG_MAX_SIZE` 20m × `FVOCI_LOG_MAX_FILE` 5 = 100 MB per container (xtask `every_compose_service_says_how_its_log_is_kept`), defaults `FVOCI_LOG_FORMAT=json`, and `log_client_address` (`full`/`hmac`/`off`) decides how a request line shows the client; retention guidance is `docs/configuration.md` "로그".

---

## 5. Known Operational Limits & Intentional Non-Goals

1. **Single-process writer per database**: Horizontal multi-replica server deployment against one PostgreSQL database is **not supported**. WebSocket fan-out, presence, rate limiters, the mail outbox's drain and its pace, pending upload tracking, and collaborative Yjs worker routing live in server memory and are guarded by the PostgreSQL session advisory lock. Deployments must stop the old container before starting the new one (`Recreate`, handled automatically by `docker/update.sh`).
2. **PostgreSQL 17–19 only (no SQLite, no down-migrations)**: SQLite and PG `<= 16` are intentionally rejected. Schema upgrades are forward-only; rollback after a schema change uses `docker/restore.sh` from the pre-update `pg_dump -Fc` backup.
3. **Mail is at least once, not exactly once**: a message the mail server took is sent again only if its outcome could not be written (written again 3 times over about 3.5 s, then its 1 h lease runs out), or if the server was killed, or lost its lock, between handing it to the mail server and writing the outcome (sent again by the next server); every kind is safe to receive twice (confirmation and address-change links replace the earlier link, and an older message of a registration's or an address change's link makes none over the link a newer one made: the row keeps the message that made its link, `token_mail_id`; password-reset attempts issue a fresh single-use link, all invalidated together when any one is consumed; the yearly notice's ledger keeps it to one a year otherwise). Messages whose cause is not a store transaction (password reset, invitations, resending a confirmation or address-change link) are inserted on their own after the request's checks: a crash between the two loses that one message, the same as an answer that never came. OCI Email Delivery and Cloudflare Email Service publish no signed webhook, so their bounces/complaints reach the suppression list only through an operator-run relay (OCI Function / Cloudflare Worker) signing the neutral HMAC format (`docs/configuration.md` "키: 메일의 반송과 수신 거부"); the list's address digests are keyed by `FVOCI_SECRET_KEY`, so rotating it orphans the list.
4. **Release binary stack traces**: `[profile.release]` compiles with `lto = "thin"`, `codegen-units = 1`, and `strip = "symbols"` (~57 MB binary). Panic logs retain message, file, and line number, but symbol backtraces contain addresses only.
5. **Public Intake Forms intentional boundaries**:
   - Anonymous submissions are capped at `64 KiB` JSON and `30` attempts per 10 minutes per IPv6 `/64` (or IPv4).
   - Forms deliberately do **not** accept file uploads, person/user pickers, or cross-board relation links, and are blocked on `personal` organizations, `Diary`, and board templates.
6. **Office-hours bookings**: free times are the host's other bookings only (no external calendar is read); a guest address holds at most 3 slots of a page to come, a host at most 10 pages; the confirmation carries no link back to the page, and a guest changes a booking by asking the host.
7. **Object storage without versioning (e.g., Cloudflare R2)**: Permanently deleted attachments are purged from object storage within 1 hour; point-in-time DB recovery requires running `docker/backup.sh --offsite` (`docker/offsite.sh` immutable file copy into a versioned secondary bucket with `>= 35`-day lifecycle).
8. **CDN / Reverse-Proxy requirements (`docs/fvoci-cdn.md`)**: Whether fronting with **Amazon CloudFront** or **Cloudflare CDN/WAF/Tunnel**, `/api/*` and `/ws` must disable caching and forward all viewer cookies/headers (`__Host-fvoci_session`, `Origin`), origin read timeout must be `>= 120s` for archive exports, WAF body-size rules must exempt 8 MiB chunked upload paths, and direct origin access must be firewalled.
9. **Browser / test coverage boundaries**: Automated E2E covers headless Chromium (desktop + mobile) and WebKit (Safari / iPhone / iPad viewports). Real physical mobile devices, Firefox, screen readers, Korean IME composition edge cases, and native Apple SwiftUI apps are outside the automated CI matrix.
10. **Webhook delivery is at-least-once**: a server that stops mid-post re-posts the claimed rows under the same `fvoci-event-id` once their lease (timeout + 60 s) is past, and a redelivery reuses it, so receivers dedupe on it and check the signature's `t` against a tolerance of their own. Order between events is not kept. Rotating the secret signs deliveries still owed with the new one, and for a day with the old one beside it; losing `FVOCI_SECRET_KEY` fails them (`secret_unreadable`) until each endpoint's secret is rotated. There are no MCP tools for webhooks (an administrator's setup, not an agent's).
11. **Pre-commercial sign-offs**: Before opening paid public SaaS registration, operators must populate corporate entity / CPO fields in legal policies, complete legal counsel review of PIPA/DPA/cross-border notices, verify font-metric redistribution licensing for `@rhwp/core` if shipping HWP editing commercially, and configure external billing/PG integration.

---

## 6. Next-Session Cold-Start Prompts

Use one of the two ready-to-paste coordinator kickoff prompts below (plus its matching `/goal` line) to cold-start a fresh coordinator session with zero context loss. **Choose Mode A only while the database is still pre-launch and disposable; switch permanently to Mode B the moment any live production database exists.**

### 6.1 Mode A — Pre-Launch Wave Resume (`22x+`, `0001_baseline.sql` Squash Permitted)

> **When to use**: Resuming autonomous feature and hardening waves (`22A`+) before commercial launch, while the single baseline schema `crates/store/schema/postgres/0001_baseline.sql` may still be squashed cleanly from scratch.

**Coordinator Kickoff Prompt (copy & paste):**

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

**Coordinator Kickoff Prompt (copy & paste):**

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
