# 서버 설정

작성일: 2026-11-11 05:05 KST, 최종 수정일: 2026-12-31. 이 문서는 `fvoci-server`가 읽는 전체 설정을 정리합니다. 구현 코드는 `crates/server/src/config.rs`에 있습니다.

설정 키를 추가하거나 바꾸면 같은 커밋에서 이 문서를 함께 수정하십시오. `crates/server/src/config/tests.rs`의 `the_configuration_document_lists_every_key` 단위 시험이 아래 세 항목의 일치를 검사합니다:

- 코드가 받는 키와 아래 "키:" 표에 적힌 키가 일치하는지 확인합니다.
- 각 키의 기본값이 코드와 일치하는지 확인합니다.
- 환경 변수로 덮어쓸 수 있는 키 목록이 코드와 일치하는지 확인합니다.

## 읽는 법

서버는 설정을 세 곳에서 차례대로 읽습니다. 뒤에 읽은 값이 앞의 값을 덮어씁니다:

1. **설정 파일**: JSON 객체 하나입니다. 경로는 `--config` 인자로 지정하며 기본값은 `./config.json`입니다.
   - 키 이름은 표에 적힌 대소문자 그대로 일치해야 합니다(`server_url`과 `Server_URL`은 다른 키입니다). `file_storage_s3` 내부 키도 동일합니다.
   - 같은 키를 두 번 적으면 서버는 키 이름과 위치만 알리고 시작을 거절합니다. 값 자체는 출력하지 않습니다.
   - 알 수 없는 키가 있으면 서버는 시작 시 경고 한 줄에 이름만 기록하고 계속 시작합니다(`file_storage_s3` 내부는 `file_storage_s3.<키>`).
   - 값의 타입이 틀리면 서버는 시작을 거절합니다(`file_storage_s3`가 객체도 `null`도 아닌 경우 포함).
2. **환경 변수**: `FVOCI_` 뒤에 키 이름을 대문자로 이어 붙입니다(예: `FVOCI_SESSION_IDLE_DAYS`, `FVOCI_FILE_STORAGE_S3_BUCKET`). 표의 "환경 변수" 칸에 이름이 적힌 키만 덮어쓸 수 있습니다.
   - 숫자는 정수로 읽습니다.
   - 참·거짓 값은 `true`, `1`, `t`, `yes`, `on`을 참으로, `false`, `0`, `f`, `no`, `off`를 거짓으로 읽습니다.
   - 목록은 쉼표(`,`)로 나눕니다.
3. **명령줄 인자**: `--port`, `--database-kind`, `--database-connection` 세 가지를 받습니다("명령줄 인자" 절 참고). 빈 문자열이나 0은 무시합니다.

설정을 모두 읽은 뒤 서버가 값의 범위를 검사합니다. 허용 범위를 벗어난 값이 있으면 서버는 시작을 거절합니다. 표의 "기본값" 칸은 JSON 표기를 따르며, 키를 생략하면 해당 값을 적용합니다.

## 키: 서버의 주소와 화면

| 키 | 환경 변수 | 타입 | 기본값 | 뜻과 범위 |
|---|---|---|---|---|
| `server_url` | `FVOCI_SERVER_URL` | 문자열 | `"http://localhost:8000"` | 사용자가 서버에 닿는 주소입니다. 경로가 있으면 웹앱이 그 경로를 자기 주소의 기준으로 씁니다. 서버가 실제로 그 경로 아래에서 답하게 하는 것은 `FVOCI_BASE_PATH`(아래 "그 밖의 환경 변수")이므로 둘을 같게 줍니다. 경로를 떼어 넘기는 프록시 뒤라면 그 변수는 비워 둡니다. 출처 루트에서만 읽히는 `/robots.txt`(공개한 사이트 `/s/`와 그 페이지가 읽는 `/api/v1/public/sites/`·`/static/`만 `Allow`, 나머지는 `Disallow: /`)와 `/.well-known/security.txt`는 `FVOCI_BASE_PATH`가 있어도 언제나 서버의 출처 루트에서 답합니다(다른 앱과 한 출처를 나누는 프록시 뒤라면 프록시가 출처 루트를 맡고, FVOCI가 내주는 페이지의 `X-Robots-Tag: noindex, nofollow`가 색인을 막습니다. 색인을 허락한 사이트의 페이지만 `index, follow`입니다). 바꾸는 요청과 WebSocket이 받아들이는 출처(`Origin`)가 이 주소에서 나옵니다. `https://`로 시작하면 세션 쿠키가 `Secure`가 되고 이름이 `__Host-fvoci_session`이 됩니다. 출처로 읽을 수 없는 주소면 시작하지 않습니다 |
| `port` | `FVOCI_PORT` | 정수(1–65535) | `8000` | 들을 포트. 0이면 시작하지 않습니다 |
| `listen_loopback_only` | `FVOCI_LISTEN_LOOPBACK_ONLY` | 참·거짓 | `false` | 참이면 루프백(`localhost`)에서만 듣습니다. 거짓이면 모든 인터페이스(IPv6, 안 되면 IPv4)에서 듣습니다 |
| `serve_https` | `FVOCI_SERVE_HTTPS` | 참·거짓 | `false` | 참이면 서버가 직접 HTTPS를 엽니다. 인증서는 작업 디렉터리의 `./cert/cert.pem`과 `./cert/key.pem`입니다 |
| `web_app_path` | `FVOCI_WEB_APP_PATH` | 문자열 | `"./pack"` | 웹앱의 빌드 산출물이 든 디렉터리(`index.html`과 `static/`) |
| `allowed_origins` | `FVOCI_ALLOWED_ORIGINS` | 문자열 목록 | `[]` | `server_url`의 출처 말고도 바꾸는 요청과 WebSocket을 받아들일 출처. 개발할 때 웹앱을 다른 포트에서 띄우는 경우에 씁니다. 출처로 읽을 수 없는 값이 있으면 시작하지 않습니다 |
| `websocket_ping_seconds` | `FVOCI_WEBSOCKET_PING_SECONDS` | 정수(1–59) | `30` | WebSocket마다 Ping을 보내는 간격(초). 한가한 연결을 프록시가 끊지 않게 합니다. Ping마다 연결의 세션도 다시 보고 끝났으면 닫습니다. 브라우저의 Pong은 연결이 보낸 것으로 셉니다: 90초 동안 아무것도 보내지 않은 연결은 닫습니다(설정이 아닙니다. `contracts/websocket.md` 3절의 "죽은 연결"). 타이머가 멈춘 페이지도 느린 망에서 그 안에 Pong을 돌려보내도록 30초를 남겨 59초까지만 받습니다. 0이거나 60 이상이면 시작하지 않습니다 |
| `public_link_connections_per_container` | `FVOCI_PUBLIC_LINK_CONNECTIONS_PER_CONTAINER` | 정수(1 이상) | `200` | 공개 링크로 한 보드나 위키를 함께 읽는 연결의 수. 링크의 읽기 토큰으로 블록을 따라가거나(`subscribeBlocks`) 그 토큰으로 방문을 알리는(`setPresence`) 연결을 하나로 셉니다(로그인한 사람의 연결도 링크로 읽으면 셉니다). 다 찼으면 새 연결의 구독은 받지 않고 `blocksUnsubscribed`(`reason` `public link connections full`)로 알리며, 방문은 받지 않아 보드의 "익명 n명"에 세지 않습니다. 이미 읽는 연결과 보드의 구성원이 보통으로 여는 연결에는 닿지 않습니다. 0은 시작 오류입니다 |
| `public_link_connections_per_address` | `FVOCI_PUBLIC_LINK_CONNECTIONS_PER_ADDRESS` | 정수(1 이상) | `10` | 위의 연결 가운데 한 주소에서 오는 것의 수. IPv6 주소는 /64로 셉니다. 주소는 요청 로그와 로그인 제한이 쓰는 것입니다(`trusted_proxies` 뒤면 `X-Forwarded-For`). 넘으면 위와 같습니다. 0은 시작 오류입니다 |
| `compress_responses` | `FVOCI_COMPRESS_RESPONSES` | 참·거짓 | `true` | 참이면 API의 JSON 응답을 클라이언트의 `Accept-Encoding`에 따라 zstd, brotli, gzip으로 압축합니다(32바이트 미만과 오류 응답은 그대로). 압축하는 프록시나 CDN 뒤라면 거짓으로 둡니다. 내보내는 아카이브와 파일은 이것과 관계없이 압축하지 않습니다(길이를 그대로 보냅니다). 웹앱의 정적 파일은 빌드가 만든 `.zst`, `.br`, `.gz`를 고르므로 이것과 관계없습니다 |
| `security_contact` | `FVOCI_SECURITY_CONTACT` | 문자열 | `""` | `GET /.well-known/security.txt`(RFC 9116)의 `Contact`에 실을 보안 제보 연락처(`mailto:security@example.com`, `https://example.com/security`, `tel:+1-555-0100` 꼴). 비어 있으면 `/.well-known/security.txt`는 404입니다. 값이 있으면 `Expires`는 응답 시각 기준 180일 뒤(UTC RFC 3339)로 내고, `server_url`이 `https://`이면 출처 기준 `Canonical`을 함께 냅니다. 옛 경로 `/security.txt`는 언제나 404입니다. 위 세 스킴의 URI가 아니거나 공백·제어 문자가 있으면 시작하지 않습니다 |
| `terms_url` | `FVOCI_TERMS_URL` | 문자열 또는 `null` | `null` | 서비스의 이용약관이 있는 곳. `https://`로 시작하는 절대 URL(호스트가 있고 사용자 부분 `@`가 없습니다)이거나, 서버의 출처에서 `/` 하나로 시작하는 경로(`/terms`)입니다. 경로를 쓰면 그 문서는 앞단의 리버스 프록시나 CDN이 그 경로에 내도록 설정해야 합니다: `fvoci-server`는 API와 `/static/` 밖의 모든 경로에 웹앱의 `index.html`을 내므로, 그렇지 않으면 링크가 약관 대신 웹앱을 엽니다. 그렇게 둘 수 없으면 `https://` 절대 URL을 씁니다. `getClientConfig`의 `termsUrl`로 웹앱에 가고, 웹앱은 로그인·가입 화면 아래와 계정 설정에 새 탭으로 여는 링크를 둡니다. 이것이나 `privacy_url`이 있으면 가입(초대 링크로 하는 가입도)에 "만 14세 이상이며 약관에 동의합니다" 체크 상자가 붙고, 체크하지 않으면 웹앱이 가입을 보내지 않습니다(서버가 동의를 따로 받거나 적어 두지는 않습니다. 조직의 공급자로 처음 로그인해 생기는 계정도 이 화면을 지나지 않습니다). 비거나 `null`이면 링크도 체크 상자도 없습니다. RFC 3986이 URI에 허락하는 글자로만 씁니다: 공백·제어 문자·`\`가 있거나, 그 밖의 글자(한글 등)를 퍼센트 인코딩하지 않았거나, `http://`·`javascript:`·`data:` 같은 다른 스킴이거나, `//`로 시작하는(다른 사이트를 가리키는) 값이면 시작하지 않습니다 |
| `privacy_url` | `FVOCI_PRIVACY_URL` | 문자열 또는 `null` | `null` | 개인정보 처리방침이 있는 곳. 받는 값과 쓰임은 `terms_url`과 같습니다(`getClientConfig`의 `privacyUrl`). 처리방침에 적을 접속 기록과 메일 보낼함의 보존은 아래 "로그" |
| `annual_privacy_notice` | `FVOCI_ANNUAL_PRIVACY_NOTICE` | 참·거짓 | `false` | 개인정보 이용·제공 내역의 연 1회 통지(개인정보 보호법 제20조의2)를 서버가 스스로 보낼지 정합니다. `privacy_notice_provision`이 없으면 참이어도 보내지 않습니다(시작할 때 경고를 한 번 남깁니다). 참이면 서버가 돌 때와 그 뒤 5분마다 그해(UTC 달력 연도)의 통지를 받을 계정을 계정 표의 식별자 순으로 500개씩(한 번에 50,000개까지, 남은 것은 다음 번이 이어 읽습니다) 읽어, 계정마다 그해의 통지 기록을 남기고 같은 트랜잭션에서 그 메일을 보낼함에 넣습니다. 통지는 다른 모든 메일 다음 차례입니다(`mail_per_second`의 속도). 보낼함에 기다리는 통지가 1,000통이면 읽기를 멈추고 5분 뒤에 이어 읽으며, 모든 계정을 끝까지 읽은 뒤에는 하루 쉽니다. 기본값(`mail_per_second` 1)에서는 5분에 300통쯤, 하루 86,400통까지 보냅니다: 더 많이 보내려면 `mail_per_second`를 올립니다. 통지를 받는 계정은 쓰이고 있고(탈퇴 대기·삭제 중이 아닙니다), 처리 정지(제37조) 중이 아니며, 계정 자신의 주소가 있고 만든 지 365일이 지난 것입니다. 자신의 주소가 없는 계정(조직의 공급자(OIDC)가 만든 계정)에는 통지를 보내지 않습니다: 공급자가 준 주소로도 보내지 않고, 앱 안의 알림도 아직 없으며, 그 사람은 계정 설정의 개인정보 화면에서 같은 내용을 읽습니다. 기록에는 그 메일의 결과를 같은 트랜잭션에서 적습니다: 메일 서버가 받으면 전달됨, 받지 않겠다고 했거나(5xx) 주소가 억제 목록에 있으면 거절됨이고, 그해에는 다시 보내지 않습니다. 메일을 포기했거나 거두었으면(보내기 전에 주소가 바뀌었습니다) 기록은 결과 없이 남고, 맡은 때로부터 하루가 지난 뒤 그 계정을 읽는 스윕이 다시 맡습니다(늘 미루는 주소에도 하루에 한 번입니다). 메일이 보낼함에서 기다리는 동안은 다시 맡지 않습니다: 한 계정의 한 해 통지는 보낼함에 하나만 기다립니다. 통지 대상이고 억제 목록에 없는 주소에는 메일 서버가 받거나 받지 않겠다고 답할 때까지 다시 시도합니다. 이미 억제 목록에 있는 주소에는 발송을 시도하지 않고 그해의 거절로 적습니다. 두 번 갈 수 있는 것은 아래 메일 절의 세 경우(길이 받은 뒤 답을 잃음, 답과 결과를 적는 사이에 서버가 멈춤, 결과를 적는 것이 세 번 실패함)뿐입니다. 통지는 처리 목적, 처리하는 항목, 위탁·국외 이전(`privacy_url`), 제3자 제공(`privacy_notice_provision`), 그 계정의 수집 출처(조직은 개인정보를 받을 때의 이름으로), 언제든 읽는 계정 설정의 개인정보 화면(`server_url`의 `/?settings=privacy`), 처리 정지와 계정 삭제를 말합니다(계정의 언어, 정하지 않았으면 한국어와 영어 둘 다. 날짜는 UTC). 메일을 보내지 않는 서버(`mail_from` 없음)에서는 아무것도 하지 않습니다. 거짓이어도 관리 소켓의 `POST /api/v1/admin/privacy-notices/send`가 같은 일을 지금 한 번 합니다(본문 `{"after": …}`는 어느 계정 다음부터 읽을지, 없으면 처음부터. 답은 연도 `year`, 넣은 통지 수 `queued`, 모든 계정을 끝까지 읽었는지 `complete`(보낼함에 통지가 꽉 차 멈추었으면 거짓), 다음에 이어 읽을 곳 `nextAfter`입니다. `privacy_notice_provision`이 없으면 409): 정한 날에 보내려는 운영자는 `nextAfter`를 `after`로 넘겨 `complete`가 참이 될 때까지 부릅니다(보낼함이 차서 멈추었으면 조금 뒤에). 탈퇴한 계정이 지워지면 그 기록은 계정 대신 파기 기록과 같은 다이제스트를 이름으로 남습니다(기록은 적어도 3년 지나야 지울 수 있고, 서버는 지우지 않습니다) |
| `privacy_notice_provision` | `FVOCI_PRIVACY_NOTICE_PROVISION` | 문자열 또는 `null` | `null` | 연 1회 통지(`annual_privacy_notice`)가 개인정보의 제3자 제공에 대해 말하는 것. `none`이면 "제3자에게 제공한 개인정보가 없습니다"라고 쓰고, `https://` 절대 URL이나 서버의 출처에서 `/` 하나로 시작하는 경로(받는 값은 `terms_url`과 같습니다)이면 제공받은 자, 그 이용 목적과 제공한 항목을 적은 운영자의 기록으로 링크합니다. 비거나 `null`이면 통지를 보내지 않습니다: `annual_privacy_notice`가 참이면 시작할 때 그 까닭을 경고하고, 관리 소켓의 명령은 409로 답합니다. 그 밖의 값이면 시작하지 않습니다 |

## 키: 데이터베이스

하나의 데이터베이스에는 `fvoci-server` 프로세스 하나만 연결합니다.
WebSocket 알림, 로그인 제한, 열린 업로드 한도, 임시 업로드 조각(`tmp_path`)이 단일 서버 메모리와 로컬 경로에 있으므로 다중 복제본 동시 접속은 지원하지 않습니다.

- **서버 잠금(Advisory Lock)과 상실 시 차단**: 서버는 시작할 때 표가 든 스키마 해시를 키로 세션 단위 PostgreSQL advisory lock을 풀 밖의 전용 연결로 획득합니다. 다른 프로세스가 잠금을 쥐고 있으면 `server_lock_wait_seconds` 동안 0.25초마다 재시도한 뒤, 보유 중인 연결 정보(`application_name` `fvoci-server process <pid>`, 백엔드 PID, 연결 시각)를 출력하고 시작을 거절합니다. 서버는 5초마다 잠금을 확인하며, 전용 연결이 끊기거나 10초 안에 응답이 없으면 배경 작업을 멈추고 `GET /api/v1/ready`의 `database`를 `false`로 바꾼 뒤 종료합니다.
- **잠금 상실 뒤의 요청·메일·파일 삭제**: 일반 요청은 잠금 상실 인지(최대 15초)와 마무리(10초)를 합쳐 최대 약 25초 동안 계속 실행될 수 있습니다. 반면 메일은 보낼함 맡기·빌림 해제·발송 직전 문장에서 잠금 세션(백엔드 PID와 시작 시각)을 DB 안에서 직접 대조합니다. 따라서 잠금을 잃으면 새로 맡기와 새 발송을 즉시 차단합니다. 다만 그 전에 마지막 대조를 통과한 메일은 최대 `mail_drain_concurrency`통까지 전송을 마칠 수 있습니다. 파일 삭제는 잠금 상실을 인지한 뒤 객체 삭제 직전마다 잠금을 다시 확인해 추가 삭제를 중단합니다.
- **정상·비정상 종료**: 정상 종료 시 DB 연결 풀을 닫은 뒤 잠금을 해제합니다. 5초 안에 닫히지 않으면 스스로 놓지 않고 프로세스 종료와 함께 해제합니다. 앞선 서버 기기가 비정상 종료되면 PostgreSQL이 TCP keepalive(10초 뒤부터 5초마다 3회, 약 30초)로 연결을 끊습니다.
- **연결 풀러와 배포 방식**: 잠금 연결은 DB 세션을 단독으로 유지해야 합니다. PgBouncer 같은 풀러는 반드시 세션 모드로만 사용하십시오(트랜잭션 모드 불가). 새 서버가 준비된 뒤 옛 서버를 내리는 배포(Kubernetes 기본 Rolling Update)에서는 새 서버가 잠금을 얻지 못해 멈춥니다. 옛 서버를 먼저 내리십시오(`Recreate`).
- **2역할 분리(권장)**: 테이블 소유자(또는 슈퍼유저)가 `fvoci-server --migrate`로 스키마를 올립니다(소유자 역할의 구성원일 뿐인 역할은 소유자로 취급하지 않습니다). 런타임 서버는 표의 `SELECT`, `INSERT`, `UPDATE`, `DELETE`와 시퀀스 `USAGE`, `SELECT` 권한만 가진 비소유자 데이터베이스 역할로 접속해 PostgreSQL RLS를 적용합니다. 비소유자 역할은 기록된 마이그레이션이 서버와 일치할 때만 DDL 없이 열며, 빈 스키마나 밀린 마이그레이션이면 테이블 소유자로 `fvoci-server --migrate`를 먼저 실행하라고 알리며 시작을 거절합니다. 두 역할의 `database_connection`은 같은 스키마(`search_path`)를 가리켜야 하며, 첫 `--migrate` 전에 `ALTER DEFAULT PRIVILEGES FOR ROLE <이주 역할> IN SCHEMA <스키마> GRANT …`로 기본 권한을 부여하십시오.

스키마는 단일 기준선(`crates/store/schema/postgres/0001_baseline.sql`)에서 시작합니다.
데이터베이스에 기록된 기준선 체크섬이 다르면 서버는 시작을 거절합니다.
데이터베이스 엔진은 PostgreSQL만 지원합니다. `database_kind`가 `sqlite`이면 데이터베이스나 파일에 닿기 전에 거절하고, PostgreSQL 16 이하(`server_version_num < 170000`)이면 접속 뒤 버전 확인에서 시작을 거절합니다.

지원 버전은 **PostgreSQL 17, 18, 19**이며 CI가 변경마다 검증합니다(18 전체 시험, 17·19 스토어 통합 시험).
`docker/compose.yaml`은 `pgvector/pgvector` 18 이미지(`-pg18-trixie`)를 SHA-256 다이제스트로 고정해 사용합니다(`xtask/src/containers/images.rs`의 `POSTGRES_IMAGE`).
기준선 SQL이 `vector` 확장을 생성하므로 기본 `postgres` 이미지에서는 `extension "vector" is not available` 오류로 거절됩니다.
관리형 DB에서 이주 역할이 슈퍼유저가 아니면 DB 관리자가 미리 `CREATE EXTENSION vector`를 실행해 두십시오.
메이저 버전(17 → 18 → 19)마다 데이터 디렉터리 형식이 다릅니다. 메이저 버전을 올리려면 `docker/backup.sh`로 백업한 뒤 새 볼륨에 `docker/restore.sh`로 복원하거나 `pg_upgrade`를 실행하십시오.

| 키 | 환경 변수 | 타입 | 기본값 | 뜻과 범위 |
|---|---|---|---|---|
| `database_kind` | `FVOCI_DATABASE_KIND` | 문자열 | `"postgres"` | `postgres`만. 그 밖의 값(`sqlite`도)은 시작하지 않습니다(위) |
| `database_connection` | `FVOCI_DATABASE_CONNECTION` | 문자열 | `"postgres://fvoci@localhost:5432/fvoci"` | 데이터베이스에 닿는 곳. `postgres://사용자:비밀번호@호스트:포트/DB?sslmode=disable` 꼴의 URL이고, 붙일 수 있는 것은 `sslmode`, `sslrootcert`, `sslcert`, `sslkey`, `application_name`, `search_path`, `connect_timeout`(초)입니다. 그 밖의 꼴이나 붙인 것이면 시작하지 않습니다. 다른 테이블과 한 DB를 나눠 쓰려면 `search_path`로 이 서버만의 스키마를 줍니다. 비밀번호가 들어 있을 수 있어 로그에 남기지 않습니다 |
| `database_max_connections` | `FVOCI_DATABASE_MAX_CONNECTIONS` | 정수(1 이상) | `20` | 서버가 여는 데이터베이스 연결 풀의 최대 연결 수. 0이면 시작하지 않습니다 |
| `database_connect_attempts` | `FVOCI_DATABASE_CONNECT_ATTEMPTS` | 정수(0 이상) | `5` | 시작할 때 DB에 닿으려고 해 보는 횟수. 0이어도 한 번은 해 봅니다 |
| `server_lock_wait_seconds` | `FVOCI_SERVER_LOCK_WAIT_SECONDS` | 정수(0 이상) | `30` | 시작할 때 다른 프로세스가 쥔 서버 잠금(위)을 기다리는 시간(초). 지나면 시작을 거절합니다. 0이면 기다리지 않습니다. 재시작에서 앞선 서버가 내려가는 시간보다 길게 둡니다 |
| `org_creation` | `FVOCI_ORG_CREATION` | 문자열 | `"first_user_only"` | 서버가 조직을 하나만 둘지(`first_user_only`) 여럿을 받을지(`open`) 정합니다. 조직의 행은 PostgreSQL RLS가 갈라 둡니다. 서버가 붙는 DB 역할이 슈퍼유저이거나 RLS를 우회하는 권한을 가지면 RLS가 적용되지 않습니다: `open`이면 DB에 아무것도 만들기 전에 시작을 거부하고, `first_user_only`면 경고를 남기고 시작합니다. 그 밖의 값은 시작 오류입니다. 가입(`register`)이 이 값을 따릅니다: `first_user_only`에서는 첫 사용자만 가입해 조직을 시작하고 그 뒤의 사람은 초대 링크로만 들어옵니다(403 `invitation_required`). `open`에서는 가입하는 사람마다 새 조직을 시작합니다 |

`docker/compose.yaml` 설치의 백업·복원·갱신은 `docker/` 아래 세 스크립트로 수행합니다(상세 사용법은 각 스크립트 머리 주석 참고):

- **공통 검증**: 세 스크립트는 `docker compose`가 `.env`나 compose 파일에서 오류나 경고를 내면 아무것도 바꾸지 않고 중단합니다. `.env` 값에 `$` 문자를 넣으려면 `$$`로 쓰거나 작은따옴표로 감싸십시오. 다만 기존 설치에서 `$NAME` 부분이 빈 값으로 치환돼 있었다면 그 부분을 지우십시오. 그래야 이전에 적용된 값이 그대로 유지됩니다. `$$`나 따옴표로 바꾸면 유효 키·비밀번호가 달라져 기존 봉인 값을 열지 못할 수 있습니다.
- **`docker/backup.sh`**: DB(`pg_dump -Fc`), 로컬 파일 볼륨, `.env`와 compose 파일 사본을 소유자 전용 폴더(권한 `700`, 파일 `600`)에 저장합니다. `--keep-days`(기본 14일)보다 오래된 백업은 정리합니다. `file_storage`가 `s3`이면 DB만 백업하며 객체 사본은 `--offsite`로 함께 남깁니다.
- **`docker/restore.sh`**: 빈 DB와 빈 파일 볼륨에만 복원합니다. 기존 `fvoci` 컨테이너, 비어 있지 않은 DB·볼륨, 파일 저장소 방식 불일치, 알려진 `FVOCI_SECRET_KEY` 불일치는 아무것도 바꾸지 않고 항상 거절합니다. 다른 프로젝트 백업은 `--other-project`로, 키 해시가 기록되지 않은 백업만 `--key-not-checked`로 우회할 수 있습니다. 복원 후 `up`으로 스키마를 올리고 관리 소켓의 `files/reconcile`로 파일 기록을 대조합니다.
- **`docker/update.sh`**: 먼저 새 compose 파일과 `.env`를 검사합니다. 이어서 `pull` → 새 이미지의 `--migrate --check` → 백업 → `fvoci` 중지 → `up`(이주) 순서로 진행합니다. 끝으로 `/api/v1/ready`로 준비 상태를, `/api/v1/ping`으로 커밋을 확인합니다. 직전 이미지에는 `fvoci-server:before-update-<프로젝트>-<UTC 시각>` 태그를 남깁니다.

### PostgreSQL 컨테이너 튜닝

`docker/compose.yaml`의 `postgres`는 `default_toast_compression=lz4`, `wal_compression=zstd`, `shared_preload_libraries=pg_stat_statements`, `pg_stat_statements.track=top`, `idle_in_transaction_session_timeout=5min` 다섯 값만 고정합니다.
나머지는 PostgreSQL 18 기본값(`shared_buffers=128MB`, `work_mem=4MB`, `jit=on`)과 Docker 기본 `/dev/shm`(64 MiB)으로 뜹니다.
실서버에서는 호스트 사양에 맞춘 `override.yaml`을 저장소 밖에 두고 항상 `-f docker/compose.yaml -f override.yaml` 순서로 실행하십시오(`backup.sh`, `restore.sh`, `update.sh` 포함).
값을 바꿀 때마다 `fvoci` 컨테이너를 먼저 멈춘 뒤(`docker compose ... stop fvoci`) `up -d`를 실행하십시오.

4 vCPU, 24 GiB RAM, SSD 환경에서 `fvoci`와 PostgreSQL이 함께 도는 단일 서버용 `override.yaml` 예시입니다:

```yaml
services:
  postgres:
    shm_size: "2g"
    command: ["postgres",
      "-c", "max_connections=40",
      "-c", "shared_buffers=4GB",
      "-c", "effective_cache_size=16GB",
      "-c", "work_mem=32MB",
      "-c", "maintenance_work_mem=512MB",
      "-c", "wal_compression=zstd",
      "-c", "default_toast_compression=lz4",
      "-c", "shared_preload_libraries=pg_stat_statements",
      "-c", "pg_stat_statements.track=top",
      "-c", "idle_in_transaction_session_timeout=5min",
      "-c", "checkpoint_timeout=15min",
      "-c", "max_wal_size=4GB",
      "-c", "min_wal_size=512MB",
      "-c", "random_page_cost=1.1",
      "-c", "effective_io_concurrency=200",
      "-c", "maintenance_io_concurrency=200",
      "-c", "max_parallel_workers=4",
      "-c", "jit=off"]
```

- `shm_size: "2g"`: 병렬 질의 워커가 공유하는 메모리(`dynamic_shared_memory_type=posix`)를 `/dev/shm`에 확보합니다. `work_mem`을 올리면 함께 올리십시오(`shared_buffers`는 `mmap`을 쓰므로 포함하지 않습니다).
- `max_connections=40`(기본 100): `fvoci` 연결 풀(`database_max_connections=20`), 서버 잠금 연결 1개, 이주·백업·점검 연결, 슈퍼유저 예약(3개)을 합친 값입니다. `database_max_connections`를 올리면 같은 폭으로 늘리십시오.
- `shared_buffers=4GB`, `effective_cache_size=16GB`: 단일 호스트에서 `fvoci`(협업 워커와 형태소 분석기 사전 약 85 MB)와 OS 페이지 캐시가 메모리를 나누어 쓰므로 호스트 메모리의 약 17%를 할당합니다. 검색은 DB 내부에서 돌므로 별도 검색 서버 힙은 필요 없습니다. `wal_buffers`는 `-1` 자동 계산으로 16MB가 됩니다.
- `work_mem=32MB`, `maintenance_work_mem=512MB`: 정렬·해시 조인이 디스크 임시 파일로 넘치지 않도록 확보하고 색인 생성·`VACUUM` 속도를 높입니다. 임시 파일 유출 여부는 `pg_stat_database`의 `temp_files`와 `temp_bytes`로 확인하십시오.
- `wal_compression=zstd`, `default_toast_compression=lz4`, `shared_preload_libraries=pg_stat_statements`, `pg_stat_statements.track=top`, `idle_in_transaction_session_timeout=5min`: `override.yaml`의 `command`는 기본 `command`를 통째로 덮어쓰므로 `docker/compose.yaml`의 기본 다섯 값을 함께 적으십시오.
- `checkpoint_timeout=15min`, `max_wal_size=4GB`, `min_wal_size=512MB`: 체크포인트 간격을 넓혀 full-page write를 줄입니다(`checkpoint_completion_target` 기본값 0.9). `pg_stat_checkpointer`에서 `num_requested`가 `num_timed`보다 빠르게 늘면 `max_wal_size`를 키우십시오.
- `random_page_cost=1.1`, `effective_io_concurrency=200`, `maintenance_io_concurrency=200`: SSD 환경에서 색인 스캔을 선호하도록 조정합니다. HDD 환경에서는 기본값을 유지하십시오.
- `max_parallel_workers=4`(기본 8): 병렬 워커를 물리 코어 수에 맞춰 `fvoci` CPU 몫을 남깁니다. 논리 복제 런처 슬롯 1개를 고려해 `max_worker_processes`는 기본값 8을 유지하십시오.
- `jit=off`: 짧은 OLTP·RLS 질의에서 실행 시간보다 긴 LLVM 컴파일 지연을 없앱니다.

다른 사양의 호스트에서는 메모리 비율을 따르십시오: `shared_buffers` 15~25%, `effective_cache_size` 65~70%, `maintenance_work_mem` 약 2%, `work_mem × max_connections` 약 5%, `shm_size`는 `work_mem`의 약 60배입니다.
8 GiB는 `1536MB · 5GB · 128MB · 8MB · "512m"`, 16 GiB는 `3GB · 11GB · 256MB · 16MB · "1g"`, 64 GiB는 `12GB · 44GB · 1GB · 64MB · "4g"`로 맞춥니다.
코어 수에 따라 `max_parallel_workers`는 코어 수, `max_parallel_workers_per_gather`와 `max_parallel_maintenance_workers`는 그 절반(최대 4), `max_worker_processes`는 `max_parallel_workers + 1` 이상으로 두십시오.

위 기본값 비교는 PostgreSQL 18 이미지 기준입니다.
19 이미지는 `jit=off`와 `default_toast_compression=lz4`가 이미 기본값이며, 17 이미지는 `data_checksums=off`, `effective_io_concurrency=1`, `maintenance_io_concurrency=10`이 기본값입니다.
`override.yaml`의 18개 값은 17, 18, 19 모두에서 그대로 동작합니다.

PostgreSQL 17로 새 설치를 띄우거나 복원할 때는 `override.yaml`의 `postgres`에 `.github/scripts/test-services.sh`의 `POSTGRES_17_IMAGE`를 지정하고 `environment: { PGDATA: /var/lib/postgresql/17/docker }`를 반드시 함께 넣으십시오.
17 이미지는 `VOLUME /var/lib/postgresql/data`를 선언하므로 `PGDATA`를 지정하지 않으면 데이터가 익명 볼륨에 들어가 `down`이나 `rm` 뒤 사라질 수 있습니다.
볼륨 마운트를 `/var/lib/postgresql/data`로 바꾸지 마십시오. `roles` 서비스는 기본 18 이미지 그대로 두어도 17 서버에 역할을 정상 생성합니다.

## 키: 파일 저장소

| 키 | 환경 변수 | 타입 | 기본값 | 뜻과 범위 |
|---|---|---|---|---|
| `file_storage` | `FVOCI_FILE_STORAGE` | 문자열 | `"local"` | `local`(디스크) 또는 `s3`(S3와 S3 호환 저장소). 그 밖의 값이면 시작하지 않습니다 |
| `file_storage_path` | `FVOCI_FILE_STORAGE_PATH` | 문자열 | `"./files"` | `local`일 때 파일을 두는 디렉터리. 파일은 그 아래 `.tmp/writing`에 다 쓴 뒤 제자리로 옮깁니다(같은 파일시스템이라 원자적입니다. `tmp_path`와 상관없습니다). 이 DB의 서버만 씁니다: 관리 소켓의 파일 대조(`removeUnrecorded`)는 서버가 만드는 모양의 자리(`<조직>/<보드>/<비밀>`)에서 이 DB가 이름하지 않는 파일을 지웁니다. 준비 상태(`GET /api/v1/ready`)는 5초에 한 번까지 `<file_storage_path>/.fvoci-ready`를 같은 길로 써서 읽고 지워 보고, 디렉터리가 없으면 만듭니다 |
| `max_file_bytes` | `FVOCI_MAX_FILE_BYTES` | 정수(1 이상, 바이트) | `104857600` | 올릴 수 있는 파일의 가장 큰 크기(100 MiB). 0이나 음수는 시작 오류입니다(예전에는 0이 "한도 없음"이었습니다). `upload_part_bytes` × 10,000(S3 멀티파트의 부분 수 한도)을 넘어도 시작 오류입니다. 단일 요청(`uploadFile`)과 TUS v1.0.0 재개 업로드(`tusCreate`/`tusPatch`) 모두 유효 `max_file_bytes`(요금제와 서버 설정 중 더 작은 값)를 넘으면 413(`file_too_large`)으로 거절합니다 |
| `max_org_storage_bytes` | `FVOCI_MAX_ORG_STORAGE_BYTES` | 정수(`max_file_bytes` 이상, 바이트) | `53687091200` | 조직 하나가 저장할 수 있는 논리 파일·옛 판·열린 예약 바이트의 누적 상한(50 GiB, 휴지통 포함). 원자적 카운터(`org_storage`)로 검사하며 넘으면 507(`storage_full`, `limit`)으로 거절합니다. `max_file_bytes`보다 작으면 시작 오류입니다 |
| `file_storage_s3.access_key_id` | — | 문자열 | `""` | 액세스 키. **비워 두면 S3 클라이언트가 환경에서 자격을 읽습니다**(`AWS_ACCESS_KEY_ID`, `AWS_SECRET_ACCESS_KEY`, `AWS_SESSION_TOKEN` 등. 아래 "S3 구성 예시") |
| `file_storage_s3.secret_access_key` | — | 문자열 | `""` | 비밀 키. `access_key_id`가 있을 때만 씁니다. 로그에 남기지 않습니다 |
| `file_storage_s3.bucket` | `FVOCI_FILE_STORAGE_S3_BUCKET` | 문자열 | `""` | 버킷. `s3`이면 비어 있을 수 없습니다. 자격에는 읽고 쓰고 지우는 것 말고 버킷을 나열하는 권한(`s3:ListBucket`)도 있어야 합니다: 없는 파일을 물으면 그것 없이는 403이 오고, 준비 상태(`GET /api/v1/ready`)는 작은 파일(`<key_prefix>/.fvoci-ready`)을 써서 읽고 지워 봅니다(5초에 한 번까지). 그래서 자격은 그 키에도 쓰고 읽고 지울 수 있어야 합니다. 버전 관리가 켜진 버킷에서는 검사마다 그 키에 옛 판과 지움 표시가 쌓이므로, 그 키에 옛 판을 하루 뒤 지우는 수명 주기 규칙(NoncurrentVersionExpiration, ExpiredObjectDeleteMarker)을 겁니다. 또한 버전 관리를 켰다면 접두어 전체에도 `NoncurrentVersionExpiration`과 `ExpiredObjectDeleteMarker`를 함께 겁니다: 그러지 않으면 보드·조직·계정이 영구 삭제된 뒤에도 객체의 옛 판 바이트가 버킷에 남습니다 |
| `file_storage_s3.key_prefix` | `FVOCI_FILE_STORAGE_S3_KEY_PREFIX` | 문자열 | `""` | 모든 객체 키 앞에 붙는 접두어. 앞뒤의 `/`는 떼고 씁니다. 버킷의 이 접두어 아래는 이 DB의 서버만 씁니다(`file_storage_path`의 파일 대조와 같습니다) |
| `file_storage_s3.region` | `FVOCI_FILE_STORAGE_S3_REGION` | 문자열 | `""` | 버킷의 리전. 비우면 S3 클라이언트의 기본값입니다 |
| `file_storage_s3.endpoint` | `FVOCI_FILE_STORAGE_S3_ENDPOINT` | 문자열 | `""` | AWS가 아닌 S3 호환 저장소의 호스트(포트 포함, 스킴 없이). 있으면 경로 방식(`호스트/버킷/키`)으로 부릅니다. 비우면 AWS입니다 |
| `file_storage_s3.https` | `FVOCI_FILE_STORAGE_S3_HTTPS` | 참·거짓 | `false` | `endpoint`에 HTTPS로 접속할지 정합니다. 거짓이면 HTTP도 허락합니다 |
| `file_storage_s3.server_side_encryption` | `FVOCI_FILE_STORAGE_S3_SERVER_SIDE_ENCRYPTION` | 참·거짓 | `false` | 참이면 저장하는 객체에 서버 쪽 암호화(SSE-S3, `AES256`)를 청합니다(서명한 업로드도 그 헤더를 서명합니다). R2는 이 헤더를 받지 않고 모든 객체를 스스로 암호화하니 R2에서는 거짓으로 둡니다 |
| `file_storage_s3.timeout_ms` | `FVOCI_FILE_STORAGE_S3_TIMEOUT_MS` | 정수(밀리초) | `0` | S3 요청 하나의 시간 제한(연결부터 답의 마지막 바이트까지). 0 이하면 답의 첫 바이트와 이어지는 바이트를 30초씩 기다리고, 요청 하나는 한 시간까지 갑니다(움직이는 긴 내려받기는 끊지 않습니다). 어느 쪽이든 연결은 5초, 실패한 요청은 두 번까지 다시 보내되 처음 보낸 뒤 10초가 지나면 다시 보내지 않습니다. 4초 넘게 답이 없는 요청은 준비 검사가 버킷을 다시 확인하게 합니다 |
| `file_storage_s3.public_url` | `FVOCI_FILE_STORAGE_S3_PUBLIC_URL` | 문자열(URL) | `""` | 브라우저가 버킷에 닿는 주소. 객체의 키가 그 아래 경로가 됩니다(R2는 S3 API의 주소 `https://<ACCOUNT_ID>.r2.cloudflarestorage.com/<버킷>`: 서명한 URL은 사용자 지정 도메인에서 받지 않습니다). 있으면 웹 앱이 파일을 서버를 거치지 않고 버킷에 바로 올립니다(아래 "서명한 직접 업로드"). `https`(이 기기의 저장소면 `http`)의 절대 URL이어야 하고 사용자·쿼리·조각을 담을 수 없습니다. 비우면 모든 업로드가 서버를 거칩니다 |

**S3 구성 예시**: MinIO 같은 호환 저장소에 HTTP로 연결하는 설정입니다.

```json
{
  "file_storage": "s3",
  "file_storage_s3": {
    "bucket": "fvoci",
    "endpoint": "minio.internal:9000",
    "region": "us-east-1",
    "https": false,
    "key_prefix": "files"
  }
}
```

자격 증명은 설정 파일에 적지 말고 표준 `AWS_*` 환경 변수로 전달하십시오:

```sh
AWS_ACCESS_KEY_ID=… AWS_SECRET_ACCESS_KEY=… fvoci-server --config config.json
```

`file_storage_s3` 키 가운데 자격 증명(`access_key_id`, `secret_access_key`)을 제외한 항목은 `FVOCI_FILE_STORAGE_S3_<KEY>` 환경 변수로도 덮어쓸 수 있습니다.

**멀티파트 업로드 중단 수명 주기 규칙**: 청크 업로드(`createUpload`)는 S3 멀티파트 업로드로 처리합니다.
서버는 5분마다 만료 업로드를 정리하고, 시작 24시간이 지난 주인 없는 멀티파트 업로드를 중단합니다.
서버가 오래 멈추면 주인 없는 멀티파트 업로드가 버킷에 남아 저장 요금이 발생할 수 있습니다.
따라서 AWS S3 버킷에는 `AbortIncompleteMultipartUpload`(2일 권장) 규칙을 설정하십시오. 아래 명령은 기존 수명 주기 규칙이 없는 버킷용 예시입니다. 기존 규칙이 있으면 먼저 `aws s3api get-bucket-lifecycle-configuration --bucket <버킷>`으로 규칙을 조회해 병합한 뒤 적용하십시오:

```sh
aws s3api put-bucket-lifecycle-configuration --bucket <버킷> --lifecycle-configuration \
  '{"Rules":[{"ID":"abort-incomplete-uploads","Status":"Enabled","Filter":{},"AbortIncompleteMultipartUpload":{"DaysAfterInitiation":2}}]}'
```

Cloudflare R2 버킷에는 서버의 24시간 경과 주인 없는 멀티파트 중단 뒤 안전망으로 **7일 후 미완료 멀티파트 업로드 중단 규칙**이 기본 설정돼 있어야 합니다.
객체 읽기·쓰기용 R2 토큰은 수명 주기 규칙 조회 권한이 없으므로(403) 서버가 이를 자동 검사하지 않습니다.
버킷 관리 권한을 가진 계정에서 읽기 전용 명령 한 번으로 직접 확인하십시오([출처](https://developers.cloudflare.com/r2/buckets/object-lifecycles/), 2026-12-08 확인):

```sh
wrangler r2 bucket lifecycle list <bucket>
```

> **주의**: 버킷의 수명 주기 규칙을 확인할 때 수명 주기 갱신(update/set) 명령을 실행하지 마십시오. 갱신 명령은 기존 버킷의 모든 수명 주기 규칙을 새 정의로 덮어씁니다. 규칙을 새로 추가해야 할 때만 대시보드(Settings → Object lifecycle rules)나 `wrangler r2 bucket lifecycle add <bucket> abort-multipart-7d --abort-multipart-days 7`을 사용하십시오.

**서명한 직접 업로드 (`public_url`)**: `file_storage`가 `s3`이고 `public_url`을 설정하면 웹 앱이 브라우저에서 버킷으로 직접 업로드합니다(WebDAV, Zotero 플러그인, 아카이브 가져오기는 항상 서버 경유).
서버는 권한·파일 크기·조직 저장 용량·열린 업로드 한도를 검사한 뒤 5분간 유효한 서명 URL(`host`, `content-length`, `content-type`, `if-none-match: *`)을 발급합니다.
10 MiB를 넘는 파일은 멀티파트 부분마다 URL을 발급하고 최종 완료는 서버가 수행합니다.

업로드 완료 후 서버가 객체 길이와 내용을 한 번 읽어 SHA-256 다이제스트와 검색 텍스트를 기록합니다. 커밋 동시 한도(읽기 4개, 대기 포함 16개)를 넘으면 429 `uploads_busy`와 `Retry-After`로 답합니다.
취소되거나 1시간 안에 완료되지 않은 업로드는 서버가 객체와 멀티파트 세션을 정리하며, 24시간을 넘긴 미등록 멀티파트 업로드도 목록 조회 후 중단합니다.
앱 페이지의 `connect-src`에는 `public_url` 출처 하나만 추가됩니다.

서명한 직접 업로드를 쓰려면 버킷에 `server_url` 출처의 `PUT`만 허용하는 CORS 규칙을 설정하십시오(와일드카드 금지).
R2 대시보드의 Settings → CORS Policy → JSON 탭에 아래와 같이 입력합니다(`AllowedOrigins`는 `server_url` 출처 그대로):

```json
[
  {
    "AllowedOrigins": ["https://fvoci.dev"],
    "AllowedMethods": ["PUT"],
    "AllowedHeaders": ["content-type", "if-none-match"],
    "ExposeHeaders": ["ETag"],
    "MaxAgeSeconds": 3600
  }
]
```

적용된 CORS 규칙은 `npx wrangler r2 bucket cors list <bucket>`으로 확인하십시오([출처](https://developers.cloudflare.com/r2/buckets/cors/), 2026-12-08 확인).

## 키: 세션

| 키 | 환경 변수 | 타입 | 기본값 | 뜻과 범위 |
|---|---|---|---|---|
| `session_idle_days` | `FVOCI_SESSION_IDLE_DAYS` | 정수(1 이상 1000000 이하) | `14` | 쓰지 않은 채 이만큼의 날이 지나면 세션이 끝납니다 |
| `session_max_days` | `FVOCI_SESSION_MAX_DAYS` | 정수(1 이상 1000000 이하) | `90` | 로그인한 뒤 이만큼의 날이 지나면 얼마나 쓰든 세션이 끝납니다 |

세션 쿠키에는 별도 설정이 없습니다. 쿠키 이름(`__Host-fvoci_session` 또는 `fvoci_session`)과 `Secure` 속성은 `server_url`의 스킴이 결정합니다.

## 키: 로그인 제한과 비밀번호 작업

| 키 | 환경 변수 | 타입 | 기본값 | 뜻과 범위 |
|---|---|---|---|---|
| `login_pair_free_failures` | `FVOCI_LOGIN_PAIR_FREE_FAILURES` | 정수(0 이상) | `5` | 한 주소가 한 계정에 연달아 실패해도 기다리지 않는 횟수 |
| `login_pair_base_delay_seconds` | `FVOCI_LOGIN_PAIR_BASE_DELAY_SECONDS` | 정수(1 이상, 10년 이하) | `30` | 공짜가 아닌 첫 실패 뒤의 기다림(초). 실패마다 두 배가 됩니다 |
| `login_pair_max_delay_seconds` | `FVOCI_LOGIN_PAIR_MAX_DELAY_SECONDS` | 정수(1 이상, 10년 이하) | `3600` | 한 주소가 한 계정에서 기다리는 가장 긴 시간(초). `login_pair_base_delay_seconds`보다 작을 수 없습니다 |
| `login_account_max_failures` | `FVOCI_LOGIN_ACCOUNT_MAX_FAILURES` | 정수(1 이상) | `100` | 어디서든 연달아 이만큼 실패하면 계정을 잠급니다 |
| `login_account_lock_seconds` | `FVOCI_LOGIN_ACCOUNT_LOCK_SECONDS` | 정수(1 이상, 10년 이하) | `3600` | 계정이 잠겨 있는 시간(초) |
| `login_address_attempts_per_minute` | `FVOCI_LOGIN_ADDRESS_ATTEMPTS_PER_MINUTE` | 정수(0 이상) | `20` | 한 주소가 1분에 해 볼 수 있는 로그인과 가입, 초대 링크의 미리보기와 수락. 한 주소의 시도는 한 번에 하나씩 지나갑니다. 0이면 주소로 세지 않습니다(모든 사용자가 한 주소에서 오고 프록시도 없는 서버) |
| `password_hash_concurrency` | `FVOCI_PASSWORD_HASH_CONCURRENCY` | 정수(1 이상) | `4` | 한꺼번에 하는 비밀번호 해시와 확인. 하나에 19 MiB와 몇 밀리초의 처리기가 듭니다 |
| `password_hash_queue` | `FVOCI_PASSWORD_HASH_QUEUE` | 정수(0 이상) | `16` | 해시할 차례를 기다릴 수 있는 요청의 수 |
| `password_hash_queue_seconds` | `FVOCI_PASSWORD_HASH_QUEUE_SECONDS` | 정수(1 이상) | `5` | 차례를 기다리는 시간(초). 넘으면 다시 해 보라고 답합니다(429) |

## 키: 프록시

| 키 | 환경 변수 | 타입 | 기본값 | 뜻과 범위 |
|---|---|---|---|---|
| `trusted_proxies` | `FVOCI_TRUSTED_PROXIES` | 문자열 목록 | `[]` | 서버 앞의 역방향 프록시의 주소나 주소 범위(`10.0.0.0/8` 꼴). 이 주소에서 온 요청만 `X-Forwarded-For`가 말하는 주소에서 온 것으로 봅니다. 비우면 클라이언트가 서버에 바로 닿는다고 봅니다. 터널(cloudflared 같은 것)도 이런 프록시입니다: 서버가 보는 터널의 주소를 적습니다(`docker/compose.yaml`의 프로필 `tunnel`이면 그 머리 주석). 읽는 머리글은 `X-Forwarded-For`뿐이고 `CF-Connecting-IP`는 읽지 않습니다. 읽을 수 없는 값이 있으면 시작하지 않습니다. `server_url`이 https이고 `serve_https`가 거짓인데 이 목록이 비면 시작할 때 경고합니다(모든 클라이언트가 프록시 하나로 보여 로그인 제한이 모두에게 한꺼번에 걸리고, 공개 링크로 한 보드를 읽는 연결도 `public_link_connections_per_address`개까지만 받습니다) |
| `log_client_address` | `FVOCI_LOG_CLIENT_ADDRESS` | 문자열 | `"full"` | 요청의 로그가 클라이언트의 주소를 보이는 꼴: `full`(주소 그대로), `hmac`(`secret_key`의 HMAC, 그것이 없으면 시작하지 않습니다), `off`(보이지 않습니다). 로그만 바꿉니다. 아래 "로그" |

`docker/compose.yaml`의 `tunnel` 프로필을 쓸 때는 `trusted_proxies`에 `edge` 네트워크 대역을 적으십시오.
이 대역에는 Docker 포트 프록시 게이트웨이 주소도 포함됩니다.
따라서 `tunnel` 프로필을 켠 채 `FVOCI_BIND`를 `0.0.0.0` 같은 비루프백 주소로 열면 외부 요청자가 `X-Forwarded-For`를 위조해 속도 제한을 우회할 수 있습니다.
기본값(`127.0.0.1`)을 유지하거나 `X-Forwarded-For`를 덧붙이는 신뢰 프록시만 해당 포트에 접근하도록 제한하십시오.

## 키: 한도와 휴지통, 임시 파일

| 키 | 환경 변수 | 타입 | 기본값 | 뜻과 범위 |
|---|---|---|---|---|
| `max_request_bytes` | `FVOCI_MAX_REQUEST_BYTES` | 정수(1 이상, 바이트) | `12582912` | JSON을 받는 API 요청 본문의 가장 큰 크기(12 MiB: 카드의 본문 8 MiB와 가장 큰 속성 약 3.3 MB가 한 요청에 들어갑니다). 넘으면 413. 본문의 한도(8 MiB)보다 낮추면 그보다 큰 본문은 본문의 한도가 아니라 이 한도에 걸립니다. 파일 올리기(`uploadFile`과 TUS `tusCreate`/`tusPatch`)에는 쓰지 않습니다. 아카이브 가져오기(`importArchive`)는 업로드를 이름으로만 받는 JSON이라 이것을 따릅니다. 세션 없는 요청(64 KiB)과 WebSocket 메시지(64 KiB. Binary 프레임은 `collab_update_bytes`에 32바이트를 더한 것이 더 크면 그것까지)의 한도는 설정이 아닙니다 |
| `max_concurrent_large_bodies` | `FVOCI_MAX_CONCURRENT_LARGE_BODIES` | 정수(1 이상) | `8` | JSON을 받는 경로가 한꺼번에 읽고 푸는 64 KiB 넘는 본문의 서버 전체 수. 세션이나 쓰는 토큰의 본문은 실제로 보낸 것이 64 KiB를 넘는 순간 자리를 하나 잡고(밝힌 `Content-Length`로는 잡지 않습니다), 처리기가 답할 때까지 쥡니다. 자리가 없으면 429(`large_bodies_busy`)로 거절하고, `Retry-After`는 길을 막은 자리 가운데 가장 최근 것이 지금까지 쥐어진 시간과 최근에 자리가 쥐어진 시간 가운데 긴 쪽(1–60초)입니다. 그런 본문은 다 올 때까지 계속 와야 하고, 아니면 408(`request_too_slow`)로 끊어 자리를 곧바로 돌려줍니다. 429와 408은 정해지는 즉시 답하고(HTTP/1.1에서는 답 뒤에 연결을 닫습니다), 클라이언트가 그동안 보내는 남은 본문은 답 뒤에서 5초·16 MiB까지 읽어 버립니다: 그러지 않으면 읽지 않은 본문을 두고 닫힌 연결이 답 대신 리셋으로 갈 수 있습니다. 5초 넘게 멈추면 끊습니다. 64 KiB를 넘기 전에는 11초(유예 10초와 64 KiB가 초당 64 KiB로 걸리는 1초) 안에 넘어야 합니다(그 앞에 서서 기다릴 수 없습니다). 자리를 잡은 뒤로는 그 앞의 64 KiB까지 쳐서 평균 초당 64 KiB(바닥, 0.5 Mbit/s)보다 뒤처지면 끊습니다. 유예 10초는 요청이 아니라 계정의 것입니다: 한 번에 그 계정의 본문 하나에만, 서버 전체로는 자리의 절반까지만 빌려 주고, 그것이 필요했던(바닥보다 1초 넘게 뒤처진) 본문이 끝나면 그 계정은 60초 동안 유예가 없습니다(12 MiB는 바닥으로 3분 12초, 유예까지 3분 22초를 쥘 수 있습니다). 그래서 자리 하나를 지키려면 요청을 어떻게 나눠 보내든 초당 64 KiB를 올려야 하고(자리를 다시 잡는 요청은 그 앞의 64 KiB로 1초를 삽니다), 유예가 덜어 주는 것은 계정마다 71초에 한 번 64 KiB로 11초입니다. 한 계정으로는 자리 하나에 초당 약 55 KiB, 두 자리에 초당 약 119 KiB(자리마다 약 59.5 KiB), 네 계정이 8자리를 다 쥐려면 초당 약 476 KiB(3.9 Mbit/s)가 들고, 계정이 아무리 많아도 유예는 4자리까지라 초당 약 279 KiB(2.3 Mbit/s)보다 싸지 않습니다. 다 온 본문은 처리기가 답할 때까지 자리를 쥐는데 이것은 바닥이 묶지 않습니다(AI 경로는 AI 호출 하나마다 최대 25초). 본문을 JSON 나무(`serde_json::Value`)로 풀면 본문의 약 21배가 듭니다(12 MiB 본문 하나에 268.4 MB를 쟀습니다). 문서(`body`), MCP 메시지, 대상이 거절한 본문의 오류 답이 그렇게 풀리고 본문의 버퍼가 12 MiB(길이를 밝히지 않으면 두 배씩 늘어 최대 16 MiB) 더 들므로, 최악의 메모리는 대략 `max_concurrent_large_bodies × max_request_bytes × 23`(기본 `8 × (268 MB + 16 MiB) ≈ 2.3 GB`)입니다. 다른 본문은 나무 없이 바로 풀어 그보다 훨씬 적습니다. 64 KiB 이하의 본문은 세지 않습니다(하나의 나무가 약 1.4 MB) |
| `max_concurrent_large_bodies_per_account` | `FVOCI_MAX_CONCURRENT_LARGE_BODIES_PER_ACCOUNT` | 정수(1 이상) | `2` | 그 가운데 한 계정(세션이든 개인 API 토큰이든, 그 사용자)이 한꺼번에 보내는 수. 한 계정이 서버의 자리를 다 잡지 못하게 합니다. 넘으면 `Retry-After`와 함께 429(`large_bodies_busy`) |
| `trash_retention_days` | `FVOCI_TRASH_RETENTION_DAYS` | 정수(1 이상 1000000 이하) | `30` | 지운 보드와 블록이 휴지통에 남아 되살릴 수 있는 날. 지나면 영구히 지웁니다. 어느 블록도(휴지통의 것까지) 가리키지 않는 파일도 그렇게 된 지 이만큼 지나면 지웁니다 |
| `upload_part_bytes` | `FVOCI_UPLOAD_PART_BYTES` | 정수(5242880–5368709120, 바이트) | `8388608` | 시작 시 `max_file_bytes`와 `max_import_bytes` 상한(`upload_part_bytes` × 10,000) 검증에 쓰이는 기준값(8 MiB). 실제 S3/R2 멀티파트 업로드(`StreamingBlobSink`·TUS v1.0.0)는 이 값을 파트 크기로 쓰지 않습니다. Cloudflare R2는 마지막을 뺀 모든 파트의 크기가 같아야 하므로 고정 `10 MiB`(`10,485,760` B) 버퍼를 씁니다 |
| `max_concurrent_large_uploads` | `FVOCI_MAX_CONCURRENT_LARGE_UPLOADS` | 정수(1 이상) | `8` | 서버 전체에서 동시에 진행할 수 있는 대용량(`> 10 MiB`) 업로드 수. 넘으면 `Retry-After`와 함께 429(`uploads_busy`)로 거절합니다. 최악 업로드 메모리 상한은 `max_in_flight_s3_parts × 10 MiB + max_concurrent_large_uploads × 10 MiB`(기본 `4 × 10 MiB + 8 × 10 MiB = 120 MiB`, 파일 크기와 무관한 O(1))이며 텍스트 추출 캡처는 RAM 대신 `tmp_path`로 스필합니다 |
| `max_concurrent_large_uploads_per_org` | `FVOCI_MAX_CONCURRENT_LARGE_UPLOADS_PER_ORG` | 정수(1 이상) | `4` | 조직 하나가 동시에 진행할 수 있는 대용량(`> 10 MiB`) 업로드 수. 넘으면 `Retry-After`와 함께 429(`uploads_busy`)로 거절합니다 |
| `max_in_flight_s3_parts` | `FVOCI_MAX_IN_FLIGHT_S3_PARTS` | 정수(1 이상) | `4` | S3/R2로 동시에 전송 중인 `10 MiB` 멀티파트 조각의 서버 전체 상한. 최악 메모리 공식(`parts × part size × concurrency`: 전송 중 파트 `max_in_flight_s3_parts × 10 MiB` + 활성 대용량 스트림 버퍼 `max_concurrent_large_uploads × 10 MiB`)을 직접 상한 짓습니다 |
| `upload_expiration_seconds` | `FVOCI_UPLOAD_EXPIRATION_SECONDS` | 정수(60 이상, 초) | `7200` | TUS 업로드 세션(`Upload-Expires`)과 미정산 저장소 예약의 만료 시간(기본 2시간). 백그라운드 청소(5분 주기)가 만료된 세션·예약, `< 10 MiB` 잔여 테일, 고아 S3 멀티파트(`ListMultipartUploads`)를 중단·제거합니다 |
| `max_pending_upload_bytes` | `FVOCI_MAX_PENDING_UPLOAD_BYTES` | 정수(`max_file_bytes`와 `max_import_bytes` 이상, 바이트) | `2147483648` | 서버의 열린 TUS 업로드(`tusCreate`) 모두가 걸어 둘 수 있는 크기의 합(2 GiB). 넘는 업로드를 열면 429이고 `reason`이 `server_uploads_pending`입니다. `max_file_bytes`보다 작으면 가장 큰 파일을 언제나 429로 거절하게 되므로 시작 오류입니다 |
| `max_import_bytes` | `FVOCI_MAX_IMPORT_BYTES` | 정수(1 이상, 바이트) | `268435456` | 가져올 수 있는 아카이브의 가장 큰 크기(256 MiB). 아카이브도 청크로 올리므로 `upload_part_bytes` × 10,000을 넘으면 시작 오류이고, `max_pending_upload_bytes`보다 커도 시작 오류입니다. 풀린 합계는 1 GiB까지입니다(고정). 메모리 과할당을 막은 기기(`vm.overcommit_memory=2`)에서는 항목 수를 꾸민 아카이브 하나가 서버를 멈출 수 있습니다: 읽는 크레이트가 선언된 항목 수만큼 먼저 잡는 자리는 여기서 막지 않습니다 |
| `max_concurrent_exports` | `FVOCI_MAX_CONCURRENT_EXPORTS` | 정수(1 이상) | `2` | 서버가 한꺼번에 하는 내보내기(`exportContainerArchive`, `exportWorkspaceArchive`)의 수. 한 사용자는 하나씩입니다(설정이 아닙니다). 내보내기는 아카이브를 다 보낼 때까지(클라이언트가 끊거나 `export_stall_seconds` 동안 아무것도 받지 않을 때까지) 자리를 잡습니다. 넘으면 429이고 `reason`이 `server_exports_busy`(사용자의 것이 돌고 있으면 `export_running`)입니다. 0은 시작 오류입니다 |
| `export_stall_seconds` | `FVOCI_EXPORT_STALL_SECONDS` | 정수(1 이상) | `60` | 내보내기의 내려받기가 이 시간(초) 동안 한 바이트도 보내지 못하면 그만둡니다: 임시 파일을 지우고 자리를 돌려주고 연결을 끊습니다. 보낸 양은 서버의 버퍼(커널의 송신 버퍼와 HTTP 계층, 합쳐 몇 MiB)를 떠난 양이라, 클라이언트는 이 시간에 그만큼은 받아야 끊기지 않습니다. 0은 시작 오류입니다 |
| `reader_memory_bytes` | `FVOCI_READER_MEMORY_BYTES` | 정수(바이트) | `0` | 파일을 읽는 자식 프로세스들(PDF 글자, Anki 덱)이 함께 쓸 메모리를 셈하는 서버의 메모리. 서버의 cgroup(v2)이 `memory.max`를 두면(그 위의 cgroup까지 가장 작은 것) 그것을 쓰고, 이 값이 그보다 작으면 이 값을 씁니다. cgroup이 두지 않으면 이 값, 0이면 호스트의 메모리입니다. 여기서 `reader_memory_headroom_bytes`를 뺀 것이 자식들의 예산이고, 자식은 제 주소 공간(Anki 1 GiB, PDF 1 GiB)을 이 예산에서 잡은 뒤에야 뜹니다: 자리가 없으면 마감까지 기다렸다가 Anki 덱은 429(`server_imports_busy`), PDF는 바쁨으로 거절하고, 예산 전체보다 큰 자식은 바로 503입니다(시작할 때 오류로 남깁니다). 자식은 뜨면서 `oom_score_adj`를 1000으로 올려 메모리가 모자라면 서버보다 먼저 죽습니다. 헤드룸 이하는 시작 오류입니다 |
| `reader_memory_headroom_bytes` | `FVOCI_READER_MEMORY_HEADROOM_BYTES` | 정수(바이트) | `536870912` | 그 메모리 가운데 서버가 제 일로 남겨 두는 몫(512 MiB). 자식들의 예산은 나머지입니다. 메모리가 헤드룸 + 1 GiB보다 작은 컨테이너에서는 자식 하나도 들지 않아 모든 PDF와 Anki 덱이 503이 되니(시작할 때 오류로 남습니다), 이 값을 줄입니다 |
| `max_concurrent_imports` | `FVOCI_MAX_CONCURRENT_IMPORTS` | 정수(1 이상) | `2` | 서버가 한꺼번에 하는 가져오기(`importArchive`)의 수. 한 사용자는 하나씩입니다. 넘으면 429이고 `reason`이 `server_imports_busy`(사용자의 것이 돌고 있으면 `import_running`)이며 업로드는 열린 채 남습니다. 열린 업로드의 한도(`max_pending_upload_bytes`)는 따로입니다. 0은 시작 오류입니다 |
| `max_comment_versions` | `FVOCI_MAX_COMMENT_VERSIONS` | 정수(1 이상) | `50` | 댓글마다 남기는 고치기 전 글(판)의 수. 맨 처음 쓴 글은 늘 남고 그 수에 듭니다. 넘으면 그 다음으로 오래된 판부터 버립니다(`getCardCommentVersions`). 줄이면 그 뒤에 고쳐지는 댓글부터 줄어듭니다. 0은 시작 오류입니다 |
| `max_file_versions` | `FVOCI_MAX_FILE_VERSIONS` | 정수(1 이상) | `50` | 파일마다 남기는 판의 수. 지금의 판도 그 수에 듭니다. 새 판을 올리거나 지난 판으로 되돌려 넘으면 가장 오래된 판부터 버리고, 그 판의 바이트는 정리 작업이 지웁니다(`getFileVersions`). 줄이면 그 뒤에 새 판이 쓰이는 파일부터 줄어듭니다. 0은 시작 오류입니다 |
| `wiki_page_depth` | `FVOCI_WIKI_PAGE_DEPTH` | 정수(1 이상) | `10` | 위키의 페이지가 들어갈 수 있는 깊이(맨 위의 페이지가 1). 더 깊게 만들거나 옮기거나 되살리거나 복제하거나(페이지, 위키 통째) 아카이브에서 가져오면 400이고 `reason`이 `page_too_deep`입니다(만들기와 옮기기는 `errors[0].pointer`가 `/parentId`). 조직의 한도로 읽습니다(`App::limits`). 0은 시작 오류입니다 |
| `wiki_pages` | `FVOCI_WIKI_PAGES` | 정수(1 이상) | `5000` | 위키 하나가 가질 수 있는 페이지의 수(휴지통의 것은 세지 않습니다). 넘게 만들거나 되살리거나 복제하거나(페이지, 위키 통째) 아카이브에서 가져오면 400이고 `reason`이 `too_many_pages`, `limit`이 이 값입니다. 조직의 한도로 읽습니다(`App::limits`). 0은 시작 오류입니다 |
| `tmp_path` | `FVOCI_TMP_PATH` | 문자열 | `""` | 서버의 임시 파일을 두는 디렉터리. 청크로 올리는 부분은 `file_storage`가 `s3`이어도 여기에 받습니다(S3로 보낸 뒤 지웁니다). 업로드에 필요한 자리는 열린 업로드가 걸어 둔 크기의 합까지입니다(`max_pending_upload_bytes`). 가져오는 중인 아카이브는 업로드가 끝난 것으로 세어 이 합에 들지 않고, 가져오는 동안 아카이브 하나와 부분 하나, 풀어 낸 파일 항목 하나(`max_file_bytes`까지)의 자리를 차지합니다. Anki 덱(`.apkg`)은 여기에 더해 그 컬렉션을 풀어 둔 사본 하나(`anki-…/`, 256 MiB까지)를 읽는 동안 두고, 어떤 길로 끝나든 답하기 전에 지웁니다(가져오는 중에 서버가 멈추어 남은 것은 다음 시작에 지웁니다). 사본은 서버가 읽지 않습니다: 서버의 실행 파일을 갇힌 자식으로 띄워 파이프로 보내고, 자식은 그것을 메모리에서 SQLite로 읽습니다(SQLite의 임시 저장도 메모리입니다. 자식은 파일을 열지 못합니다). 동시에 가져오는 수는 `max_concurrent_imports`까지입니다. 내보내는 아카이브는 쓰고 보내는 동안 자리를 차지하고, 그 크기에는 한도가 없고 수는 `max_concurrent_exports`까지입니다. 끝나지 않은 업로드의 부분(`uploads/<uploadId>/`), 가져오는 중인 아카이브(`uploads/<uploadId>.importing-…/`)와 내보내는 중인 아카이브(`exports/`. 다 보내거나 그만두면 지웁니다)를 둡니다. 그 아래 `uploads`와 `exports`는 서버의 것입니다: 서버가 시작할 때 어느 업로드의 것도 아닌 것과 내보내다 남은 것, 그리고 `tmp_path` 바로 아래의 `anki-…/`를 지웁니다. 한 디렉터리를 두 서버가 함께 쓰지 않습니다(`file_storage_path`도 그렇습니다. 시작할 때 `file_storage_path/.tmp/writing`을 비웁니다). 이 청소는 서버 잠금을 쥔 뒤에 하므로 같은 DB의 둘째 서버는 하지 못하지만, DB가 다른 두 서버가 한 디렉터리를 쓰는 것은 막지 않습니다. 비우면 `file_storage_path` 아래 `.tmp`입니다. 시스템의 임시 디렉터리는 메모리에 있을 수 있어 쓰지 않습니다 |

## 키: 본문의 공동 편집

카드·위키·단원·저널·여행 본문을 함께 편집하는 동안 Yjs 문서는 서버가 작업자 모드로 띄운 자식 프로세스(`collab_worker`)가 처리합니다.
서버와 작업자는 표준 입출력 프레임으로만 통신하며, 작업자는 파일·소켓·DB를 열지 않습니다.
작업자가 종료되거나 응답 시간을 넘기면 서버가 작업자를 다시 띄우고 문서를 마지막 저장 상태에서 다시 엽니다.
연속 종료 시 재시작 대기 시간은 0.1초부터 두 배씩 최대 10초까지 늘어납니다.
한 문서가 15분 안에 작업자를 두 번 종료시키면 해당 문서는 10초(반복 시 최대 5분) 동안 `document_unavailable`로 닫힙니다.

| 키 | 환경 변수 | 타입 | 기본값 | 뜻과 범위 |
|---|---|---|---|---|
| `collab_workers` | `FVOCI_COLLAB_WORKERS` | 정수(1–64) | `1` | 띄우는 작업자의 수. 문서는 열 때 가장 적게 받은 작업자에게 갑니다. 한 조직의 한 사용자가 보낸 업데이트는 작업자가 몇이든 한 번에 하나씩 보냅니다(두 카드에 함께 친 것은 차례로 받습니다): 작업자를 끝낸 업데이트의 보낸 사람은 다음 것을 보내기 전에 거절됩니다 |
| `collab_documents_per_worker` | `FVOCI_COLLAB_DOCUMENTS_PER_WORKER` | 정수(1 이상) | `500` | 작업자 하나가 한꺼번에 쥐는 문서의 수. 그 밖에 열린 문서가 없는 카드의 기록을 카드에 쓰려고 잠깐 여는 문서는 서버 전체로 넷까지 따로 쥡니다(모자라면 기다립니다). 작업자는 문서들의 상태와 아직 접지 않은 되돌리기용 업데이트를 합쳐 (`collab_worker_memory_bytes` − 512 MiB) ÷ 32까지만 쥡니다(기본값으로 32 MiB). 512 MiB는 업데이트 하나를 제자리에서 받아 고치는 동안 쓰는 여유 몫이고(증분 캐시로 100,000노드·8 MiB 본문 전 형상에서 라이브 편집·삭제 복구 시 추가 힙 스파이크 +0.0 MB, 최악 상주 힙은 `marks and formulas` 210 MB를 쟀습니다. 모자라 죽은 작업자는 다시 띄우고, 그때 받던 업데이트를 보낸 사람은 잠시 거절됩니다), 32는 상태 1바이트가 메모리에서 차지하는 양입니다(노드가 많은 문서에서 프로그램이 청하는 것만 20–26배를 쟀고, 할당기가 그 둘레에 두는 것을 더했습니다). 넘게 하는 열기와 업데이트는 거절합니다 |
| `collab_state_bytes` | `FVOCI_COLLAB_STATE_BYTES` | 정수(16777216–1073741824, 바이트) | `16777216` | 문서 하나의 저장된 상태의 가장 큰 크기(16 MiB). 8 MiB·100,000노드 본문의 문서(꾸밈이 가장 촘촘한 본문 포함)와 편집·삭제 여유를 담습니다. 문서는 지운 것도 쥐고 있어 고칠수록 자랍니다. 넘게 하는 업데이트는 거절하고, 4분의 3에 이르면(새로 만든 직후에 이미 가까운 문서는 한도의 4분의 1 이상 더 자란 뒤) 서버가 카드의 본문에서 문서를 새로 만듭니다(편집자는 새로 받습니다). 낮춰도 이미 저장된 문서는 받아들인 그대로 열리고, 넘는 문서는 본문을 카드에 쓴 뒤 새로 만듭니다 |
| `collab_update_bytes` | `FVOCI_COLLAB_UPDATE_BYTES` | 정수(1–`collab_state_bytes`, 바이트) | `65536` | 클라이언트가 보내는 업데이트 하나의 가장 큰 크기(64 KiB). 업데이트 하나에 드는 작업자의 시간은 주로 문서의 크기를 따릅니다. 변경마다 문서의 긴 목록을 걷게 하거나 긴 글을 여러 군데 자르게 지은 업데이트는 걸음이 3 Mi(약 315만)를 넘으면 거절합니다(설정이 아닙니다. 지나가는 변경 하나, 또는 자르는 변경의 글자 256개가 한 걸음입니다). 그런 변경은 문서를 상태에서 읽을 때마다 다시 걷습니다: 받아들이면 문서를 읽는 걸음이 1 Mi(약 105만)를 넘게 되는 업데이트는(설정이 아닙니다) 고칠 것이 있으면 제자리에서 고친 뒤 기록하고 본문을 카드에 쓴 다음 곧바로 본문에서 문서를 다시 만들어(`docReset`) 보낸 업데이트를 잃지 않습니다(기록한 뒤 카드에 쓰기 전에 서버가 내려가도 다시 열 때 기록에서 되살려 다시 만듭니다). 걷게 지은 변경이 없어도 세션 수천 개가 앞 세션에 이어 쓴 문서는 그 걸음에 이릅니다(세션마다 클라이언트 하나이고, 라이브러리는 앞 세션을 기다리는 변경들을 훑습니다): 걸음이 거의 없다가도 가장 먼저 읽히는 세션 하나의 첫 문단으로 한 번에 넘습니다. 그런 업데이트가 오기 전에 서버는 세션 하나가 더 먼저 읽히면 문서의 지금 변경들에 들 수 있는 걸음(센 걸음에서, 기다리는 변경을 훑는 몫만 가장 많은 경우인 문서의 변경 수 × 클라이언트 수 ÷ 128로 바꾼 것)을 보고 문서를 본문에서 미리 다시 만듭니다: 마지막 연결이 방을 나가 문서를 닫을 때는 그것이 한도의 8분의 1에 이르렀거나 클라이언트가 2,048개이면(쥔 연결이 없어 아무도 다시 받지 않습니다), 방이 비지 않는 문서는 4분의 3에 이르면 연결들이 쥔 채로(`docReset`). 업데이트가 더하는 변경과 남의 변경 안에 쓰거나 지워 둘로 자르는 변경은 그 셈에 없습니다(하나마다 클라이언트 128개에 한 걸음): 클라이언트 수천 개의 문서에 그런 변경 수만 개를 넣는 업데이트도(고칠 것이 함께 있어도) 제자리에서 고쳐 받아들이고 곧바로 본문에서 다시 만듭니다. 걸음을 세기 전에 저장된 문서가 그 한도를 넘으면 읽지 않고 카드의 본문에서 다시 만듭니다(카드에 아직 쓰이지 않은 업데이트는 버립니다). 한 클라이언트의 지우는 범위가 거꾸로 가거나 겹치는 업데이트도 거절합니다. 문서가 이름 짓는 클라이언트가 16,384개를 넘게 하거나(상태를 읽는 시간이 클라이언트 수의 제곱으로 늡니다), 한 클라이언트의 변경이 지운 것까지 524,288개를 넘게 하거나(그 클라이언트의 변경을 자를 때마다 뒤의 변경을 모두 옮깁니다), 문서 전체의 변경이 지운 것까지 786,432개(`768 × 1024`)를 넘게 하는 업데이트도 거절하고, 그 4분의 3에 이른 문서는 본문에서 다시 만듭니다(문서 전체 변경은 새로 만든 뒤 한도의 4분의 1 이상 더 자란 경우). 이것들보다 오래 걸리게 지은 업데이트는 `collab_worker_timeout_ms`에 작업자와 함께 끝나고, 저장되지 않으며, 보낸 연결은 닫히고, 보낸 사용자의 업데이트는 10초부터 두 배씩 1시간까지 거절됩니다(같은 조직에서 하루 안에 그런 사용자가 세 번째인 때부터는 조직 전체가). 받아들일 때의 한도입니다: 이미 기록된 업데이트는 낮춘 뒤에도 다시 적용됩니다 |
| `collab_worker_timeout_ms` | `FVOCI_COLLAB_WORKER_TIMEOUT_MS` | 정수(1 이상, 밀리초) | `10000` | 작업자의 답을 기다리는 시간. 넘으면 그 요청은 거절되고 작업자는 죽였다가 다시 띄웁니다 |
| `collab_recheck_seconds` | `FVOCI_COLLAB_RECHECK_SECONDS` | 정수(1–3600, 초) | `30` | 본문을 함께 고치는 방(`contracts/websocket.md` 6절)에 든 연결마다 아직 들어 있어도 되는지, 쓰는지 읽기만 하는지를 다시 묻는 간격. 보드에서 빠지거나 역할이 내려간 사람은 보통 이 안에, 길어야 이것의 두 배(묻는 데 걸리는 시간이 한 간격까지입니다) 뒤에 내보내지거나 읽기 전용이 됩니다. 한 번 물을 때 방에 든 사용자 하나에 DB 읽기 다섯 번이고(같은 사용자가 같은 방식(비밀번호, 어느 공급자)으로 만든 세션의 연결 여럿은 한 번에 묻습니다), 한 방에서 여덟 사용자씩 함께 묻습니다. 저장소가 답하지 못했거나 한 간격 안에 답을 얻지 못한 사용자는 2초 뒤에 한 번 더 묻고, 그래도 답이 없으면 그 연결을 방에서 내보냅니다. 조직이 비밀번호를 받지 않게 되면(`ssoRequired`) 그 공급자로 만들지 않은 세션의 연결은 이 간격을 기다리지 않고 곧바로 그 조직의 방에서 나갑니다 |
| `collab_documents_per_connection` | `FVOCI_COLLAB_DOCUMENTS_PER_CONNECTION` | 정수(1–1024) | `8` | WebSocket 연결 하나가 한꺼번에 들 수 있는 방의 수. 넘는 `joinDoc`은 `docRefused`이고 `reason`이 `too_many_documents_joined`입니다 |
| `collab_connections_per_document` | `FVOCI_COLLAB_CONNECTIONS_PER_DOCUMENT` | 정수(1–10000) | `50` | 본문 하나의 방에 들 수 있는 연결의 수(같은 사용자의 탭도 하나씩 셉니다). 넘는 `joinDoc`은 `docRefused`이고 `reason`이 `document_full`입니다. 변경 하나는 방의 다른 연결 모두에게 갑니다 |
| `collab_connections_per_user` | `FVOCI_COLLAB_CONNECTIONS_PER_USER` | 정수(1–10000) | `5` | 본문 하나의 방에 든 연결 가운데 한 사용자의 것일 수 있는 수(탭과 기기마다 하나). 넘는 `joinDoc`은 `docRefused`이고 `reason`이 `too_many_connections_joined`입니다. 한 사용자가 방(`collab_connections_per_document`)을 혼자 채우지 못하게 합니다 |
| `collab_frames_per_second` | `FVOCI_COLLAB_FRAMES_PER_SECOND` | 정수(10–1000000) | `50` | 연결 하나가 1초에 보낼 수 있는 방의 Binary 프레임(sync 메시지와 커서)의 수. 쉬고 난 뒤에는 이만큼을 한꺼번에 보낼 수 있고 그 뒤로 1초에 이만큼씩입니다. 문서 전체로 답하는 `joinDoc`과 sync step 1은 다섯으로, `leaveDoc`은 하나로 셉니다. 서버가 그 연결의 일을 하느라 읽지 못한 동안 쌓인 것은 그 시간만큼 더 받습니다(60초 치까지): 한도 안에서 보낸 클라이언트가 서버가 느려서 넘지는 않습니다. 넘는 `joinDoc`은 `docRefused`, 넘는 프레임은 그 프레임의 방에서 내보내기(`docLeft`)이고 `reason`이 `too_many_frames`입니다. 커서 프레임만은 넘어도 버릴 뿐입니다 |
| `collab_queue_messages` | `FVOCI_COLLAB_QUEUE_MESSAGES` | 정수(16–65536) | `512` | 연결 하나에 보내려고 기다리게 두는 방의 메시지의 수. 바이트로는 `collab_state_bytes`의 두 배까지입니다(설정이 아닙니다). 넘으면 그 연결을 그 방에서 내보내고(`docLeft`, `connection_too_slow`) 방의 다른 연결은 그대로 받습니다. 구독의 메시지(512개, 넘으면 연결을 닫습니다)와는 따로 셉니다 |
| `collab_body_versions` | `FVOCI_COLLAB_BODY_VERSIONS` | 정수(2–1000) | `50` | 카드 하나의 본문에서 남겨 두는 판의 수(본문을 통째로 쓰면 앞의 본문과 쓴 본문이 함께 남으므로 둘부터입니다). 새 판이 생겨 이 수를 넘으면 가장 오래된 판부터 지웁니다(판의 번호는 이어서 셉니다. 편집자가 손으로 남긴 판도 함께 셉니다). 판 하나는 본문 전체이고, 판이 보여 주는 이미지의 파일은 그 판이 남아 있는 동안 지우지 않습니다. 낮추면 카드마다 다음 판이 생길 때 넘는 판이 지워집니다 |
| `body_versions_max_bytes` | `FVOCI_BODY_VERSIONS_MAX_BYTES` | 정수(1 이상, 바이트) | `67108864` | 카드 하나의 남겨 둔 본문 판들이 합쳐 차지할 수 있는 비압축 JSON 바이트 예산(기본 64 MiB). 새 판이 남아 합계가 이 값을 넘으면 가장 오래된 판부터 지웁니다(가장 새 판 하나는 이 값보다 커도 남깁니다). 지워진 판만 보여 주던 파일은 정리 대상이 됩니다. 낮추면 카드마다 다음 판이 생길 때 넘는 판이 지워집니다. 0은 시작 오류입니다 |
| `collab_version_minutes` | `FVOCI_COLLAB_VERSION_MINUTES` | 정수(1–1440, 분) | `10` | 본문을 함께 고치는 동안 판을 남기는 간격. 어느 판에도 없는 첫 변경에서 이만큼 지난 뒤 본문이 카드에 쓰일 때(또는 그다음 변경을 받을 때) 판을 남깁니다. 그 밖에 가장 새 판 뒤로 본문을 고친 사람이 모두 방을 떠날 때(고치지 않은 사람은 남아 있어도 됩니다), 본문을 통째로 쓸 때, 서버가 멈출 때 남기고, 죽은 서버가 남기지 못한 판은 다음 시작 때 남깁니다. 편집자가 지금 판을 남기라고 하면(`keepCardBodyVersion`, `keepPageBodyVersion`) 그때 남기고(손으로 남긴 판 뒤 1분 안에는 남기지 않습니다), 간격은 그 뒤의 첫 변경부터 다시 셉니다. 본문이 가장 새 판과 같으면 남기지 않습니다. 고치다가 멈춘 채 방에 머무는 동안에는 시간이 지나도 남기지 않고, 떠나거나 다시 고칠 때 남깁니다 |
| `collab_worker_memory_bytes` | `FVOCI_COLLAB_WORKER_MEMORY_BYTES` | 정수(1073741824 이상이고 536870912 + `collab_state_bytes`의 32배 이상, 바이트) | `1610612736` | 작업자의 주소 공간 한도(1.5 GiB, 유닉스의 `RLIMIT_AS`). `collab_state_bytes`를 올리면 이것도 함께 올려야 합니다. 모자라면 서버가 시작하지 않고 필요한 값을 알립니다. 유닉스에서는 그 밖에 코어 파일 0, 열린 파일 16, 자기 프로세스 그룹, 리눅스에서는 서버가 죽으면 함께 죽기가 걸립니다. Windows에는 이 한도가 없습니다 |

## 키: 공유와 보이는 것

| 키 | 환경 변수 | 타입 | 기본값 | 뜻과 범위 |
|---|---|---|---|---|
| `allow_public_links` | `FVOCI_ALLOW_PUBLIC_LINKS` | 참·거짓 | `false` | 참이면 보드와 위키를 읽기 토큰으로 공개 공유할 수 있습니다. 거짓이면 어느 읽기 토큰도 맞지 않습니다 |
| `feedback_form_token` | `FVOCI_FEEDBACK_FORM_TOKEN` | 문자열 | `""` | 비어 있지 않으면 앱 안의 네이티브 피드백(`POST /api/v1/feedback`)을 저장하면서 해당 보드 접수 폼으로도 함께 전달합니다 |
| `feature_flags` | — | 문자열에서 문자열로의 객체 | `{}` | 웹앱에 넘기는 기능 표시(`getClientConfig`의 `featureFlags`) |
| `name_display` | `FVOCI_NAME_DISPLAY` | 문자열 | `"username"` | 웹앱이 다른 사용자의 이름을 보이는 방식(`getClientConfig`의 `nameDisplay`) |
| `show_email_addresses` | `FVOCI_SHOW_EMAIL_ADDRESSES` | 참·거짓 | `false` | 사용자 목록에 이메일을 실을지 정합니다 |
| `allow_hwp_viewer` | `FVOCI_ALLOW_HWP_VIEWER` | 참·거짓 | `true` | 웹앱이 한글(HWP·HWPX) 문서를 보기 창에서 보여 주고 편집기(rhwp)로 고치게 할지 정합니다(`getClientConfig`의 `allowHwpViewer`). 거짓이면 카드의 첨부와 본문의 파일 블록에서 한글 문서는 다운로드로만 내줍니다: 보기 창은 그렇다고 말하고 다운로드 단추만 두며, rhwp의 엔진(WebAssembly)과 편집기는 받지도 띄우지도 않고 "편집"도 없습니다. 파일 이름이 아니라 내용으로 가리므로 이름을 바꾼 한글 문서도 같습니다. 이미 올라간 파일과 그 판은 그대로입니다. `entitlements = on`에서는 편집과 저장에 추가로 조직 요금제의 `can_edit_hwp_studio`가 필요하며, 거짓이면 한글 문서는 읽기 전용 미리보기로만 열립니다 |

## 키: 관리자 소켓

관리 소켓은 HTTP 리스너에 노출되지 않으며 운영자의 복구·관리 명령을 처리합니다:

- **비밀번호 재설정 및 가입 확인**: `POST /api/v1/admin/users/{username}/password-reset`은 1시간 유효한 일회용 재설정 링크(URL 조각 `#`에 256비트 비밀, 서버에는 해시만 저장)를 발급합니다. `POST /api/v1/password-reset/complete` 완료 시 비밀번호를 바꾸고 모든 세션과 WebSocket을 닫습니다. 메일이 닿지 않는 가입은 `POST /api/v1/admin/users/{username}/email-verification`으로 직접 확인할 수 있습니다.
- **계정 삭제 유예**: 사용자가 계정 설정에서 삭제를 요청하면 30일 유예 기간 동안 로그인 시 취소 화면만 열립니다. 유예가 끝나면 매시간 정리 작업이 계정을 영구 소거합니다.
- **운영자 즉시 소거**: 운영자는 `POST /api/v1/admin/users/{username}/erase`로 즉시 소거할 수 있습니다. 유일한 서버 관리자와, 다른 구성원이 있는 조직의 유일한 관리자는 409로 거절합니다. 소거 시 개인 신원·세션·SSO 연결·`내 공간`·일기와 1인 단독 조직(첫 인스턴스 조직 제외)을 지웁니다. 공유 조직의 작성물은 `"탈퇴한 사용자"`로 남깁니다. 이미 내려받은 아카이브, 이미 보낸 메일, 서버 로그, 데이터베이스 백업에 남은 사본은 소거로 지울 수 없습니다.
- **이메일 주소 변경**: 사용자가 계정 설정에서 새 주소와 비밀번호를 입력하면 메일 활성 서버는 새 주소로 24시간 유효한 확인 링크(`/confirm-email#토큰`)를 보냅니다. 확인 완료 시 옛 주소로 7일간 유효한 되돌리기 링크가 포함된 알림을 보내며, 대기 중인 변경은 7일 뒤 만료합니다. 메일이 꺼진 서버에서는 비밀번호 확인만으로 즉시 바꾸며 중복 주소는 409(`email_taken`)로 거절합니다.


| 키 | 환경 변수 | 타입 | 기본값 | 뜻과 범위 |
|---|---|---|---|---|
| `serve_admin_socket` | `FVOCI_SERVE_ADMIN_SOCKET` | 참·거짓 | `false` | 참이면 관리 API를 유닉스 소켓으로 엽니다(비밀번호 재설정, 관리자 지정 등) |
| `admin_socket_path` | `FVOCI_ADMIN_SOCKET_PATH` | 문자열 | `"/var/tmp/fvoci_local.socket"` | 그 소켓의 경로 |

## 키: 지표

| 키 | 환경 변수 | 타입 | 기본값 | 뜻과 범위 |
|---|---|---|---|---|
| `metrics_address` | `FVOCI_METRICS_ADDRESS` | 문자열(`호스트:포트`) | `""` | Prometheus 지표를 내는 주소. 비어 있으면 지표를 모으지 않고 아무것도 듣지 않습니다. 주소가 있으면 API와 **다른 리스너**를 그 주소에 열고 `GET /metrics`만 Prometheus의 글 형식으로 답합니다(그 밖의 길은 404이고, 거절은 API와 같은 `application/problem+json`이며 그것이 가리키는 `/problems`의 글도 여기서 내줍니다). API의 리스너에는 지표의 길이 없습니다. 호스트는 이름(글자·숫자·`-`의 마디를 점으로 이은 것, 끝 마디는 글자로 시작), 점 넷의 IPv4, 괄호 안의 IPv6(`[::1]:9092`)이고 빠질 수 없습니다(`0x7f.1`, `127.1` 같은 다른 IPv4 표기는 받지 않습니다). 모든 인터페이스는 `0.0.0.0:9092`(IPv4)나 `[::]:9092`(IPv6)이고, `listen_loopback_only`가 참이면 모든 인터페이스에서 듣게 되는 주소(이 둘, `[::ffff:0.0.0.0]`, 그리로 풀리는 이름)는 시작 오류입니다. 그 밖의 주소는 적힌 대로 듣습니다. 포트는 0–65535의 수(앞에 0 없이)이고, 0은 빈 포트 아무것이며 고른 주소를 로그에 남깁니다. 꼴이 틀리면(`:9092`, `localhost`, 괄호 없는 IPv6, 영역이 붙은 IPv6, 서비스 이름) 무엇이 틀렸는지 말하며, 그 주소에서 들을 수 없으면(이미 쓰임, 이 기기의 주소가 아님) 시작하지 않습니다. 인증은 `metrics_token`을 따르고, `serve_https`와 관계없이 평문 HTTP입니다. 모니터링만 닿는 안쪽 주소(루프백, 사설망)에 묶습니다. 요청 로그에 남기지 않습니다. 긁을 때 DB를 세는 조회가 둘 있습니다: 열린 업로드는 5초에 한 번까지, 살아 있는 세션은 1분에 한 번까지(세션 표 전체를 훑습니다). 긁기가 아무리 잦아도 DB에 묻는 것은 그만큼입니다. 둘은 나란히 돌고 긁기는 각각 2초까지 기다리며, 같은 조회는 DB가 답할 때까지 동시에 하나입니다. 준비 상태(`GET /api/v1/ready`의 확인, 5초 동안 기억합니다)도 긁을 때 보고 `fvoci_ready`로 냅니다 |
| `metrics_token` | `FVOCI_METRICS_TOKEN` | 문자열 | `""` | 지표 리스너의 `GET /metrics`가 요구하는 bearer 토큰. 비어 있으면 인증이 없습니다. 값이 있으면 `Authorization: Bearer <토큰>`이 맞아야 하고, 없거나 틀리면 401(`WWW-Authenticate: Bearer realm="metrics"`, 틀린 것에는 `error="invalid_token"`)이며 그때는 아무것도 읽지 않습니다. `Authorization` 머리글이 둘 이상이면 어느 것도 받지 않고 순서와 값에 상관없이 401(`error="invalid_request"`)입니다. 환경 변수가 빈 값이면 파일의 값을 둡니다. 문자열이 아닌 값(따옴표 없는 수)은 그 값을 되풀이하지 않는 오류로 시작하지 않습니다. 설정돼 있으면 32자 이상이어야 하고, 짧으면(환경 변수로 준 것도) 키 이름과 '32자 이상'만 말하고 값도 그 길이도 말하지 않는 오류로 시작하지 않습니다. 비교는 SHA-256 다이제스트를 일정 시간에 견줍니다. 글자는 RFC 6750의 것(영문자, 숫자, `-._~+/`, 끝의 `=`)만 받고, 아니면 시작하지 않습니다. 로그, 오류 문구, `Debug` 출력에 나오지 않습니다. 토큰이 있어도 평문 HTTP이므로 지표 리스너는 안쪽 주소에 둡니다 |

## 키: 메일 보내기

메일 발송은 선택 기능입니다.
전송 경로는 `mail_transport`로 지정하며 `smtp`(직접 설치 릴레이), `cloudflare`(Cloudflare Email Service), `ses`(Amazon SES API v2), `oci`(OCI Email Delivery) 네 가지를 지원합니다.
`mail_transport`를 비우면 `smtp_host`가 있을 때 SMTP로 보내고, 없으면 메일을 보내지 않습니다.

- **필수 비밀과 시작 검증**: 메일을 켜면 보낼함의 봉인된 링크를 재시작 뒤에도 열어야 하므로 `FVOCI_SECRET_KEY`가 필수입니다. 선택한 경로에 없는 다른 공급자 키가 있거나 필수 키가 빠지면 서버는 시작을 거절합니다. API 토큰·비밀 키·OCI 개인 키 내용은 로그·오류·`Debug`에 출력하지 않습니다.
- **초대 및 복구 메일 처리**: 초대 메일은 수신자마다 개별 발송하며, 손님 초대 링크는 수신자별 1회용 자식 링크를 생성합니다. 전달 여부가 불확실한 시간 초과·연결 끊김 시에는 자식 링크를 회수하지 않고 보낼함에 봉인해 다음 시도에서 그대로 재사용합니다. 비밀번호 재설정 요청은 계정 유무와 무관하게 같은 응답(204)을 반환합니다.
- **Docker Secret 및 환경 변수 전달**: `docker/compose.yaml`은 `.env`의 메일 비밀(`FVOCI_SMTP_PASSWORD`, `FVOCI_CLOUDFLARE_API_TOKEN`, `FVOCI_SES_SECRET_ACCESS_KEY`, `FVOCI_OCI_PRIVATE_KEY`)을 `/run/secrets/` 파일로 마운트합니다. `smtp_host`, `smtp_port`, `smtp_tls`, `smtp_user`, `mail_from`은 비어 있어도 항상 전달돼 `config.json`의 값보다 우선합니다. `mail_transport`, `email_verification`, 공급자 키·한도는 `.env`에 설정된 경우에만 전달합니다. 쓰지 않는 공급자의 비밀 줄도 `.env`에 빈 값으로 두십시오. 줄이 없으면 Docker Compose가 시작하지 않습니다.
- **빈 비밀과 `config.json`**: 비어 있지 않은 비밀은 파일로 전달돼 `config.json`의 값보다 우선합니다. `.env`의 비밀이 비어 있으면 파일을 전달하지 않으므로 `config.json`에 적은 비밀이 그대로 남습니다. 예를 들어 `FVOCI_SMTP_USER`를 비우고 `config.json`에 `smtp_password`를 남기면 서버가 시작을 거절합니다. 메일 인증을 끄거나 공급자를 바꿀 때는 마운트한 `config.json`에서도 쓰지 않는 비밀 키를 지우십시오. `oci_private_key_file`만은 빈 값도 `config.json`의 경로를 덮어씁니다.

| 키 | 환경 변수 | 타입 | 기본값 | 뜻과 범위 |
|---|---|---|---|---|
| `email_verification` | `FVOCI_EMAIL_VERIFICATION` | 참·거짓 | `false` | 켜면 가입은 계정을 만들지 않고(답은 202, 세션 없음) 가입한 주소로 확인 링크(`/verify-email#토큰`, 24시간, 한 번)를 보냅니다. 링크를 열면 그때 계정과 조직·첫 워크스페이스를 만들고 그 브라우저를 로그인시킵니다. 확인은 가입한 사람만 끝냅니다: 가입한 브라우저(202가 준 `HttpOnly` 쿠키 `fvoci_signup`, https에서는 `__Host-fvoci_signup`, 7일, 세션이 아닙니다)에서는 링크만으로, 다른 곳에서는 가입 때 정한 비밀번호를 함께 내야 합니다(없으면 403 `password_required`, 틀리면 로그인의 401과 같은 한도, 링크는 쓰이지 않습니다). 그 전의 가입은 누구의 조회에도 나오지 않고 이름과 주소만 쥐며(같은 이름·주소의 가입은 409. 다만 가입한 브라우저에서 다시 가입하면 앞 가입을 버리고 받아, 주소를 고쳐 같은 사용자 이름으로 바로 가입할 수 있고 초대 링크의 쓰임도 돌아옵니다), 7일 안에 확인하지 않으면 주기 청소가 지워 이름과 주소가 다시 풀립니다. 확인 전의 로그인은 비밀번호가 맞을 때만 403(`email_unverified`)이고, 틀리면 계정이 없을 때와 같은 401입니다. 확인 메일은 재설정 메일과 같은 줄·차례로 가고 한 주소에 시간당 `mail_reset_per_account_hour`통까지입니다. 메일을 보낼 길이 없으면 이 키를 말하며 시작하지 않습니다. 켜기 전에 만든 계정, 공급자로 만든 계정은 그대로 들어옵니다. 조직의 공급자가 주소를 증명하며 들어오면(새 계정이든 있던 계정이든) 같은 주소로 그 조직의 초대 링크에서 기다리던 가입은 그때 지워집니다(이름과 링크의 쓰임이 풀립니다). `getLoginOptions`의 `emailVerification`이 웹에 알립니다 |
| `mail_transport` | `FVOCI_MAIL_TRANSPORT` | 문자열 | `""` | `smtp`, `cloudflare`, `ses`, `oci`. 비우면 `smtp_host`가 있을 때 `smtp`, 없으면 메일을 보내지 않습니다. 다른 값은 시작하지 않습니다 |
| `mail_api_endpoint` | `FVOCI_MAIL_API_ENDPOINT` | 문자열 | `""` | 공급자의 요청이 공급자의 공식 주소 대신 가는 곳(`https://호스트[:포트]`, 경로·질의·자격 없이). 테스트의 가짜 공급자를 위한 것이고 `http`는 루프백 IP로 쓴 주소(`127.0.0.1`, `[::1]`)만 받습니다(이름은 받지 않습니다). 공급자로의 요청은 프록시 환경 변수를 쓰지 않습니다. 비우면 공급자의 주소(Cloudflare `https://api.cloudflare.com`, SES `https://email.{ses_region}.amazonaws.com`, OCI `https://cell0.submit.email.{oci_region}.oci.oraclecloud.com`: 다른 렐름은 이 키로 줍니다). SMTP에는 쓰지 않습니다 |
| `cloudflare_account_id` | `FVOCI_CLOUDFLARE_ACCOUNT_ID` | 문자열 | `""` | `cloudflare`일 때 필수. Email Service로 보내는 Cloudflare 계정 ID(영문자·숫자) |
| `cloudflare_api_token` | `FVOCI_CLOUDFLARE_API_TOKEN` | 문자열 | `""` | `cloudflare`일 때 필수. 메일 보내기 권한이 있는 API 토큰(`Authorization: Bearer`). 로그에 남기지 않고, 문자열이 아닌 값은 그 값을 되풀이하지 않는 오류로 시작하지 않습니다 |
| `ses_region` | `FVOCI_SES_REGION` | 문자열 | `""` | `ses`일 때 필수. SES가 보내는 AWS 지역(`us-east-1` 같은 것, 영소문자·숫자·`-`). 끝점의 호스트와 서명(SigV4, 서비스 `ses`)에 씁니다 |
| `ses_access_key_id` | `FVOCI_SES_ACCESS_KEY_ID` | 문자열 | `""` | `ses`일 때 필수. `ses:SendEmail`을 할 수 있는 IAM 사용자의 장기 접근 키(영문자·숫자). 세션 토큰이 필요한 임시 키(`ASIA`로 시작)는 시작하지 않습니다 |
| `ses_secret_access_key` | `FVOCI_SES_SECRET_ACCESS_KEY` | 문자열 | `""` | `ses`일 때 필수. 그 비밀 키. 로그에 남기지 않고, 문자열이 아닌 값은 그 값을 되풀이하지 않는 오류로 시작하지 않습니다 |
| `oci_region` | `FVOCI_OCI_REGION` | 문자열 | `""` | `oci`일 때 필수. Email Delivery가 보내는 OCI 지역(`us-ashburn-1` 같은 것, 영소문자·숫자·`-`). 승인된 보내는 사람이 있는 지역이어야 합니다 |
| `oci_tenancy` | `FVOCI_OCI_TENANCY` | 문자열 | `""` | `oci`일 때 필수. 테넌시의 OCID(서명의 `keyId` 첫 조각) |
| `oci_user` | `FVOCI_OCI_USER` | 문자열 | `""` | `oci`일 때 필수. API 키를 가진 사용자의 OCID |
| `oci_fingerprint` | `FVOCI_OCI_FINGERPRINT` | 문자열 | `""` | `oci`일 때 필수. 그 API 키의 지문: 콘솔이 보이는 꼴대로 소문자 16진수 두 자리 16쌍을 `:`로 이은 것(`12:34:…`). 다른 꼴은 시작하지 않습니다 |
| `oci_private_key_file` | `FVOCI_OCI_PRIVATE_KEY_FILE` | 문자열 | `""` | `oci`일 때 필수. API 키의 개인 키 파일(PEM, PKCS#8 또는 PKCS#1, 암호 없이, RSA 2048–8192비트). 시작할 때 읽고, 읽지 못하거나 쓸 수 없으면 이 키를 말하며(내용은 말하지 않고) 시작하지 않습니다 |
| `oci_compartment` | `FVOCI_OCI_COMPARTMENT` | 문자열 | `""` | `oci`일 때 필수. 승인된 보내는 사람(`mail_from`)이 있는 구획의 OCID |
| `smtp_host` | `FVOCI_SMTP_HOST` | 문자열 | `""` | SMTP 호스트 이름이나 IP. `mail_transport`가 비었을 때 이것이 있으면 SMTP로 보냅니다. 스킴·포트·공백 없이 씁니다 |
| `smtp_port` | `FVOCI_SMTP_PORT` | 정수(1–65535) | `587` | SMTP 포트 |
| `smtp_tls` | `FVOCI_SMTP_TLS` | 문자열 | `"starttls"` | `starttls`(필수 업그레이드), `tls`(처음부터 TLS), `none`(암호화 없음). TLS는 시스템의 인증서 신뢰를 씁니다 |
| `smtp_user` | `FVOCI_SMTP_USER` | 문자열 | `""` | SMTP 인증 사용자. 비밀번호와 함께 주거나 둘 다 비웁니다 |
| `smtp_password` | `FVOCI_SMTP_PASSWORD` | 문자열 | `""` | SMTP 인증 비밀번호. 로그에 남기지 않습니다 |
| `mail_from` | `FVOCI_MAIL_FROM` | 문자열 | `""` | 모든 메일(어느 길이든)의 보내는 주소 하나. 메일이 켜지면 필수이고 시작할 때 검사합니다. 표시 이름과 줄바꿈은 받지 않습니다 |
| `mail_per_second` | `FVOCI_MAIL_PER_SECOND` | 정수(1 이상) | `1` | 모든 메일(재설정과 초대, 다시 하는 것까지)이 함께 지키는 초당 보내기 시도 수. 기다리는 재설정 메일이 초대보다 먼저 차례를 얻습니다. 기본 1은 새 공급자 계정(샌드박스)의 한도에도 맞습니다: 공급자가 허락하는 만큼 올립니다 |
| `mail_reset_per_account_hour` | `FVOCI_MAIL_RESET_PER_ACCOUNT_HOUR` | 정수(1 이상) | `3` | 한 계정에 지난 한 시간에 보낼함에 넣은 재설정 메일의 천장(메모리에서 셉니다). 재설정 메일의 수는 이것과 복구 메일의 15분이 묶습니다. 넘으면 메일을 보내지 않고(답은 그대로 204) 정보 로그와 `fvoci_password_reset_mail_dropped_total{reason="account_limit"}`에 셉니다. 계정도 출처도 잠그지 않습니다 |
| `mail_drain_concurrency` | `FVOCI_MAIL_DRAIN_CONCURRENCY` | 정수(3–64) | `4` | 보낼함에서 동시에 보내는 메일의 수. 하나는 늘 복구(재설정·가입 확인·주소 변경)의 몫이고 나머지를 초대·마감 알림·연 1회 통지가 씁니다. 조직이 여럿이면 다른 조직의 메일이 기다리는 동안 한 조직은 이보다 둘 적게(적어도 1) 씁니다. 공급자의 동시 연결 한도를 넘지 않게 정합니다 |
| `mail_attempts` | `FVOCI_MAIL_ATTEMPTS` | 정수(1–20) | `8` | 메일 하나의 시도의 천장. 길이 "잠시 뒤 다시"라고 하면 1초에서 네 배씩 자라 한 시간까지 기다리며 이만큼 시도하고 포기합니다(`given_up`). 기본 8이면 마지막 시도는 첫 시도의 40분에서 83분 뒤입니다. 막힌 길의 시도는 세지 않습니다 |
| `mail_outbox_retention_days` | `FVOCI_MAIL_OUTBOX_RETENTION_DAYS` | 정수(1–90) | `7` | 결과가 난 메일을 받는 주소와 함께 보낼함에 두는 날 수. 지나면 매시간 지웁니다. 메일 보내기가 꺼진 서버에서도 잠금을 쥔 서버가 보존 기간이 지난 행을 계속 정리합니다. 결과 없이 그만큼 기다린 메일은 포기로 적습니다 |
| `invitation_mail_recipients` | `FVOCI_INVITATION_MAIL_RECIPIENTS` | 정수(1 이상) | `20` | 초대 메일 요청 하나의 받는 사람 수(중복 포함)의 천장. 넘으면 400(`too_many_recipients`) |
| `invitation_mail_per_hour` | `FVOCI_INVITATION_MAIL_PER_HOUR` | 정수(`invitation_mail_recipients` 이상) | `100` | 워크스페이스마다 지난 한 시간에 줄 세운 초대 메일의 천장(메모리에서 셉니다). 이 요청의 메일까지 넘으면 아무것도 보내지 않고 429(`invitation_mail_limit`, `Retry-After`) |
| `invitation_mail_per_org_hour` | `FVOCI_INVITATION_MAIL_PER_ORG_HOUR` | 정수(`invitation_mail_recipients`와 `invitation_mail_per_hour` 이상, 작으면 시작하지 않습니다) | `300` | 한 조직(그 워크스페이스 모두)이 지난 한 시간에 줄 세운 초대 메일의 천장(메모리에서 셉니다). 이 요청의 메일까지 넘으면 아무것도 보내지 않고 429(`invitation_mail_limit`, `Retry-After`). 지금은 모든 조직이 이 값이고, 서버는 조직의 한도(`App::limits`)로 읽습니다 |
| `invitation_mail_per_address_hour` | `FVOCI_INVITATION_MAIL_PER_ADDRESS_HOUR` | 정수(1 이상) | `5` | 받는 메일 주소 하나에 서버 전체(모든 조직 합산)에서 지난 한 시간에 보낼 수 있는 초대 메일의 천장(메모리에서 셉니다). 넘은 주소는 응답 차이 없이 조용히 건너뛰며 손님 초대 링크도 만들지 않습니다. 0은 시작 오류입니다 |

메일은 전역 보낼함에 수신자당 한 건으로 쌓이며 서버 잠금을 쥔 프로세스가 비웁니다:

- **우선순위, 동시성, 세 가지 실패 분류**: `mail_drain_concurrency`만큼 동시 발송하며, 슬롯 하나는 항상 복구 메일(재설정·가입 확인·주소 변경·주소 변경 알림)에 예약합니다. 순서는 복구 → 초대·마감 알림 → 연 1회 통지입니다. `email_changed`(7일 유효 되돌리기 링크 포함)를 제외한 복구 메일은 넣은 지 15분이 지나면 `given_up`으로 만료합니다. 실패는 세 가지로 나누어 처리합니다:
  1. 일시 오류("잠시 뒤 다시": SMTP 4xx, 시간 초과, HTTP 408/429/5xx, 공급자 속도 제한)는 지수 백오프(1초→1시간)로 `mail_attempts`까지 재시도합니다.
  2. 영구 실패(SMTP 5xx, 기타 HTTP 4xx, Cloudflare `permanent_bounces`)는 즉시 `refused`로 마칩니다.
  3. "길이 막힘(path down)"(SMTP 인증 오류 530·534·535·538, 연결·TLS 실패, HTTP 401·403, OCI·Cloudflare 404, SES 전송 중지)은 시도 횟수를 소모하지 않고 1분마다 재시도합니다. 서버는 `fvoci_mail_path_down`(막힘 1, 정상 0) 지표를 기록합니다.
- **결과 불변과 지표**: 최종 결과(`sent`, `refused`, `suppressed`, `given_up`, `withdrawn`)는 한 번만 기록합니다. Prometheus 지표는 `fvoci_mail_outcomes_total{kind,outcome}`, `fvoci_mail_outbox_waiting{lane}`, `fvoci_mail_outbox_oldest_due_seconds{lane}`, `fvoci_mail_path_down`으로 제공합니다.
- **링크 봉인과 장애·중복 주의**: 재사용이 필요한 링크는 `FVOCI_SECRET_KEY`(`mail-outbox/v1`)로 AES-256-GCM 봉인해 저장합니다. `FVOCI_SECRET_KEY`를 바꾸면 기존 봉인 메일은 `given_up`(`unreadable`) 처리됩니다. 요청이 보낼함에 커밋되기 전에 장애가 나면 해당 메일은 유실될 수 있습니다. 공급자 수락과 DB 결과 커밋 사이에 장애나 잠금 상실이 나면 같은 메일이 1회 중복 발송될 수 있습니다(모든 메일 종류는 중복 수신에 안전합니다).
- **보존 기간 정리**: 매시간 정리 작업이 결과가 확정된 지 `mail_outbox_retention_days`(기본 7일, 최대 90일)가 지난 메일을 수신자 주소와 함께 삭제합니다. 계정 삭제 시 해당 계정의 메일도 즉시 삭제합니다.

## 키: 본문 검색

본문 검색은 별도 외부 검색 서버 없이 PostgreSQL 17–19 데이터베이스 안에서 동작합니다.
카드, 위키 페이지, 저널·일기 항목, 학습 단원의 제목·본문과 첨부 파일의 이름·추출 텍스트를 Rust 한국어 형태소 분석기(`crates/analyzer`)로 색인합니다.
형태소 일치가 요청 수보다 적고 검색어가 3글자 이상이면 `pg_trgm` 부분 일치·오타 검색을 함께 실행합니다.

- **색인 구조와 백그라운드 갱신**: 제목과 본문은 64 KiB까지 색인합니다. 32 KiB 이하 문서는 저장할 때 즉시 분석합니다. 이보다 긴 문서와 대량 복원·가져오기, 파일 변경은 백그라운드 작업(2초 주기)이 조직별로 공정하게 분석합니다.
- **조직 격리**: 검색은 현재 조직의 문서만 읽습니다. 현재 조직이 정해지지 않은 요청에는 결과를 반환하지 않습니다. 이어서 서버가 찾은 항목마다 열람 권한을 다시 확인합니다.
- **검색 속도 제한**: 검색 문장 시간 제한은 3초이며(초과 시 503 `search_unavailable`), 동시 DB 검색은 서버 전체 4건(공개 사이트 `/s/{slug}`는 별도 2건)으로 제한합니다. 사용자당 초당 5회(초과 시 429 `Retry-After`) 제한을 적용하며 `getClientConfig`의 `searchEnabled`는 항상 `true`입니다.

**의미 검색(하이브리드 RAG)과 플랫폼 임베딩 서비스 (`oci-embed`)**: 공유 조직의 문서 본문, 첨부 파일, 논문 서재 페이지를 512토큰 이하 조각(출처당 최대 32조각)으로 나누어 1,024차원 L2 정규화 벡터(`pgvector`)로 저장합니다.
개인 공간(`내 공간`)과 일기의 글은 임베딩 대기열과 의미(벡터) 검색에서 제외합니다(소유자의 낱말 전체 텍스트 검색은 동작합니다).

- **임베딩 경로와 요금제 게이트**: 공유 조직이 사용할 경로는 요금제 기능에 따라 결정합니다.
  - 플랫폼 호스팅 서비스(`oci-embed`, `deploy/oci-embed/README.md`): `can_use_hosted_embeddings`가 켜져 있고 아래 질문·색인 두 차선 주소가 모두 설정돼 있을 때 사용합니다.
  - 조직 자체 키(BYOK: OpenAI, Gemini, Voyage): `can_use_byok_embeddings`가 켜져 있을 때 사용하며 키는 `FVOCI_SECRET_KEY`로 AES-256-GCM 봉인합니다.
  - 조직 프라이빗 엔드포인트(`custom` OpenAI 호환) 및 "플랫폼으로 보내지 않음": `can_enforce_private_embeddings`가 켜져 있을 때 사용합니다.
- **이그레스 보호와 RRF 결합**: 조직이 지정한 공급자 주소는 HTTPS·공인 주소 전용 이그레스 가드를 거칩니다. 이 가드는 리다이렉트를 금지하고 연결 3초·요청 30초 제한을 적용합니다. 워크스페이스 검색, 논문 서재 검색, MCP `paper_search`는 낱말 결과와 벡터 결과를 `RRF(k=60)`로 합칩니다. 질문 차선에는 1초 제한과 3회 연속 실패 시 30초 차단기를 적용합니다. 질문 차선이 응답하지 못해도 검색은 실패하지 않고 낱말 결과를 200으로 반환합니다. 상태는 `search-vectors` 헤더(`on`, `vectors_off`, `indexing`, `busy`, `breaker_open`, `timeout`, `rate_limited`, `provider_failed`)로 알립니다.
- **조직 설정 화면**: 조직 관리자는 `/org/{orgId}/embeddings`에서 공급자·모델·엔드포인트·키·"플랫폼으로 보내지 않음"을 설정하고 연결 시험을 실행할 수 있습니다. 지표는 `fvoci_search_requests_total`, `fvoci_search_request_duration_seconds`, `fvoci_search_empty_results_total`, `fvoci_search_vectors_total{used}`로 수집합니다.

| 키 | 환경 변수 | 타입 | 기본값 | 뜻과 범위 |
|---|---|---|---|---|
| `embed_url` | `FVOCI_EMBED_URL` | 문자열 | `""` | 플랫폼의 임베딩 서비스. 아래의 차선이 비었을 때 그 차선의 주소입니다. 비우면 플랫폼의 서비스가 없습니다 |
| `embed_query_url` | `FVOCI_EMBED_QUERY_URL` | 문자열 | `""` | 질문 차선(검색이 기다리는 질문, 1초 안에). 비우면 `embed_url` |
| `embed_index_url` | `FVOCI_EMBED_INDEX_URL` | 문자열 | `""` | 색인 차선(작업의 묶음, 한 번에 하나, 60초 안에). 비우면 `embed_url` |
| `embed_api_key` | `FVOCI_EMBED_API_KEY` | 문자열 | `""` | 두 차선에 보내는 Bearer 토큰. 공백 없는 ASCII 512자까지. 로그와 오류에 나오지 않습니다 |
| `embed_model` | `FVOCI_EMBED_MODEL` | 문자열 | `"BAAI/bge-m3"` | 플랫폼의 서비스가 쓰는 모델의 이름. 벡터마다 적히고, 바꾸면 그 서비스를 쓰는 조직의 벡터를 처음부터 다시 만듭니다 |

## 키: 조직의 로그인 공급자

각 공유 조직은 OIDC 공급자를 하나 등록할 수 있습니다(`PUT /api/v1/org/{orgId}/oidc`, 조직 관리자 권한).
서버가 공급자에 보내는 요청(discovery, 토큰 교환, JWKS 조회)은 HTTPS 공인 주소로만 연결하며 리다이렉트와 프록시 환경 변수를 쓰지 않습니다(응답 1 MiB, 총 10초, 연결 5초 상한).
공급자의 client secret은 `FVOCI_SECRET_KEY`로 AES-256-GCM 봉인해 저장합니다.

| 키 | 환경 변수 | 타입 | 기본값 | 뜻과 범위 |
|---|---|---|---|---|
| `oidc_allow_private_addresses` | `FVOCI_OIDC_ALLOW_PRIVATE_ADDRESSES` | 참·거짓 | `false` | 참이면 공인 주소가 아닌 곳(루프백, 사설망, 링크 로컬 등)의 공급자에도 붙습니다. 같은 망 안의 공급자를 쓰는 직접 설치를 위한 것입니다. 거짓이면 그런 주소로 풀리는 공급자는 저장도 로그인도 거절됩니다. `https`가 아닌 주소는 이것과 관계없이 거절됩니다 |
| `oidc_extra_ca_file` | `FVOCI_OIDC_EXTRA_CA_FILE` | 문자열 | `""` | OIDC 클라이언트가 시스템 루트에 더해 신뢰할 인증서의 PEM 파일 경로. 빈 값은 추가 없음. 읽을 수 없거나 유효한 인증서가 없으면 시작을 거절합니다 |
| `oidc_former_provider_days` | `FVOCI_OIDC_FORMER_PROVIDER_DAYS` | 정수(0 이상 1000000 이하) | `30` | 조직이 공급자를 다른 issuer로 옮긴 뒤 옛 공급자를 '연결용'으로 남겨 두는 날. 그동안 옛 공급자로는 로그인되지 않습니다. 새 공급자로 처음 들어온 사람이 옛 공급자에 한 번 로그인해 자기 계정을 이어받는 데만 쓰입니다. 조직 관리자가 일찍 끝낼 수 있고, 지나면 지워집니다. 0이면 남기지 않습니다 |

조직 관리자는 조직 화면의 통합 로그인(SSO) 절에서 공급자·자동 가입·콜백 주소를 설정합니다:

- **SSO 강제와 대기 설정 교체**: SSO 강제(`sso_required`)는 현재 저장된 공급자로 로그인한 세션에서만 켤 수 있습니다. 강제 중에 issuer, client ID, client secret을 바꾸면 즉시 덮어쓰지 않고 대기 설정으로 저장합니다. 관리자가 "새 설정으로 로그인해 보기"로 자기 계정 인증을 끝까지 마치면 한 트랜잭션으로 교체합니다. 다른 issuer로 옮길 때 새 공급자의 관리자 신원 연결은 현재 공급자 세션으로 5분 안에 돌아온 동일 브라우저에서만 허용합니다. 장애로 잠기면 로컬 관리 소켓의 `POST /api/v1/admin/orgs/{orgId}/sso/release`로 강제를 해제하십시오.
- **옛 공급자 연결 유예(`oidc_former_provider_days`)**: issuer를 바꾸면 기존 공급자 세션은 즉시 끝나며, 옛 공급자는 지정한 일수 동안 신규 로그인용이 아니라 기존 계정 연결 전용으로 남습니다. 새 공급자로 처음 들어온 사용자의 대기 세션은 브라우저 쿠키로 10분간 1회용으로 보관하며, "이미 계정이 있음(예전 로그인으로 잇기)"으로 옛 공급자 재인증을 거치면 기존 계정에 연결합니다. 만료·다른 브라우저·기간 종료·권한 없음 등 모든 거부 사유에는 동일한 `oidc_carry_over_refused` 응답을 반환합니다.
- **세션 종료와 감사 기록**: 공급자를 삭제·교체하거나 계정에서 OIDC 신원을 끊으면 해당 신원 세션과 WebSocket 연결을 즉시 종료합니다. 모든 공급자 변경·강제 전환·신원 연결은 조직 감사 로그에 남습니다.

## 키: 메일의 반송과 수신 거부

공급자가 알리는 반송(bounce)과 수신 거부 신고(complaint)를 받아 전역 억제 목록에 등록합니다.
보낼함을 비우는 서버는 모든 메일을 발송 직전에 억제 목록과 대조하고, 등록된 주소는 `suppressed`로 종료하며 손님 자식 링크를 회수합니다.
DB 장애나 5초(연결 획득 포함) 시간 초과로 억제 목록을 읽지 못하면 발송을 막지 않고(fail-open) 보낸 뒤 경고 로그와 `fvoci_mail_suppression_unread_total{cause}`(`error`·`timeout`) 지표를 올립니다.
억제 목록은 `FVOCI_SECRET_KEY` 기반 HMAC-SHA256 다이제스트(`hmac-sha256:<hex>`)만 저장하므로 원문 이메일 주소는 DB·운영자 화면·감사 로그에 남지 않습니다.

- **자동 등록 기준과 속도 제한**: 영구 반송(`Permanent`, `hard_bounce`)과 신고(`complaint`, `not-spam` 제외)는 즉시 등록합니다. 일시 반송(`soft_bounce`)은 `mail_soft_bounce_window_days` 안에 `mail_soft_bounce_threshold`회에 도달하면 등록합니다. 운영자는 `/admin` 메일 억제 탭에서 비밀번호 재확인과 사유 입력을 거쳐 조회·수동 등록·해제할 수 있으며, 운영자 감사 기록에 남습니다. 두 수신 경로는 주소당(IPv6는 `/64`) 분당 요청 600건·거절 20건으로 제한하며(초과 시 `429 Retry-After`), 미등록 토픽이나 미서명 요청은 공유 송신 IP 보호를 위해 한도에 세지 않습니다.
- **`POST /api/v1/mail-events/sns`**: Amazon SES의 SNS 알림을 받습니다. `mail_events_sns_topic_arns`에 등록된 토픽만 허용하며, 토픽 리전의 SNS 호스트에서 받은 X.509 인증서(최대 16 KiB, 공인 주소 전용)로 `SignatureVersion` 1·2 서명을 검증합니다. 등록된 토픽의 `SubscriptionConfirmation`은 `SubscribeURL` 형식을 검증한 뒤 자동으로 확인합니다. 인증서 URL이 4xx 등으로 거절되면 해당 URL은 5분 동안 다시 묻지 않는 음수 캐시에 넣어 403으로 거절합니다.
- **`POST /api/v1/mail-events/signed`**: 서명 웹훅을 직접 제공하지 않는 공급자의 이벤트를 운영자 중계가 `mail_events_secret` HMAC-SHA256으로 서명해 전달합니다. 헤더는 `Fvoci-Mail-Event-Timestamp`(±5분)와 `Fvoci-Mail-Event-Signature: sha256=<HMAC(<타임스탬프>.<본문>)>`입니다.
  - **본문 형식**: 본문은 최대 256 KiB JSON `{"id","provider","type","recipients"}`입니다. `provider`는 `"oci" | "cloudflare" | "relay"`, `type`은 `"hard_bounce" | "soft_bounce" | "complaint"` 가운데 하나입니다. `recipients`는 1–100명, `id`는 제어 문자 없는 1–200자입니다. 알 수 없는 필드는 거절합니다.
  - **중계의 응답 처리**: 중계는 `204`면 완료하고, `429`(`Retry-After` 대기)·`503`이면 같은 `id`로 재전송하며(같은 `id`는 1회만 처리), `403`이면 버리고 로그를 남깁니다.
  - **OCI Email Delivery 중계 구성**: OCI 콘솔에서 이메일 도메인마다 상세 페이지 → Logs → *Outbound Relayed*(`emaildelivery.emaildomain.outboundrelayed`) 로그를 켜십시오(켜기 전 사건은 남지 않습니다). Connector Hub로 해당 로그를 OCI Functions 함수(또는 Notifications 토픽의 Function 구독)에 넘기십시오. 함수에서는 `data.action`이 `bounce`·`complaint`인 기록만 아래 값으로 변환해 서명 전송하십시오(`relay`·`unsubscribe` 제외). `provider`는 `"oci"`, `id`는 로그 ID 또는 `data.messageId`+`data.action`, `recipients`는 `[data.recipient]`입니다. `type`은 `data.action`이 `complaint`이면 `complaint`이고, `bounce`이면 `data.errorType`의 `hard`를 `hard_bounce`로, `soft`를 `soft_bounce`로 바꾼 값입니다.
  - **Cloudflare Email Service 중계 구성**: Event Subscriptions에서 Email Sending의 `message.bounced`와 `message.complained`를 Cloudflare Queue에 구독하십시오. 큐를 읽는 Worker가 `cf.email.sending.message.bounced`(`payload.bounce.type == "hard"`이면 `hard_bounce`, 아니면 `soft_bounce`)와 `cf.email.sending.message.complained`(`complaint`)를 `provider: "cloudflare"`, `id: payload.eventId`, `recipients: [payload.recipient]`로 변환해 서명 전송하십시오(발송 API 2xx 응답의 `permanent_bounces`는 이미 영구 실패로 처리됩니다).
- **CDN·WAF 주의 사항**: 앞단 CDN·WAF는 두 경로의 `POST`를 캐시하지 말고 서명 헤더(`x-amz-sns-*`, `Fvoci-Mail-Event-*`)와 본문을 그대로 전달하십시오(`docs/fvoci-cdn.md` 참고). `docker/compose.yaml`은 `FVOCI_MAIL_EVENTS_SECRET`을 Docker secret으로 마운트합니다.

| 키 | 환경 변수 | 타입 | 기본값 | 뜻과 범위 |
|---|---|---|---|---|
| `mail_events_sns_topic_arns` | `FVOCI_MAIL_EVENTS_SNS_TOPIC_ARNS` | 문자열 목록(환경 변수는 쉼표로 가릅니다) | `[]` | SES가 반송과 신고를 게시하는 SNS 토픽의 ARN(`arn:aws:sns:<리전>:<12자리 계정>:<이름>`, 파티션은 `aws`·`aws-cn`·`aws-us-gov`). 비우면 SNS의 메시지를 받지 않습니다. ARN이 아니면 키를 말하며 시작하지 않습니다. 있으면 `FVOCI_SECRET_KEY`가 있어야 합니다 |
| `mail_events_secret` | `FVOCI_MAIL_EVENTS_SECRET` | 문자열 | `""` | 중계가 사건을 서명하는 비밀(공백 없는 ASCII 32자 이상, `openssl rand -hex 32`). 비우면 서명된 사건을 받지 않습니다. 짧거나 글자가 틀리면 값과 길이를 말하지 않는 오류로 시작하지 않습니다. 문자열이 아닌 값도 값을 되풀이하지 않고 시작하지 않습니다. 로그, 오류, `Debug`에 나오지 않습니다. 있으면 `FVOCI_SECRET_KEY`가 있어야 합니다. Docker에서는 `FVOCI_MAIL_EVENTS_SECRET_FILE`(secret)로 줍니다 |
| `mail_soft_bounce_threshold` | `FVOCI_MAIL_SOFT_BOUNCE_THRESHOLD` | 정수 | `3` | 창 안의 일시 반송이 몇 번이면 주소를 목록에 둘지 정합니다. `0`이면 일시 반송으로는 두지 않습니다(세기만 합니다) |
| `mail_soft_bounce_window_days` | `FVOCI_MAIL_SOFT_BOUNCE_WINDOW_DAYS` | 정수(1–90) | `7` | 일시 반송을 세는 창의 길이(일). 첫 반송부터 잽니다. 범위 밖이면 시작하지 않습니다 |

## 키: AI 도우미

AI 도우미는 공유 조직에서 아래 기능을 제공합니다:

- **문서 보조**: 카드·위키 페이지·학습 단원·저널 항목을 요약하고 다듬으며, 체크리스트를 만듭니다. 자가 점검 퀴즈는 학습 단원에서만 만듭니다. 다른 문서의 퀴즈 요청은 `400`으로 거절합니다.
- **할 일과 복습 카드 초안**: 카드·위키 페이지·학습 단원·공유 저널 항목에서 할 일을 최대 25개 뽑습니다. 플래시카드는 최대 20개를 뽑으며, 웹 앱은 저널 항목에서 플래시카드 초안을 제공하지 않습니다. 초안은 모두 선택된 상태로 나옵니다. 앱은 사용자가 확인한 초안만 카드로 만듭니다.
- **워크스페이스 Q&A**: `⌘J` 질문에 출처를 인용해 답하며, 답을 위키 페이지로 저장할 수 있습니다. 보드·위키·학습 문서와 워크스페이스에 공유된 논문을 근거로 씁니다. 저널과 여행은 읽지 않습니다.
- **보드 속성 자동 채우기**: 카드의 본문과 최근 댓글로 텍스트·다중 선택 속성을 채웁니다(한 번에 최대 20장). 결과를 카드에 바로 저장하는 쓰기 작업입니다.

할 일과 복습 카드 초안도 문서 보조와 같은 권한 검사와 시간당 요청 한도를 따릅니다.
조직 관리자가 조직 화면의 AI 절(`PUT /api/v1/org/{orgId}/ai`)에서 활성화하기 전에는 외부로 아무것도 전송하지 않습니다.
개인 공간(`내 공간`)의 AI 요청은 `403 ai_disabled`로 거절하며, 개인 일기 식별자 요청은 존재 여부와 무관하게 `404`로 거절합니다.

- **지원 공급자 6종**: 조직 관리자는 여섯 가지 공급자 가운데 하나를 선택할 수 있습니다. `anthropic`은 기본 Anthropic Messages API, `openai`는 OpenAI Chat Completions, `gemini`는 Google Gemini OpenAI 호환 API를 사용합니다. `openrouter`는 OpenRouter, `opencode`는 OpenCode Console(`pay_as_you_go` / `go`)을 사용합니다. `openai_compatible`은 조직이 지정한 HTTPS OpenAI 호환 엔드포인트를 사용하며 SSRF 공인 주소 가드를 적용합니다.
- **BYOK 우선순위와 보관**: 조직이 저장한 자체 API 키(BYOK)는 운영자 기본 키보다 우선합니다. 자체 키는 `FVOCI_SECRET_KEY`로 AES-256-GCM 봉인하며, `FVOCI_SECRET_KEY`가 없으면 409 `secret_key_required`로 거절합니다. 키는 응답·로그·오류·`Debug`에 출력하지 않습니다. 응답에는 끝 네 글자 표시 `…abcd`만 포함합니다.
- **OpenCode 제공자 규칙**: OpenCode 약관은 서면 승인 없이 제3자 재제공을 금지합니다. 따라서 `ai_api_url`과 `anthropic_api_url`은 `opencode.ai` 및 하위 도메인을 서버 기본값으로 거절합니다. 조직이 `opencode` 공급자(대화 식별자 `x-opencode-session: ses_<id>`)를 선택하려면 해당 조직이 운영자 본인의 인스턴스 조직(`isInstanceOrg: true`)이거나, 서버 운영자가 `/admin`에서 서면 승인(`PUT /api/v1/operator/orgs/{orgId}/opencode-approval`: 승인 참조·승인일·선택 만료일·감사 사유)을 기록해 유효 상태여야 합니다. 승인을 철회(`DELETE .../opencode-approval`)하면 같은 트랜잭션에서 해당 조직의 `opencode` 설정과 봉인된 키를 함께 삭제합니다.
- **공급자에게 보내는 내용**: 기능마다 보내는 내용이 다릅니다. 요청자가 열람할 수 있는 내용만 보냅니다.
  - **문서 보조와 초안**: 문서 제목과 평문 본문(합쳐서 최대 6만 자), 그 문서에 첨부된 파일의 이름과 추출 텍스트(합쳐서 최대 24 KiB), 사용자 프롬프트를 보냅니다. 첨부 파일은 기본으로 포함하며, 사용자가 **첨부 문서 포함**을 끄면 보내지 않습니다. 웹 앱에서 본문 일부를 골라 초안을 만들면 고른 부분만 보내고, 첨부 파일은 보내지 않습니다. API로 직접 요청할 때는 `excerpt`를 보내도 첨부 파일을 기본으로 포함합니다. 첨부 파일을 빼려면 `includeAttachments: false`를 함께 보내십시오. 응답은 제안이며 문서를 직접 바꾸지 않습니다.
  - **워크스페이스 Q&A**: 질문(최대 1,000자)과 질문에 맞는 발췌를 최대 8개 보냅니다. 발췌는 하나에 1,500자, 합쳐서 12,000자까지입니다. 발췌마다 문서 제목과 그 문서가 든 보드·위키·강좌의 제목을 함께 보냅니다. 워크스페이스 전체에 질문하면 공유된 논문의 발췌(최대 3편)를 논문 제목·인용 키와 함께 보냅니다.
  - **보드 속성 자동 채우기**: 카드마다 제목, 본문(최대 6,000자), 최근 댓글(최대 10개, 하나에 500자)을 보냅니다. 채울 속성의 이름과 선택지, 사용자가 적은 지시문도 보냅니다. 서버는 형식에 맞는 값을 사용자 확인 단계 없이 카드에 저장합니다. 저장하기 전에 값을 다시 확인하고, 실행하는 동안 바뀐 값이 있는 카드는 건너뜁니다. 다만 확인과 저장은 별개의 단계입니다. 그 사이에 다른 사람이 바꾼 값은 덮어쓸 수 있습니다.
- **문서 보조의 SSE와 Traefik `:443` 장시간 전송 설정**: 문서 보조 응답은 Server-Sent Events(SSE)로 흐릅니다. 전체 10분, 침묵 1분(15초마다 `: ping` 전송), 연결 10초, 키 시험 15초 상한을 둡니다. 앞단 Traefik v3(`entryPoints.websecure` `:443`, `docker/traefik/traefik.yaml`)는 아래와 같이 설정하십시오:
  - `transport.respondingTimeouts.readTimeout: "0s"`(`idleTimeout: "180s"`)로 설정하십시오. `readTimeout`은 요청을 본문까지 읽는 시간을 제한합니다. 기본값(`60s`)을 두면 60초를 넘는 파일 업로드와 WebDAV `PUT`이 끊깁니다.
  - `writeTimeout`은 기본값(`0s`, 제한 없음)으로 두십시오. 파일 다운로드, 아카이브 내보내기, SSE처럼 응답이 오래 걸리는 요청은 `readTimeout`이 아니라 `writeTimeout`과 CDN의 응답 타임아웃이 제한합니다(`docs/fvoci-cdn.md` 참고).
  - `/api/v1/*`에 `buffering` 미들웨어를 붙이지 마십시오(서버는 `X-Accel-Buffering: no` 전송).
  - `fvoci-compress`는 텍스트·JSON·SVG만 포함하는 `includedContentTypes`로 `text/event-stream`을 제외하십시오.

| 키 | 환경 변수 | 타입 | 기본값 | 뜻과 범위 |
|---|---|---|---|---|
| `ai_provider` | `FVOCI_AI_PROVIDER` | 문자열 | `"anthropic"` | 운영자의 기본 AI 제공자 형식(`"anthropic"` 또는 `"openai_compatible"`). 자체 키를 저장하지 않은 조직이 이 기본값을 씁니다 |
| `ai_api_url` | `FVOCI_AI_API_URL` | 문자열 | `""` | `ai_provider`가 `"openai_compatible"`일 때 쓰는 기본 주소(`https://` 또는 `http://`, 경로 포함 가능, 자격·질의·조각 없이). 사설 주소(자체 호스팅 vLLM·llama-server 등)를 허용하되 `opencode.ai` 호스트는 거부합니다 |
| `ai_api_key` | `FVOCI_AI_API_KEY` | 문자열 | `""` | `ai_provider`가 `"openai_compatible"`일 때 운영자의 API 키. 비우면 조직의 키만 씁니다. 공백 없는 ASCII 512자까지 |
| `ai_default_model` | `FVOCI_AI_DEFAULT_MODEL` | 문자열 | `""` | `ai_provider`가 `"openai_compatible"`일 때 기본 모델 ID |
| `opencode_api_url` | `FVOCI_OPENCODE_API_URL` | 문자열 | `"https://opencode.ai"` | `OpenCode` API의 호스트 주소(`https://호스트[:포트]`, 경로·질의·자격 없이; `http`는 루프백 IP만 허용). 인스턴스 조직과 서면 승인을 받은 조직의 `opencode` 제공자에서만 씁니다 |
| `anthropic_api_key` | `FVOCI_ANTHROPIC_API_KEY` | 문자열 | `""` | 운영자의 Anthropic API 키. 키를 저장하지 않은 조직이 켜면 이것을 씁니다. 비우면 조직의 키만 씁니다. 공백 없는 ASCII 512자까지. Docker에서는 `FVOCI_ANTHROPIC_API_KEY_FILE`(secret)로 줍니다 |
| `anthropic_api_url` | `FVOCI_ANTHROPIC_API_URL` | 문자열 | `"https://api.anthropic.com"` | API의 주소(`https://호스트[:포트]`, 경로·질의·자격 없이). `http`는 루프백 IP로 쓴 주소(`127.0.0.1`, `[::1]`)만 받습니다 |
| `anthropic_default_model` | `FVOCI_ANTHROPIC_DEFAULT_MODEL` | 문자열 | `""` | 조직이 모델을 고르지 않았을 때 쓰는 모델. 비우면 `claude-opus-5-5` |
| `ai_requests_per_user_hour` | `FVOCI_AI_REQUESTS_PER_USER_HOUR` | 정수 | `30` | 한 사람이 한 시간에 할 수 있는 도우미 요청(키 시험 포함, 모든 조직을 합쳐). 넘으면 429와 `Retry-After`. `0`이면 한도가 없습니다 |
| `ai_requests_per_org_hour` | `FVOCI_AI_REQUESTS_PER_ORG_HOUR` | 정수 | `200` | 한 조직의 구성원이 함께 한 시간에 할 수 있는 도우미 요청. `0`이면 한도가 없습니다 |

## 키: 여행 지도·지리 프록시 (Google Maps Platform)

여행(`Trip`) 컨테이너의 장소 검색(Places API New), 경로 계산(Routes API), 정적 지도(Maps Static API)는 브라우저의 엄격한 CSP(`script-src 'self'`, `connect-src 'self'`, `img-src 'self' blob:`)를 유지한 채 서버가 대행(프록시)합니다.
조직 관리자가 `PUT /api/v1/org/{orgId}/geo-settings`로 조직 키(BYOK, `FVOCI_SECRET_KEY` AES-256-GCM 봉인)를 저장하거나 운영자 키(`google_maps_api_key`)를 쓰며, 조직 키가 운영자 키보다 우선합니다.
개인 공간(`내 공간`)의 여행은 기본으로 외부 전송이 꺼져 있으며(여행 설정 `allow_external_geo`), 본인이 명시적으로 켤 때만 프록시를 부릅니다.
키가 없거나 외부 전송이 꺼져 있어도 경로 계산은 순수 Rust Haversine 추정과 내장 벡터 지도로 자동 폴백합니다.

| 키 | 환경 변수 | 타입 | 기본값 | 뜻과 범위 |
|---|---|---|---|---|
| `google_maps_api_key` | `FVOCI_GOOGLE_MAPS_API_KEY` | 문자열 | `""` | 운영자의 Google Maps Platform API 키. 조직 BYOK 키가 없을 때 사용합니다. 비우면 조직 키만 사용합니다. 공백 없는 ASCII 512자까지이며 로그·오류·`Debug`에 남기지 않습니다 |
| `google_places_api_url` | `FVOCI_GOOGLE_PLACES_API_URL` | 문자열 | `"https://places.googleapis.com"` | Google Places API (New) 기준 주소(`https://호스트[:포트]`, `http`는 루프백 IP만 허용) |
| `google_routes_api_url` | `FVOCI_GOOGLE_ROUTES_API_URL` | 문자열 | `"https://routes.googleapis.com"` | Google Routes API 기준 주소(`https://호스트[:포트]`, `http`는 루프백 IP만 허용) |
| `google_static_maps_api_url` | `FVOCI_GOOGLE_STATIC_MAPS_API_URL` | 문자열 | `"https://maps.googleapis.com"` | Google Maps Static API 기준 주소(`https://호스트[:포트]`, `http`는 루프백 IP만 허용) |
| `geo_requests_per_user_hour` | `FVOCI_GEO_REQUESTS_PER_USER_HOUR` | 정수 | `60` | 운영자 키 사용 시 한 사람이 한 시간에 할 수 있는 지리 프록시 요청 수. 넘으면 429와 `Retry-After`. `0`이면 한도가 없습니다 |
| `geo_requests_per_org_hour` | `FVOCI_GEO_REQUESTS_PER_ORG_HOUR` | 정수 | `300` | 운영자 키 사용 시 한 조직이 함께 한 시간에 할 수 있는 지리 프록시 요청 수. `0`이면 한도가 없습니다 |

## 키: 조직의 요금제

| 키 | 환경 변수 | 타입 | 기본값 | 뜻과 범위 |
|---|---|---|---|---|
| `entitlements` | `FVOCI_ENTITLEMENTS` | 문자열 | `"off"` | 조직을 요금제(등급과 재정의)로 묶을지 정합니다. `off`면 어느 조직도 요금제로 거절하지 않습니다: 모든 수가 무제한이고 모든 `can_*`이 참이며 이 표 밖의 서버 한도(`max_file_bytes`, `max_org_storage_bytes` 등)만 겁니다. `on`이면 조직마다 제 요금제가 서버 한도 안에서 겁니다. 그 밖의 값은 시작 오류입니다 |
| `edu_domains_allow` | `FVOCI_EDU_DOMAINS_ALLOW` | 문자열 목록 | `[]` | EDU 셀프 인증에서 학술 도메인으로 추가 허용할 DNS 접미사 목록(환경 변수에서는 쉼표 구분). 서버 시작 시 IDNA ASCII·소문자·끝점 제거 후 온전한 DNS 레이블 단위로만 일치합니다. 올바르지 않은 도메인 이름은 시작 오류입니다 |
| `edu_domains_deny` | `FVOCI_EDU_DOMAINS_DENY` | 문자열 목록 | `[]` | 기본 학술 도메인 규칙이나 `edu_domains_allow`에 맞더라도 EDU 셀프 인증에서 거절할 DNS 접미사 목록(환경 변수에서는 쉼표 구분). 온전한 레이블 단위로 일치하며 항상 허용보다 우선합니다 |
| `edu_orgs_per_user` | `FVOCI_EDU_ORGS_PER_USER` | 정수(1–100) | `2` | 인증된 사용자 한 명 또는 학술 이메일 주소 하나가 동시에 유지할 수 있는 활성 EDU 조직의 최대 수. 0이거나 100 초과면 시작 오류입니다 |
| `form_badge_url` | `FVOCI_FORM_BADGE_URL` | 문자열 | `"https://fvoci.com"` | 공개 입력 양식(`/forms/{token}`) 하단의 "Powered by FVOCI" 링크 대상. 사용자 정보(`@`)·질의 문자열(`?`)·조각(`#`)·공백이 없는 `https://` URL이어야 하며, 어긋나면 시작 오류입니다 |

요금제는 데이터로 관리합니다.
6개 등급(`free`, `edu`, `edu_pro`, `team`, `team_pro`, `enterprise`)의 정액(flat) 값과 좌석당(per-seat) 증분 및 손익분기 좌석 수는 데이터베이스에 저장합니다. 조직마다 등급·과금 방식(`billing_mode`: `flat` | `per_seat`)·계약 좌석 수(`licensed_seats`)·재정의를 한 묶음으로 보관합니다.
실제 적용 한도는 서버 설정 한도와 요금제 한도 중 더 작은 값입니다.

`per_seat(N)`은 `edu_pro`(1–6석, 7석 이상 정액 전환), `team`(1–4석, 5석 이상 정액 전환), `team_pro`(1–5석, 6석 이상 정액 전환)에 적용합니다.
좌석 수에 비례해 멤버(`N`), 저장 용량(`min(N × 좌석당, 정액)`), 월간 메일·양식(`min(N × 좌석당, 정액)`)만 조정하며, 등급의 모든 기능 플래그(`can_*`)는 1석 유료 조직에서도 축소하지 않습니다.

| 기능 | FREE | EDU | EDU_PRO (정액 / 좌석당) | TEAM (정액 / 좌석당) | TEAM_PRO (정액 / 좌석당) | ENTERPRISE |
|---|---|---|---|---|---|---|
| 멤버(`max_members`) | 3 | 5 | 무제한 / `N`(1–6) | 무제한 / `N`(1–4) | 무제한 / `N`(1–5) | 무제한 |
| 저장 용량(`max_storage_bytes`) | 2 GiB | 10 GiB | 300 GiB / 40 GiB×N | 500 GiB / 50 GiB×N | 1 TiB / 120 GiB×N | 3 TiB(재정의 가능) |
| 파일 하나(`max_file_bytes`) | 50 MiB | 250 MiB | 5 GiB | 5 GiB | 5 GiB | 5 GiB |
| 양식 카드/월(`form_submissions_per_month`) | 200 | 1,000 | 10,000 / 1,500×N | 20,000 / 2,500×N | 50,000 / 6,000×N | 무제한 |
| 워크스페이스 메일/월(`workspace_mail_per_month`) | 300 | 1,000 | 10,000 / 1,500×N | 20,000 / 2,500×N | 50,000 / 6,000×N | 무제한 |
| 휴지통 보존 일수(`trash_retention_days`) | 7일 | 14일 | 180일 | 90일 | 365일 | 무기한 |
| 멤버당 API 토큰(`max_api_tokens_per_member`) | 1 | 2 | 무제한 | 무제한 | 무제한 | 무제한 |
| 양식 배지 숨김(`can_hide_form_badge`) | 아니오 | 아니오 | 예 | 예 | 예 | 예 |
| 감사 로그 내보내기(`can_export_audit_log`) | 아니오 | 아니오 | 예 | 아니오 | 예 | 예 |
| BYOK 임베딩(`can_use_byok_embeddings`) | 아니오 | 예 | 예 | 예 | 예 | 예 |
| 호스팅 임베딩(`can_use_hosted_embeddings`) | 아니오 | 아니오 | 예 | 예 | 예 | 예 |
| 프라이빗 임베딩 강제(`can_enforce_private_embeddings`) | 아니오 | 아니오 | 아니오 | 아니오 | 아니오 | 예 |
| HWP RAG(`can_use_hwp_rag`) | 아니오 | 예 | 예 | 예 | 예 | 예 |
| HWP Studio 편집(`can_edit_hwp_studio`) | 아니오 | 아니오 | 예 | 예 | 예 | 예 |
| DOI/arXiv 수집(`can_ingest_doi_arxiv`) | 아니오 | 예 | 예 | 예 | 예 | 예 |
| FSRS 복습(`can_use_fsrs`) | 아니오 | 예 | 예 | 예 | 예 | 예 |
| 리비전 봉인(`can_seal_revisions`) | 아니오 | 아니오 | 예 | 아니오 | 예 | 예 |
| 보드 자동화(`can_use_board_automations`) | 아니오 | 아니오 | 아니오 | 예 | 예 | 예 |
| 조직 웹훅(`can_use_org_webhooks` / `max_org_webhooks`) | 아니오 / 0 | 아니오 / 0 | 아니오 / 0 | 예 / 무제한(서버 10) | 예 / 무제한(서버 10) | 예 / 무제한(서버 10) |
| SSO 강제(`can_require_sso`) | 아니오 | 아니오 | 아니오 | 아니오 | 예 | 예 |
| 엔터프라이즈 정책·멀티 IdP(`can_manage_enterprise_policies`) | 아니오 | 아니오 | 아니오 | 아니오 | 아니오 | 예 |

- **전환 유예와 모드 동작**: `entitlements`를 `on`으로 바꿔도 기존 데이터나 설정을 지우거나 숨기지 않고 신규 증가만 제한합니다. `off`와 `on` 사이를 바꾸면 그 시각을 기록해 새 보존 일수만큼 휴지통·미참조 파일 유예 기간을 보장합니다. `off` 상태에서는 사용량 집계를 갱신하지 않습니다.
- **기본 요금제와 운영자 조정**: 새 공유 조직은 `FREE` 정액으로 시작합니다. 개인 공간은 `on` 상태에서 `FREE`의 저장 용량·단일 파일 크기·휴지통 보존 일수(7일)를 따르고, 호스팅 임베딩·SSO 강제·조직 웹훅·엔터프라이즈 정책 기능은 꺼집니다. 운영자는 `/admin`의 "요금제" 탭(`operatorSetOrgEntitlements`)에서 감사 사유와 함께 등급·과금 방식·좌석 수·재정의를 변경할 수 있습니다.
- **제한 거절 응답**: 요금제 제한에 걸리면 403(`reason: plan_limit`, `capability`)으로 거절합니다. HWP Studio 편집(`can_edit_hwp_studio`)이 꺼져 있으면 `.hwp`·`.hwpx` 파일은 읽기 전용 미리보기와 다운로드만 허용하며 편집 잠금·새 판 저장·복원을 403으로 거절합니다. HWP RAG(`can_use_hwp_rag`)가 꺼져 있으면 논문 서재의 한글 문서는 내용 기준으로 건너뛰며(`skipReason: plan_limit`) `.docx`는 모든 등급에서 색인합니다.
- **SSO 강제와 휴지통 보존**: `sso_required`와 SSO 도메인 인증은 `can_require_sso`(`TEAM_PRO`, `ENTERPRISE`)가 필요합니다. `entitlements = on`에서는 조직별 `trash_retention_days`를 휴지통과 미참조 파일 정리에 적용합니다. 무기한 보관은 `ENTERPRISE` 등급의 기본값이며, 조직에 재정의한 일수가 있으면 그 일수를 따릅니다. 보존 일수가 짧아지면 바뀐 시각을 기준으로 유예 기간을 둡니다.
- **EDU 셀프 인증**: 이메일 인증이 완료된 `FREE` 공유 조직 관리자가 학술 이메일(`*.edu`, `*.ac.<cc>`, `*.edu.<cc>` 및 `edu_domains_allow`/`edu_domains_deny` 기준)로 인증(`requestEduVerification` → `completeEduVerification`)을 마치면 `EDU` 정액으로 전환됩니다. 원문 학술 주소는 저장하지 않고 `FVOCI_SECRET_KEY`(`edu-verification-address/v1`) 기반 HMAC-SHA256 다이제스트만 저장하며, 사용자와 학술 주소당 활성 EDU 조직은 최대 `edu_orgs_per_user`개까지입니다.
- **공개 양식 배지 · 감사 로그 보존 및 내보내기 · 월간 집계**: `can_hide_form_badge` 허용 조직만 공개 양식 배지를 숨길 수 있습니다. 조직 감사 로그는 현재 모든 요금제에서 자동으로 삭제하지 않고 그대로 보존합니다. `can_export_audit_log` 허용 조직 관리자는 `GET /api/v1/org/{orgId}/audit/export`로 감사 로그 전체를 스트리밍 JSONL(`.jsonl`)로 내려받을 수 있으며 내보내기 자체도 감사 로그에 남습니다. 양식(10% 유예 후 429 `form_quota`)과 워크스페이스 메일(`invitation`, `due_reminder`만 집계, 법정·보안 메일 면제)은 UTC 월별로 집계합니다.
- **비식별 일별 제품 통계**: 주기 작업이 공유 조직만의 일별 집계(날짜, 지표, 구간, 개수)를 기록하며 개인 공간과 일기는 제외합니다. 클라이언트 비콘·쿠키·이벤트 스트림을 쓰지 않으며 식별자·이메일·IP·자유 텍스트를 저장하지 않습니다. 조직 수가 5 미만인 칸은 1차 억제로 비워 두고 역산 방지를 위해 2차 억제를 함께 적용합니다. 집계 행은 영구 보관되며 운영자는 `/admin`(`GET /api/v1/operator/stats`)에서 최근 집계를 확인합니다. 이에 따른 법적 분류와 고지는 운영자가 결정합니다.

## 키: 조직의 웹훅

공유 조직의 관리자는 `/api/v1/org/{orgId}/webhooks`로 조직당 최대 10개의 웹훅 엔드포인트를 등록할 수 있습니다(개인 공간은 404).
구독 가능 이벤트는 `card.created`, `card.updated`, `card.deleted`, `comment.added`, `form.submitted`, `member.joined`, `member.left`(`member.*`는 조직 전체 엔드포인트만 구독 가능)이며 페이로드 형식 프리셋(`fvoci`, `slack`, `discord`)을 선택할 수 있습니다.
페이로드 본문은 식별자(ID)만 담고 제목·본문·댓글 원문은 싣지 않으며, 보드 통째 복사·템플릿·가져오기로 만든 카드는 `card.created`를 보내지 않습니다(개별 카드 복사·반복 카드 생성은 발송).
개인 공간과 일기는 웹훅을 등록할 수 없고 이벤트도 생성하지 않습니다.

- **전달과 공정성**: 변경을 저장하는 트랜잭션에서 배달 대기열에 기록하고, 서버가 대기열에서 꺼내 JSON `POST`로 보냅니다. 동시 전송은 전체 16건, 엔드포인트당 2건, 조직당 4건이며 가장 오래 미처리된 조직을 우선합니다. 미완료 재전송 배달이 조직당 100건에 이르면 추가 재전송 요청을 `429 webhook_redeliveries_pending`으로 거절합니다.
- **서명과 비밀 회전**: 서명 비밀(`whsec_...`)은 `FVOCI_SECRET_KEY`로 AES-256-GCM 봉인합니다(키 미설정 시 `409 secret_key_required`). 요청에는 `fvoci-event-id`(중복 제거 키)와 `fvoci-signature: t=<유닉스 초>,v1=<HMAC-SHA256>` 헤더를 붙입니다. 비밀을 회전하면 24시간 동안 직전 비밀의 `v1` 서명도 함께 보내며, 24시간 안에 다시 회전하면 그 앞의 비밀은 즉시 중단합니다.
- **재시도·이그레스 보호**: 비-2xx·시간 초과·연결 오류·3xx(리다이렉트 금지)는 지수 백오프(30초~6시간, 지터)로 `webhook_max_attempts`까지 재시도합니다. 연속 실패가 `webhook_disable_after_failures`에 이르면 엔드포인트를 비활성화한 뒤 조직 관리자에게 알립니다(`webhook_disabled`). 엔드포인트 주소는 `https`(대소문자 무관)·사용자 정보(`@`) 금지·포트 제한 없음·공인 주소 규칙을 따르며 확인한 IP에만 연결합니다.

| 키 | 환경 변수 | 타입 | 기본값 | 뜻과 범위 |
|---|---|---|---|---|
| `webhook_allow_private_addresses` | `FVOCI_WEBHOOK_ALLOW_PRIVATE_ADDRESSES` | 참·거짓 | `false` | 참이면 공인 주소가 아닌 곳(루프백, 사설망, 링크 로컬)과 평문 `http` 엔드포인트도 등록하고 보냅니다. 사설망 직접 설치 환경에서 사용합니다 |
| `webhook_timeout_seconds` | `FVOCI_WEBHOOK_TIMEOUT_SECONDS` | 정수 | `10` | 한 번의 웹훅 전달(연결+응답) 제한 시간(1–60초) |
| `webhook_max_attempts` | `FVOCI_WEBHOOK_MAX_ATTEMPTS` | 정수 | `12` | 이벤트 하나당 최대 전송 시도 횟수(1–30). 모두 실패하면 관리자가 배달 기록에서 재전송할 수 있습니다 |
| `webhook_disable_after_failures` | `FVOCI_WEBHOOK_DISABLE_AFTER_FAILURES` | 정수 | `50` | 한 엔드포인트에서 이 횟수만큼 연속 실패하면 서버가 엔드포인트를 비활성화합니다(1 이상) |
| `webhook_retention_days` | `FVOCI_WEBHOOK_RETENTION_DAYS` | 정수 | `14` | 완료·실패 배달 기록 및 비활성 엔드포인트 대기 배달의 보존 일수(1–365) |

## 키: 리더

공유 워크스페이스의 리더(`/api/v1/w/{workspaceId}/reader/…`)는 구성원이 입력한 웹 페이지와 RSS·Atom 피드를 서버가 대신 가져옵니다(개인 공간에는 리더를 두지 않습니다).
웹훅과 같은 이그레스 보호를 적용해 `https` 공인 주소와 최대 3회 리다이렉트만 허용합니다. 쿠키·자격 증명·리퍼러는 보내지 않습니다. 상한은 요청당 10초·5 MiB, 사용자당 분당 30회(쉬었다가 한 번에 최대 10회)입니다.

| 키 | 환경 변수 | 타입 | 기본값 | 뜻과 범위 |
|---|---|---|---|---|
| `reader_allow_private_addresses` | `FVOCI_READER_ALLOW_PRIVATE_ADDRESSES` | 참·거짓 | `false` | 참이면 공인 주소가 아닌 곳(루프백, 사설망, 링크 로컬)과 평문 `http`의 페이지·피드도 가져옵니다. 같은 망 안의 것을 읽는 직접 설치를 위한 것입니다 |

## 키: 벡터 지도 베이스맵 (PMTiles)

여행 경로 지도(`TripRouteMap`), 보드 지도 보기, 카드·도감 위치 지도는 자체 호스팅 벡터 베이스맵(`planet.pmtiles`, PBF 글꼴 글리프, 라이트·다크 스프라이트)을 사용합니다.
브라우저는 **동일 출처(same-origin)** 또는 운영자가 직접 통제하는 **자사 HTTPS 베이스맵 출처**(예: 전용 R2 사용자 지정 도메인 `https://maps.fvoci.com`)에서만 베이스맵을 읽으며, 제3자 타일·글꼴 서버에 연결하지 않습니다.
`https://` 주소는 **반드시 운영자가 직접 통제하는 자사 호스트**여야 합니다. 제3자 타일 CDN은 쓰지 마십시오. 바이트 범위 요청이 개인 공간 여행을 포함한 지도 뷰포트와 클라이언트 IP를 드러내기 때문입니다.
베이스맵 저장소는 조직 파일 저장소(`file_storage_path`, `file_storage_s3`)와 물리적·논리적으로 분리되어 있으며 조직 저장 용량이나 파일 정리 대상에 포함하지 않습니다.

- **로컬 개발·오프라인·폐쇄망 설치**: `map_base_path`를 기본값 `"/api/geo"`로 두고 `map_tiles_storage`를 `"local"`(`map_tiles_path` 지정) 또는 `"s3"`(전용 `fvoci-maps` 버킷)로 설정하십시오. `/api/geo/planet.pmtiles`는 최대 `4 MiB` 단일 `Range` 요청만 `206 Partial Content`로 스트리밍하며, 전체 다운로드나 `4 MiB` 초과 범위는 `416`으로 거절합니다.
- **권장 운영 환경(Worker 없는 R2 사용자 지정 도메인 직접 서빙)**: 전용 `fvoci-maps` R2 버킷에 운영자 소유의 사용자 지정 도메인(예: `https://maps.fvoci.com` 또는 무중단 교체를 위한 버전 경로 `https://maps.fvoci.com/v4`)을 연결하십시오.
  - **버킷 CORS와 WAF**: 버킷 CORS와 무료 Cloudflare WAF·Cache Rules를 적용하십시오. CORS에는 `AllowedOrigins`(앱 출처만 허용), `AllowedMethods: ["GET", "HEAD"]`, `AllowedHeaders: ["Range", "If-None-Match", "If-Match"]`를 지정하십시오. `ExposeHeaders: ["ETag", "Content-Length", "Content-Range", "Accept-Ranges"]`도 지정하십시오. 이 값은 PMTiles 4.5.0의 아카이브 교체 감지 및 `416` 복구에 필수입니다.
  - **서버 설정**: 서버에 `FVOCI_MAP_BASE_PATH="https://maps.fvoci.com"`, `FVOCI_MAP_TILES_STORAGE="none"`을 설정하십시오. 서버는 `index.html`의 `Content-Security-Policy` `connect-src`에 해당 단일 출처만 자동 추가합니다. 웹 클라이언트는 `credentials: 'omit'`으로 쿠키·공유 토큰 없이 요청합니다. 이 구성은 Worker, CloudFront `/tiles/*` 송신(egress), Cloudflare Tunnel을 거치지 않습니다.
- **선택 동일 출처 엣지 경로(`/tiles`)**: Cloudflare Worker/규칙으로 동일 출처 `/tiles/*`를 전용 `fvoci-maps` R2 버킷에 연결하는 경우 `FVOCI_MAP_BASE_PATH="/tiles"`, `FVOCI_MAP_TILES_STORAGE="none"`을 설정하십시오(`connect-src 'self'` 유지).

| 키 | 환경 변수 | 타입 | 기본값 | 뜻과 범위 |
|---|---|---|---|---|
| `map_base_path` | `FVOCI_MAP_BASE_PATH` | 문자열 | `"/api/geo"` | 브라우저에 노출하는 벡터 베이스맵 기준 경로 또는 운영자 통제 자사 HTTPS 출처(`GET /api/v1/client-config`, `GET /api/v1/ping`의 `mapBasePath`). `""`(비활성화), `/`로 시작하는 동일 출처 경로(`/api/geo`, `/tiles`), 또는 운영자가 직접 통제하는 `https://` URL(예: `https://maps.fvoci.com`, 버전 접두사 `https://maps.fvoci.com/v4`)을 허용합니다. `server_url`이 비-HTTPS(`http://`)인 로컬 시험 환경에서만 루프백 `http://127.0.0.1[:포트]`와 `http://localhost[:포트]`를 허용합니다(`server_url`이 `https://`이면 평문 루프백 `http://`도 시작 오류). 절대 URL을 지정하면 서버가 해당 단일 출처만 `index.html` CSP `connect-src`에 자동 추가하고 브라우저는 `credentials: 'omit'`으로 요청합니다. `//`·빈 호스트(`https:///...`)·IPv6 리터럴(`[...]`)·비루프백 `http://`·자격 증명(`user:pass@`)·와일드카드(`*`)·`.`/`..` 및 퍼센트 인코딩 탐색(`%2e`, `%2E`)·빈 조각(`//`)·질의·조각·역슬래시는 시작 오류입니다. `"/api/geo"`가 아닌 값(예: `https://maps.fvoci.com`, `"/tiles"`, `""`)을 쓰면서 `map_tiles_storage`를 `"none"` 이외로 두면 시작 오류입니다 |
| `map_tiles_storage` | `FVOCI_MAP_TILES_STORAGE` | 문자열 | `"none"` | 서버가 `/api/geo/*`를 읽는 읽기 전용 저장소 종류. `"none"`(서버 미제공, R2 사용자 지정 도메인 직접 서빙·엣지 `/tiles` 또는 SVG 폴백), `"local"`(로컬 디렉터리), `"s3"`(전용 S3/R2 버킷) 가운데 하나. 다른 값이나 `map_base_path != "/api/geo"`와의 조합은 시작 오류입니다 |
| `map_tiles_path` | `FVOCI_MAP_TILES_PATH` | 문자열 | `""` | `map_tiles_storage`가 `"local"`일 때 필수. `planet.pmtiles`·`fonts/`·`sprites/`가 들어 있는 디렉터리 경로. 심볼릭 링크를 푼 절대 경로 기준으로 조직 파일 저장소(`file_storage_path`)나 임시 정리 디렉터리(`tmp_path`·`.tmp`의 `uploads`/`exports`)와 겹치면(`file_storage`가 `"s3"`일 때도 포함) 시작 오류입니다 |
| `map_tiles_s3_bucket` | `FVOCI_MAP_TILES_S3_BUCKET` | 문자열 | `"fvoci-maps"` | `map_tiles_storage`가 `"s3"`일 때 읽는 전용 S3/R2 버킷 이름. 전용 버킷(`fvoci-maps` 등) 사용을 권장하며, 같은 엔드포인트의 `file_storage_s3.bucket`을 공유할 때는 `map_tiles_s3_key_prefix`와 `file_storage_s3.key_prefix`가 서로 겹치지 않아야 합니다(겹치면 시작 오류입니다) |
| `map_tiles_s3_key_prefix` | `FVOCI_MAP_TILES_S3_KEY_PREFIX` | 문자열 | `""` | `map_tiles_storage`가 `"s3"`일 때 베이스맵 버킷 안 객체 키 접두사(예: `"v4"`). 비어 있으면 버킷 루트에서 `planet.pmtiles`·`fonts/`·`sprites/`를 읽습니다. 빈 조각(`//`)·`.`·`..`·역슬래시는 시작 오류입니다 |
| `map_tiles_s3_endpoint` | `FVOCI_MAP_TILES_S3_ENDPOINT` | 문자열 | `""` | `map_tiles_storage`가 `"s3"`일 때 S3/R2 엔드포인트(`호스트[:포트]`). 비어 있으면 `file_storage_s3.endpoint`를 이어받습니다 |
| `map_tiles_s3_region` | `FVOCI_MAP_TILES_S3_REGION` | 문자열 | `""` | `map_tiles_storage`가 `"s3"`일 때 S3/R2 리전(R2는 `"auto"`). 비어 있으면 `file_storage_s3.region`을 이어받습니다 |
| `map_tiles_s3_https` | `FVOCI_MAP_TILES_S3_HTTPS` | 참·거짓 | `true` | `map_tiles_s3_endpoint`가 설정됐을 때 HTTPS 사용 여부(`false`는 로컬 테스트용 평문 HTTP). `map_tiles_s3_endpoint`가 비어 있으면 `file_storage_s3.https`를 이어받습니다 |
| `map_tiles_s3_access_key_id` | `FVOCI_MAP_TILES_S3_ACCESS_KEY_ID` | 문자열 | `""` | `map_tiles_storage`가 `"s3"`일 때 베이스맵 전용 최소 권한 읽기 자격의 액세스 키 ID. `map_tiles_s3_secret_access_key`와 둘 다 비어 있으면 `file_storage_s3` 자격을 이어받고, 하나만 채우면 시작 오류입니다 |
| `map_tiles_s3_secret_access_key` | `FVOCI_MAP_TILES_S3_SECRET_ACCESS_KEY` | 문자열 | `""` | `map_tiles_storage`가 `"s3"`일 때 베이스맵 전용 최소 권한 읽기 자격의 비밀 키(`Debug` 출력에서 제외). `map_tiles_s3_access_key_id`와 둘 다 비어 있으면 `file_storage_s3` 자격을 이어받습니다 |
| `map_tiles_pmtiles_key` | `FVOCI_MAP_TILES_PMTILES_KEY` | 문자열 | `"planet.pmtiles"` | `/api/geo/planet.pmtiles` 요청이 베이스맵 저장소에서 읽는 실제 객체 키(예: `"planet-2026.pmtiles"`). 경로 이탈(`..`, 역슬래시, 빈 조각)은 시작 오류입니다 |
| `map_tiles_public` | `FVOCI_MAP_TILES_PUBLIC` | 참·거짓 | `false` | `false`(기본)이면 `/api/geo/*`는 로그인 세션(PostgreSQL RLS) 또는 보드·여행 공유 링크(`?share=<id>&readToken=<token>`, 일기 제외)만 허용하고 `Cache-Control: private, max-age=3600`으로 답합니다. `true`이면 공개 OSM/Protomaps 베이스맵으로 익명 읽기와 `Cache-Control: public, max-age=86400`을 허용합니다 |

## 로그

서버는 표준 출력에 요청 로그(메서드, 쿼리·토큰을 제거한 경로, 상태 코드, 소요 시간, 클라이언트 주소, 요청 ID, 조직 ID)와 배경 작업 이벤트를 기록합니다.
요청 로그에는 헤더·쿠키를 적지 않고 메일 로그에는 주소·토큰을 적지 않습니다.
클라이언트 주소 출력은 `log_client_address` 설정을 따릅니다(`full`: 원본 주소, `hmac`: `FVOCI_SECRET_KEY` 기반 `log-client-address/v1` HMAC-SHA256 앞 12바이트, `off`: `-`).
`hmac` 모드를 쓰면 `FVOCI_SECRET_KEY`를 로그 저장소와 분리해 보관하십시오.

`docker/compose.yaml`은 `offsite`(`driver: none`)를 제외한 모든 서비스(`fvoci`, `migrate`, `roles`, `postgres`, 프로필 서비스 `proxy`, `s3`, `mailpit`, `cloudflared`, `prometheus`)에 Docker `local` 압축 로그 드라이버를 적용합니다.
기본 한도는 컨테이너당 `FVOCI_LOG_MAX_SIZE`(기본 `20m`) × `FVOCI_LOG_MAX_FILE`(기본 `5`) = `100 MB`입니다.
일정 기간(예: 90일 또는 1년) 보존이 필요하면 별도 로그 수집기(`syslog`, `fluentd`)로 로그를 전송하십시오.
수집기가 없으면 매일 1회, 그리고 컨테이너를 다시 만들기 전에 로그를 외부 저장소로 반출하고 만료 수명 주기 규칙을 적용하십시오.

요청 로그는 데이터베이스의 위·변조 방지 기록(운영자 감사 기록, 관리자 권한 변경 기록)과 별도로 관리합니다.
개인정보 처리방침(`privacy_url`)에는 요청 로그에 남는 항목과 보존 기간, 그리고 메일 보낼함의 수신자 주소 보존 기간(`mail_outbox_retention_days`, 기본 7일)을 함께 명시하십시오.

## 명령줄 인자

| 인자 | 기본값 | 뜻 |
|---|---|---|
| `--config <경로>` | `./config.json` | 설정 파일 경로 |
| `--port <포트>` | — | `port` 값을 덮어씁니다(0은 무시) |
| `--database-kind <종류>` | — | `database_kind` 값을 덮어씁니다(빈 값 무시) |
| `--database-connection <문자열>` | — | `database_connection` 값을 덮어씁니다(빈 값 무시, 로그 비출력) |
| `--print-openapi` | — | OpenAPI 문서를 표준 출력에 쓰고 종료합니다(설정 미읽음) |
| `--migrate` | — | 서버 잠금을 잡은 채 데이터베이스 스키마를 최신으로 올리고 종료합니다. 비권한 역할 배포 시 테이블 소유자 역할로 먼저 실행하십시오 |
| `--migrate --check` | — | 변경 없이 이주 필요 여부와 호환성만 검사하고 종료합니다. 서버 잠금을 잡지 않으므로 실행 중인 서버 옆에서도 실행할 수 있습니다 |
| `--check-ready` | — | 이 기기 서버의 `GET /api/v1/ready`를 3초 제한으로 확인해 200이면 성공 종료합니다. 컨테이너 상태 검사에서 사용합니다 |
| `--help`, `--version` | — | 도움말과 버전 출력 |

## 그 밖의 환경 변수

| 변수 | 뜻 |
|---|---|
| `FVOCI_BASE_PATH` | 웹앱과 API를 마운트할 경로 접두사. 비우거나 `/boards` 같은 절대 경로로 지정하십시오 |
| `FVOCI_LOG_LEVEL` | 로그 수준과 필터(`tracing`의 `EnvFilter` 문법, 예: `info`, `fvoci_server=debug`). 기본값 `info` |
| `FVOCI_LOG_FORMAT` | `json`이면 줄마다 JSON 형식으로 출력하고, 그 밖에는 사람이 읽기 쉬운 형식으로 출력합니다. `docker/compose.yaml` 기본값은 `json`입니다 |
| `FVOCI_SECRET_KEY` | DB에 봉인하는 비밀 값(조직 OIDC client secret, 조직 BYOK AI·임베딩·지도 API 키, 조직 웹훅 서명 비밀, 보낼함 봉인 메일 링크)의 AES-256-GCM 암호화 키이자 메일 억제 목록·EDU 학술 이메일 다이제스트(`edu-verification-address/v1`)·`log_client_address=hmac` 키 유도 원본입니다. 표준 base64 32바이트(`openssl rand -base64 32`)이며 환경 변수로만 받습니다(설정 파일에 `secret_key`가 있으면 시작 거절). 메일 발송을 켜면 필수이며, 메일이 꺼져 있고 키가 없으면 OIDC·BYOK·웹훅 저장을 409(`secret_key_required`)로 거절합니다. 키를 바꾸면 보낼함 봉인 메일은 `given_up`(`unreadable`) 처리되고, 메일 억제 목록 다이제스트가 더 이상 일치하지 않습니다. 웹훅은 서명 비밀을 풀 수 없으면 아무것도 보내지 않고, 그 전송 시도를 `secret_unreadable` 실패로 기록합니다. 조직 AI 키는 운영자 키로 대체하지 않고 `503 ai_key_unreadable`을 반환합니다. 키를 바꾼 뒤에는 관련 키와 시크릿을 다시 저장하십시오 |
| `FVOCI_BUILD_HASH`, `FVOCI_BUILD_DATE` | 서버를 빌드할 때만 읽습니다. 빌드한 커밋 해시와 시각을 `GET /api/v1/ping`의 `commit`·`buildDate`로 반환하며, `cargo xtask docker`가 넘길 때 작업 트리에 커밋하지 않은 변경이 있으면 커밋 해시 뒤에 `-dirty`가 붙습니다 |
| `AWS_*` | `file_storage_s3.access_key_id`가 비어 있을 때 S3 클라이언트가 읽는 표준 AWS 자격 증명과 설정입니다(위 "S3 구성 예시" 참고) |

## 예시 파일

`docker/fvoci/config.json`은 컨테이너 이미지에 포함하는 기본 설정 파일입니다.
`the_example_configuration_files_are_read` 단위 시험이 이 파일을 읽어 구문과 검증 경고가 없는지 확인합니다.

## OCR 차선(`fvoci-ocr-lane`)

`fvoci-ocr-lane`은 스캔한 한국어·일본어·중국어 논문 페이지의 텍스트를 추출하는 독립 프로세스입니다(`crates/ocr-lane`, 이미지 `docker/ocr-lane/Dockerfile`).
주 서버(`fvoci-server`) 설정이 아니며, 현재 주 서버는 이 차선을 아직 호출하지 않습니다.
설정은 명령줄 인자(`fvoci-ocr-lane --help`)와 아래 환경 변수로 받습니다.

| 변수 | 기본값 | 뜻 |
|---|---|---|
| `OCR_LANE_API_KEY_FILE` | — | Bearer 키가 든 파일 경로(필수). 끝 줄바꿈 제외 16바이트 이상의 출력 가능 ASCII여야 하며 SHA-256 다이제스트로 상수 시간 비교합니다. 값은 로그에 출력하지 않습니다 |
| `OCR_LANE_BIND` | `0.0.0.0:8090` | 수신 주소. `--check-ready`는 이 주소(와일드카드 수신 시 같은 주소 체계 루프백)의 `GET /health`를 3초 제한으로 확인합니다 |
| `OCR_LANE_MODELS_DIR` | `/opt/fvoci/models` | `pp-doclayoutv3.onnx`, `det.onnx`, `rec-ko.onnx`, `rec-cjk.onnx` 모델 디렉터리(이미지 빌드 시 URL·SHA-256 고정 다운로드). 시작 전 모든 모델의 입력·출력 텐서 규격을 검사합니다 |
| `OCR_LANE_ORT_LIB_PATH` | `/opt/fvoci/lib/libonnxruntime.so` | ONNX Runtime 1.31.1 공유 라이브러리 경로 |
| `OCR_LANE_THREADS` | `3` | 세션당 연산 스레드 수 |
| `OCR_LANE_MAX_BODY_BYTES` | `20971520` | 요청 본문 크기 상한(20 MiB). 초과 시 JSON 413 반환 |
| `OCR_LANE_MAX_PIXELS` | `25000000` | 디코딩 전 헤더 기준 총 화소 수 상한. 초과 시 422 반환 |
| `OCR_LANE_MAX_SIDE` | `12000` | 이미지 한 변의 최대 길이(px). 초과 시 422 반환 |
| `OCR_LANE_MAX_QUEUE` | `4` | 실행 중인 1페이지 뒤에서 대기할 수 있는 최대 페이지 수(업로드 중인 요청 포함). 가득 차면 본문을 읽기 전에 429와 `Retry-After`를 반환합니다 |
| `OCR_LANE_PAGE_TIMEOUT_SECS` | `60` | 페이지당 전체 처리 시간 상한(본문 수신·대기·인식 합산, 최대 `3600`). 본문 미수신은 408, 인식 초과는 504를 반환합니다 |
| `OCR_LANE_RETRY_AFTER_SECS` | `10` | 429 응답에 실을 `Retry-After` 초 |
| `RUST_LOG` | `info` | `EnvFilter` 로그 필터(줄마다 JSON 출력) |

컨테이너 실행 계약(`docker/ocr-lane/Dockerfile` 머리 주석)은 외부 송신이 전혀 없는 환경을 전제로 합니다.
`--read-only`, `--cap-drop=ALL`, `no-new-privileges` 옵션만으로는 기본 Docker 브리지의 외부 송신이 막히지 않습니다.
외부 경로가 없는 내부 네트워크(`docker network create --internal`)에 배치해 호출 서버만 접근하도록 구성하십시오.
저장소에는 아직 이 차선을 띄우는 배포 Compose 파일이 없습니다.
