# FVOCI

FVOCI is a multi-tenant collaborative workspace platform in one repository.
The repository contains a Rust server (`axum` and `sqlx`) and a Svelte 5 web app.
One OpenAPI contract connects the server and the web app.
One PostgreSQL 17–19 schema stores the server data.

We distribute FVOCI under the [MIT License](LICENSE).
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

## Workspace Features

### Boards and Work

- **Boards**: A board has kanban, table, gallery, calendar, Gantt, canvas, and map views. On large boards, the table, kanban, gallery, Gantt, and canvas views do not draw all the cards. They draw only the cards near the viewport and the cards kept for interactions, such as the card with the focus. We measure the table, kanban, Gantt, and canvas views on boards of about 5,000 cards.
- **My Work**: My Work shows the cards of a workspace on one page. It loads up to 40 boards and up to 10,000 cards. A workload strip counts the late cards, the cards of today, and the cards of the next 13 days. Users can filter the list by one of these days. The workload strip and the exports reflect the loaded cards.
- **My Work Bulk Changes**: Users can select up to 200 visible cards with the pointer or the keyboard. They can then set one due date, mark the cards as done, or assign the cards to themselves. One button puts a card in the plan of today, and a different button starts the focus timer. A CSV file (UTF-8 BOM) contains the filtered list. An iCalendar file (RFC 5545) contains the dated cards in that list.
- **Gantt**: The critical path shows the linked cards that move the end date when they are late. The other linked cards show their slack in days. Cards in a dependency loop stay out of this calculation. The chart has milestones and day, week, month, and quarter zoom levels. A baseline in the browser shows how far each end date moved. Users can save the chart as an SVG or CSV file.
- **Canvas**: The canvas view uses `@xyflow/svelte`, which the web app loads only when a user opens a canvas. A canvas holds cards, sticky notes, frames, shapes, arrows, and references to wiki pages and papers. Users can show the frames as slides and can move data in and out as JSON Canvas 1.0 files.
- **Board Insights**: Insights run in the browser and send no data. They show the age of the open cards and the group that waits the longest. Users can copy a Markdown report to the clipboard. They can also save the results as CSV or SVG files.
- **Automations**: The rule editor gives a notice when rules contradict, overlap, or wait for each other. A test on up to five cards shows each value before and after. The test changes no card.

### Study and Research

- **Courses and Online Lectures**: Users can paste a lecture list, make a numbered series, or start from a subject preset. The planner calculates the completion date from the playback speed (`0.75x` to `2.0x`), the review time, and a daily limit. The schedule tab shows the number of days before each exam. A preview shows each new date before the user moves the lectures. The app does not move late lectures automatically. Each learner can record a last position, such as `24:15`.
- **FSRS Flashcards**: A forecast shows the review load of the next 30 days and an estimate of recall. A separate list collects the cards that the user forgets again and again. Users can edit these cards in the list and practice them as a group. The deck also becomes a printable study sheet, or a cloze quiz with an answer key.
- **Reader**: The web reader keeps articles, feeds, and highlights. Users can filter highlights by color and by text, and can save a Markdown digest. The reader can make a wiki page or a journal entry from the selected highlights. It can also make question cards and cloze cards for FSRS. A diary is never a target.
- **Papers and Zotero**: The paper library supplies `[@citekey]` citations to cards, wiki pages, and journal revision (R&R) response letters. The plugin for Zotero 10 and 11 sends records in batches. A refused record does not stop the other records. A preview shows the changes before the sync.

### Knowledge and Records

- **Wiki and Knowledge Graph**: Wiki pages have backlinks, unlinked mentions, version history, and a full-screen slide presentation. The knowledge graph shows the links between boards, wikis, courses, and journals.
- **Journal**: Four templates start an experiment protocol, a daily research log, a literature summary, or a decision record. Users can filter the entries by text, tag, reference, or seal. The entries in view go out as a Markdown dossier or a CSV index.
- **Catalog**: A catalog collects places, books, films, and exhibitions. Its map can show near places as clusters. The annual recap filters the entries by score or region. Users can save the recap as an SVG or PNG poster.
- **Travel Planner and Trip Passport**: A trip has a day timeline, a route map, a budget, and expense settlement in 156 currencies. The Trip Passport is one HTML file with the itinerary and an optional budget. Users can print it or open it without a network. It lists vouchers and attachments by name only.
- **Document Studio**: The studio opens document attachments on a full page. It finds headings, estimates the number of A4 pages, and compares the text with a character or word goal.

### Goals and Habits

- **Goals**: The pace of a goal compares its progress with the elapsed time. A forecast gives the probable completion date from the check-ins of the last six weeks. Linked boards show the number of done and late cards. A check-in draft leaves private boards out, and the app posts it only when the user confirms it.
- **Routines**: Each routine shows its last 12 weeks, its current run, and its longest run. Users can put a routine in the plan of today or start the focus timer. They can save the records as a CSV file.

### Publication and Data Transfer

- **Public Sites**: A public wiki site has a search and a list of headings. Each page shows an estimate of the time to read it and has a Markdown copy button.
- **Forms and Appointments**: A form shows the number of required answers and keeps a draft in the browser tab for one hour. An appointment page shows each time in the time zones of the guest and the host. Hosts can save the appointments as a CSV or iCalendar file.
- **Migration Hub**: The hub examines an export from a different product before the import. A scorecard shows the format, the notices, and the matched authors. After the import, the hub gives a checklist and a Markdown or CSV report.

### Platform

- **AI Copilot**: The assistant answers from workspace documents and cites its sources. It also writes drafts of action items and flashcards. All drafts are selected at first. The app makes cards only after the user confirms the drafts.
- **Offline Copies**: The web app keeps recent wiki pages, trips, reader articles, and due flashcards in IndexedDB (`idb`). An open tab can show these copies when the network is not available. Flashcard ratings wait in a queue, and the app sends them in sequence after reconnection.
- **Built-in MCP Server**: `POST /api/v1/mcp` gives AI agents 66 tools (45 read tools and 21 write tools). Personal API tokens set the workspaces and the scope that an agent can use.

## Key Invariants

- **PostgreSQL 17–19 and RLS**: Each database uses a single-writer advisory lock. Superuser `--migrate` creates tables, and the runtime server isolates tenants with PostgreSQL RLS.
- **Personal Space and Diary Isolation**: Diary stays isolated from organization admins, `/admin`, webhooks, AI, MCP/API tokens, offline copies, and external geo proxies. Personal Space stays isolated from organization admins, `/admin`, webhooks, AI, offline copies, and external geo proxies (except per-trip opt-in `trip_settings.allow_external_geo`, default `false`). The owner's own API and MCP tokens can access Personal Space workspaces (only diaries are excluded).
- **In-Database Search and Optional Hybrid RAG**: Full-text search runs in PostgreSQL 17–19 with `crates/analyzer` and `pgvector`. Optional semantic search uses a two-lane `BAAI/bge-m3` service (`deploy/oci-embed/README.md`), organization BYOK keys, or a private OpenAI-compatible endpoint.
- **AI Providers and OpenCode Rule**: Organizations can select `anthropic`, `openai`, `gemini`, `openrouter`, `openai_compatible`, or `opencode` with AES-256-GCM sealed BYOK keys. The server refuses `opencode.ai` as its default provider. Only the instance organization or an organization with an operator-recorded written approval in `/admin` can use `opencode`.
- **Standalone OCR Lane**: `fvoci-ocr-lane` (`crates/ocr-lane`, `docker/ocr-lane/Dockerfile`) reads scanned Korean, Japanese, and Chinese pages. It is meant to run on an internal Docker network without an outside route (`docker network create --internal`). The main server does not call this lane yet.
- **Entitlements (`entitlements = off | on`)**: The default `"off"` leaves all quotas unlimited and enables every `can_*` capability. Under `"on"`, the 6-tier (`free`, `edu`, `edu_pro`, `team`, `team_pro`, `enterprise`) plus `flat`/`per_seat` schema enforces quotas and capability gates. When `can_edit_hwp_studio` is `false`, HWP/HWPX files open in read-only preview mode, and edit operations return `403 plan_limit`.
- **Documents, Studios, and Exports**: Sandboxed viewers render PDF, DOCX, PPTX, HWP, and HWPX (`FVOCI_ALLOW_HWP_VIEWER`) in the browser. `DocumentStudio`, lazy `rhwp-studio`, and `AcademicRnrStudio` publish versions only on explicit Save (`DocumentStudio` keeps bounded browser-local drafts in `localStorage` for eligible shared-workspace documents, never for Personal Space or Diary). Server and web CSV exports apply a UTF-8 BOM (`EF BB BF`), formula neutralization, and RFC 6266/8187 `Content-Disposition`.
- **HTTP Compression and Traefik HTTPS `:443`**: `apps/web`, `crates/server`, and `docker/traefik/` support `zstd`, `br` (Brotli), and `gzip` (`zstd` -> `br` -> `gzip` priority). Production has three setups. With `--profile proxy`, the Compose stack runs a pinned Traefik v3 and publishes TCP `:443`. If the host already has a Traefik (`docker/traefik/host-dynamic/`), the host Traefik receives `:443`, and the stack does not publish it. With `--profile tunnel`, `cloudflared` opens an outbound tunnel to Cloudflare and publishes no host port.
- **File Length Limits**: In `crates/` and `xtask/`, `cargo xtask check` measures the Rust files. A production file has a maximum of 500 lines, and a test file has a maximum of 1,000 lines. Generated files are not an exception. In `apps/web/src/`, the web `check` command measures the TypeScript, JavaScript, and Svelte files. The maximum is 500 lines, and generated files are the only exceptions.
- **R2 Multipart Lifecycle Check**: For Cloudflare R2 buckets, make sure that an active lifecycle rule aborts incomplete multipart uploads after 7 days (behind the server's abort of unowned multipart uploads older than 24 h). Examine the bucket with `wrangler r2 bucket lifecycle list <bucket>` (Cloudflare R2 docs, verified `2026-12-08`). Do not run a lifecycle update command to examine rules, because an update replaces every rule on the bucket.

## Quick Start and Verification

Install these prerequisites before you run commands: Rust `1.100+`, Docker, Node `26`, `pnpm@12.29.0`, `cargo-deny`, and Playwright (`chromium`, `webkit`).

Run the workspace verification commands from the repository root:

```bash
pnpm install --frozen-lockfile
cargo xtask check          # 12 steps: fmt, clippy, unit tests, docs, names, secrets, layers, lengths, ratchet, OpenAPI, zotero, cargo-deny
cargo xtask test           # Rust + PostgreSQL 18 + S3 integration suite
pnpm --filter web run check
pnpm --filter web run test
pnpm --filter web run build
pnpm --filter web run e2e
```

To deploy with Docker Compose, copy `docker/.env.example` to `docker/.env` once:

```bash
cp docker/.env.example docker/.env
```

Edit `docker/.env` and set the four required secrets (`POSTGRES_PASSWORD`, `FVOCI_DB_PASSWORD`, `FVOCI_SECRET_KEY`, and `FVOCI_METRICS_TOKEN`). Refer to `docker/.env.example` and [docs/configuration.md](docs/configuration.md) for all required variables.
Then start the stack (add `--profile proxy` on a dedicated host to include Traefik v3 on HTTPS `:443`):

```bash
docker compose -f docker/compose.yaml up -d --wait
```

## Documentation

- [docs/configuration.md](docs/configuration.md) — Configuration keys, environment variables, Docker operations, and entitlements matrix (test-verified against `crates/server/src/config.rs`).
- [docs/fvoci-cdn.md](docs/fvoci-cdn.md) — Traefik v3 (`:443`), `zstd`/`br`/`gzip`, CloudFront, and Cloudflare CDN/WAF/Tunnel setup.
- [contracts/websocket.md](contracts/websocket.md) — WebSocket protocol reference.
- [deploy/oci-embed/README.md](deploy/oci-embed/README.md) — Setup of the optional two-lane `BAAI/bge-m3` vector service on OCI Ampere A1 arm64.
- [LICENSE](LICENSE) and [NOTICE](NOTICE) — MIT license and generated third-party notices.
