# 서버 개발 안내

서버 코드는 저장소 루트(`crates/`, `xtask/`, `contracts/`, `docs/`)에 있고, 웹앱 코드는 `apps/web/`(`apps/web/docs/handoff.md` 참고)에 있습니다.

- **브랜치와 푸시**: 작업마다 `master`에서 브랜치를 만들어 PR로 합칩니다. 올린 커밋은 고쳐 쓰지 않고(`amend`, `rebase`, `reset`, 강제 푸시 없음) 새 커밋만 추가합니다. 유일한 예외는 `gh stack`이 스택을 rebase해 `--force-with-lease`로 올리는 경우입니다(`AGENTS.md`의 "CI와 스택" 참고).
- **설정 키 동기화**: 설정 키를 추가하거나 바꾸면 같은 커밋에서 `docs/configuration.md`를 함께 수정하십시오. `crates/server/src/config/tests.rs`가 문서·코드·예시 파일(`docker/fvoci/config.json`)의 일치를 검사합니다.
- **내장 템플릿**: 기본 템플릿은 `crates/server/assets/templates/`(해당 폴더의 `README.md` 참고)에서 수정합니다.

| 알고 싶은 것 | 위치 |
|---|---|
| API 계약 | `contracts/openapi.json`, WebSocket은 `contracts/websocket.md`·`contracts/websocket.json` |
| 설정 키 일람 | `docs/configuration.md` |
| CDN·리버스 프록시 구성 | `docs/fvoci-cdn.md` |
| 선택 OCI 임베딩 서비스 | `deploy/oci-embed/README.md` |
| 웹앱 구조와 날짜 모델 | `apps/web/docs/notes.md` |

## 1. 검증

외부 서비스 없이 정적 검사를 돌리거나 컨테이너 통합 시험을 실행하려면 아래 명령을 사용하십시오:

```bash
cargo xtask check    # 포맷, clippy, 단위 테스트, 문서, 이름, 비밀, 층, 길이, 길이 래칫, 계약, Zotero 플러그인 번들, 라이선스·권고 (외부 서비스 없음)
cargo xtask test     # 컨테이너 준비 → 워크스페이스 전체(PostgreSQL 18) → S3 저장소 테스트 (--s3은 S3만 실행)
cargo xtask openapi  # contracts/openapi.json 일치 확인 (--write로 갱신)
cargo xtask guards   # 꺼 둔 가드까지 포함해 check 가드 전체 출력
```

- `cargo xtask check`는 열두 단계(포맷, clippy, 단위 테스트, 문서, 이름, 비밀, 층, 길이, 길이 래칫, 계약, Zotero 플러그인 번들, 라이선스·권고) 모두 통과해야 합니다. 예외 목록은 두지 않으며, 규칙에 걸린 코드는 나누거나 옮겨서 해결하십시오.
- 요약에 `SKIP`이 뜨는 실행(`--skip-licenses`, `--s3`)과 `--part`·`--unit` 분할 실행은 전체 검증이 아닙니다.
- PostgreSQL·S3 컨테이너 이름과 포트를 바꾸는 방법은 `xtask/src/test.rs`와 `xtask/src/containers.rs` 머리 주석을 확인하십시오. 시험은 서버와 같은 비권한 역할(`fvoci`)로 붙습니다. `FVOCI_STORE_TEST_SUPERUSER_CONN_STRING`(슈퍼유저 또는 `BYPASSRLS`)은 그런 역할을 거절하는 시험과 표를 바꾸거나 지워 실패를 만드는 시험의 해당 문장만 사용합니다.
- 단계·빌드·단위별 소요 시간은 `target/xtask-times.jsonl`에 남습니다(`jq -s . target/xtask-times.jsonl`).

### 회귀 스냅샷 갱신 절차

회귀 스냅샷(`crates/server/tests/regression/golden/`)은 응답을 의도적으로 바꿨을 때만 갱신합니다.
2절의 PostgreSQL 컨테이너(`docker start fvoci-test-postgres`)와 `FVOCI_STORE_TEST_CONN_STRING`, `FVOCI_STORE_TEST_SUPERUSER_CONN_STRING`을 준비한 뒤 아래 순서대로 진행하십시오:

1. 먼저 비교 실행으로 차이를 확인하십시오: `cargo test -p fvoci-server --test regression`.
2. 변경을 의도한 경우에만 스냅샷을 기록하십시오: `FVOCI_REGRESSION_UPDATE=1 cargo test -p fvoci-server --test regression`(차이 유무와 관계없이 항상 통과하므로 검증이 아닙니다).
3. `git diff -- crates/server/tests/regression/golden`으로 바뀐 내용을 검토하십시오.
4. 환경 변수 없이 다시 실행해 결정성을 검증하십시오: `cargo xtask test --unit regression`.
5. 코드와 같은 커밋에 포함하고 변경 이유를 커밋 메시지에 적으십시오.

목록은 응답 순서 그대로 기록합니다.
새 목록 라우트를 추가하면 스토어 쿼리에 명시적 정렬을 넣고 `crates/store/tests/store/order.rs`에 테스트를 추가하십시오.
시각·ID·`requestId`는 자동 정규화되지만 문자열 본문은 정규화되지 않으므로 관찰 단계는 JSON으로 기록합니다.

### 계약 갱신 절차

`contracts/openapi.json`은 직접 손으로 편집하지 마십시오.
이 파일은 핸들러의 `#[utoipa::path]`, 문서 주석, 와이어 타입, `api/contract.rs` 표(`SCHEMAS`, `ORDERS`)에서 자동 생성합니다.
요청과 응답 모양이 다르면 `api/contract/bodies.rs`에 문서 전용 타입을 두고 해석 타입과의 일치를 직접 확인하십시오.
수정 뒤 `cargo xtask openapi --write`, `git diff contracts/`, `pnpm --filter web run api:types`를 실행해 같은 커밋에 넣으십시오.

### 스키마 수정 절차

마이그레이션 목록은 `crates/store/src/schema/steps.rs`의 `STEPS`이며 첫 번째 파일은 기준선(`crates/store/schema/postgres/0001_baseline.sql`)입니다.
파일과 `STEPS`의 일치와 트랜잭션 제약은 `cargo xtask check`가 검사하고, 조직 행을 수정하는 이주의 첫 줄(`fvoci.system`)은 `schema.rs` 테스트가 검사합니다.
테넌트 벽(`org_wall`), 외래 키, 색인은 `crates/store/tests/store/`가 카탈로그로 검사합니다.

- 이미 배포한 이주 파일은 수정하지 마십시오. 체크섬이 달라진 데이터베이스는 서버가 열지 않습니다.
- 스키마나 `checked_select!` 쿼리를 고치면 `.github/scripts/sqlx-prepare.sh`(sqlx-cli 0.9.1, PostgreSQL 18)로 `.sqlx/`를 다시 생성해 함께 올리십시오. CI가 PostgreSQL 17·19에서도 `--check`로 검증합니다.

### xtask 밖의 도구 명령

의존성을 바꿨거나 Docker 통합 스모크 시험이 필요하면 아래 명령을 실행하십시오:

```bash
target/tools/bin/cargo-about generate --manifest-path crates/server/Cargo.toml -o NOTICE about.hbs
cargo xtask docker   # 서버+웹앱 이미지 빌드 후 docker/compose.yaml 스모크 시험 (--push-plan으로 GHCR 계획 출력)
```

- 의존성을 바꾼 커밋마다 `NOTICE`를 다시 생성하십시오. `zstd-sys`의 C 라이브러리 BSD 고지는 `about.hbs`에 직접 적혀 있습니다.
- `cargo xtask check` 마지막 단계를 실행하려면 `cargo-deny`가 필요합니다: `CARGO_TARGET_DIR=$PWD/target/tools/build cargo install cargo-deny --locked --root $PWD/target/tools`.

## 2. 시험 컨테이너와 빌드

`cargo xtask test`는 시험 컨테이너 두 개를 자동으로 준비하고, 이를 쓰는 마지막 실행이 끝나면 멈춥니다.
사용자가 직접 띄운 컨테이너는 건드리지 않습니다.
아래 값은 모두 로컬 시험 전용입니다.

| 컨테이너 | 주소 | 접속 정보 |
|---|---|---|
| `fvoci-test-postgres` (pgvector 18 이미지, `xtask/src/containers/images.rs`의 `POSTGRES_IMAGE`) | `127.0.0.1:15434` | 역할 `fvoci`(`NOSUPERUSER NOBYPASSRLS`)와 슈퍼유저 `postgres`, 비밀번호 `fvoci-test`, DB `fvoci`: `postgres://fvoci:fvoci-test@localhost:15434/fvoci?sslmode=disable`, `postgres://postgres:fvoci-test@localhost:15434/fvoci?sslmode=disable` |
| `fvoci-test-s3` (S3 호환) | `127.0.0.1:18333` | 인증 없음, 버킷 `fvoci-test` |

- 여러 시험을 나란히 돌리려면 실행마다 `FVOCI_TEST_PG_CONTAINER`, `FVOCI_TEST_PG_PORT`, `FVOCI_TEST_S3_CONTAINER`, `FVOCI_TEST_S3_PORT`를 서로 다르게 지정하십시오.
- PostgreSQL 시험 컨테이너는 내구성을 끕니다. 기기가 비정상 종료된 뒤 컨테이너가 뜨지 않으면 삭제하십시오. 다음 실행이 새로 만듭니다.
- `/tmp`가 RAM 디스크인 기기에서는 빌드 산출물과 큰 임시 파일을 워크트리의 `target/` 아래에 두십시오.
- **빌드 프로필**: `[profile.dev]`는 `debug = "line-tables-only"`로 빌드 속도와 디스크 사용량을 줄이면서 줄 번호를 유지합니다. `[profile.release]`는 `lto = "thin"`, `codegen-units = 1`, `strip = "symbols"`로 서버 바이너리 크기를 약 57 MB까지 줄이며, 패닉 시 메시지와 파일·줄 번호는 남기고 심볼 백트레이스는 주소만 남깁니다.

## 3. 요청 한도와 404 불변식

- **413 응답 전 본문 비우기**: 클라이언트가 쓰는 중에 바로 413을 답하면 연결이 broken pipe로 끊길 수 있습니다. 거절한 본문은 최대 16 MiB·5초까지 읽어 버린 뒤 답하고(`api/limits.rs`의 `DISCARD_LIMIT`, `discard`), `Expect: 100-continue` 요청은 읽지 않습니다.
- **axum 추출기 한도 해제**: axum 기본 한도(2 MB)는 평문 413을 반환하므로 라우터 묶음마다(관리 소켓 포함) `DefaultBodyLimit::disable()`과 서버 한도 미들웨어를 함께 적용하십시오.
- **세션 검사 이전 한도 적용**: 한도 미들웨어는 세션 검사보다 먼저 실행합니다. 토큰 없는 요청은 64 KiB로 제한하고, 토큰이 있는 큰 요청은 세션을 먼저 확인해 없는 세션이면 본문을 읽지 않고 401을 반환합니다.
- **새 라우트의 가시성 등록**: 새 라우트를 추가하면 `crates/server/tests/api/visibility.rs` 표에 등록하십시오. 숨겨진 자원과 없는 자원의 응답은 상태 코드·오류 코드·문구까지 같아야 하며 문구에 요청 ID를 되풀이하지 않습니다.
- **ID 충돌 및 오류 전파 규칙**: 서버가 ID를 생성하며, ID를 임의로 지정한 요청은 존재 여부와 무관하게 같은 응답으로 거절합니다. 저장소 오류(`Err(_)`)는 "없음"이나 "권한 없음"으로 뭉개지 말고 그대로 전파하십시오(`App::container_access`는 `Result<Option<_>>`).
- **로그와 디코딩 규칙**: `AppError::context`는 서버 로그로만 보내고 클라이언트 메시지는 생성자에 적습니다. 객체 본문은 `decode_object`로 읽고, 배열 본문 라우트만 `decode_json`을 씁니다.

## 4. 웹앱과의 경계

- 웹앱 타입 파일 `apps/web/src/lib/api/contract.ts`는 `contracts/openapi.json`에서 생성하며 `pnpm --filter web run check`가 최신 여부를 검사합니다. WebSocket 계약은 `contracts/websocket.md`와 `contracts/websocket.json`에 있습니다.
- 상태를 바꾸는 요청은 기본 `fetch` 방식(`cors`)으로 보내십시오. 페이지가 `Referrer-Policy: no-referrer`이므로 `same-origin`, `no-cors`, 브라우저 폼 전송은 `Origin: null`이 되어 403으로 거절됩니다.
- API 경로 밖의 주소는 `/ws`, `/static/…`, 웹앱 화면뿐입니다. 준비 상태와 버전 확인도 `/api/v1/ready`, `/api/v1/ping` 경로에 있습니다.
