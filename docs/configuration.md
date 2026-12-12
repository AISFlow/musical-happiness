# 서버의 설정

적은 때: 2026-11-11 05:05 KST, 고친 때: 2026-12-07 09:00 KST. 서버(`fvoci-server`)가 읽는 설정의 전부다. 코드는 `crates/server/src/config.rs`다.

키를 더하거나 바꾸면 같은 커밋에서 이 문서를 고친다. 이 문서는 코드와 함께 검사된다. `config.rs`의 테스트 `the_configuration_document_lists_every_key`가 다음을 견준다.

- 코드가 받는 키와 아래 "키" 표들에 적힌 키가 같은지.
- 키마다 기본값이 같은지.
- 환경 변수로 바꿀 수 있는 키가 같은지.

## 읽는 법

설정은 세 곳에서 온다. 뒤의 것이 앞의 것을 이긴다.

1. **설정 파일.** JSON 객체 하나다. 자리는 명령줄의 `--config`로 주며 기본은 `./config.json`이다.
   - 키는 아래 표에 적힌 그대로일 때만 맞는다(`server_url`과 `Server_URL`은 다른 키다). `file_storage_s3` 안의 키도 같다. 같은 키를 두 번 주면(모르는 키도) 서버가 시작하지 않는다. 오류는 키 이름과 그 자리만 말하고 값은 말하지 않는다. `file_storage_s3` 밖의 객체(`feature_flags` 등) 안은 보지 않는다.
   - 읽지 않는 키(모르는 키, 글자가 다른 키)가 있으면 서버가 시작할 때 그 이름들을 경고 한 줄로 로그에 적는다(`file_storage_s3` 안의 것은 `file_storage_s3.<키>`). 값은 적지 않는다. 시작은 막지 않는다.
   - 값의 타입이 틀리면 서버가 시작하지 않는다(`file_storage_s3`가 객체도 `null`도 아닌 것도).
2. **환경 변수.** `FVOCI_`에 키를 대문자로 이은 이름이다(예: `FVOCI_SESSION_IDLE_DAYS`. `file_storage_s3` 안의 키는 점을 `_`로 써서 `FVOCI_FILE_STORAGE_S3_BUCKET`). 아래 표의 "환경 변수" 칸에 이름이 있는 키만 바꿀 수 있다. 그 밖의 `FVOCI_` 변수는 읽지도 경고하지도 않는다.
   - 수는 정수로 읽는다.
   - 참·거짓은 `true`·`1`·`t`·`yes`·`on`과 `false`·`0`·`f`·`no`·`off`로 읽는다.
   - 목록은 쉼표로 나눈다.
3. **명령줄 인자.** `--port`, `--database-kind`, `--database-connection` 셋이다(아래 "명령줄 인자"). 빈 값이나 0은 무시한다.

읽은 뒤에 서버는 값을 검사하고, 받을 수 없는 값이 있으면 시작하지 않는다. 받는 범위는 표의 "타입" 칸과 "뜻과 범위" 칸에 있다.

"기본값" 칸은 JSON으로 적는다. 키를 빼면 그 값이다.

## 키: 서버의 주소와 화면

| 키 | 환경 변수 | 타입 | 기본값 | 뜻과 범위 |
|---|---|---|---|---|
| `server_url` | `FVOCI_SERVER_URL` | 문자열 | `"http://localhost:8000"` | 사용자가 서버에 닿는 주소다. 경로가 있으면 웹앱이 그 경로를 자기 주소의 기준으로 쓴다. 서버가 실제로 그 경로 아래에서 답하게 하는 것은 `FVOCI_BASE_PATH`(아래 "그 밖의 환경 변수")이므로 둘을 같게 준다. 경로를 떼어 넘기는 프록시 뒤라면 그 변수는 비워 둔다. 출처 루트에서만 읽히는 `/robots.txt`(공개한 사이트 `/s/`와 그 페이지가 읽는 `/api/v1/public/sites/`·`/static/`만 `Allow`, 나머지는 `Disallow: /`)와 `/.well-known/security.txt`는 `FVOCI_BASE_PATH`가 있어도 언제나 서버의 출처 루트에서 답한다(다른 앱과 한 출처를 나누는 프록시 뒤라면 프록시가 출처 루트를 맡고, fvoci가 내주는 페이지의 `X-Robots-Tag: noindex, nofollow`가 색인을 막는다. 색인을 허락한 사이트의 페이지만 `index, follow`다). 바꾸는 요청과 WebSocket이 받아들이는 출처(`Origin`)가 이 주소에서 나온다. `https://`로 시작하면 세션 쿠키가 `Secure`가 되고 이름이 `__Host-fvoci_session`이 된다. 출처로 읽을 수 없는 주소면 시작하지 않는다 |
| `port` | `FVOCI_PORT` | 정수(1–65535) | `8000` | 들을 포트. 0이면 시작하지 않는다 |
| `listen_loopback_only` | `FVOCI_LISTEN_LOOPBACK_ONLY` | 참·거짓 | `false` | 참이면 루프백(`localhost`)에서만 듣는다. 거짓이면 모든 인터페이스(IPv6, 안 되면 IPv4)에서 듣는다 |
| `serve_https` | `FVOCI_SERVE_HTTPS` | 참·거짓 | `false` | 참이면 서버가 직접 HTTPS를 연다. 인증서는 작업 디렉터리의 `./cert/cert.pem`과 `./cert/key.pem`이다 |
| `web_app_path` | `FVOCI_WEB_APP_PATH` | 문자열 | `"./pack"` | 웹앱의 빌드 산출물이 든 디렉터리(`index.html`과 `static/`) |
| `allowed_origins` | `FVOCI_ALLOWED_ORIGINS` | 문자열 목록 | `[]` | `server_url`의 출처 말고도 바꾸는 요청과 WebSocket을 받아들일 출처. 개발할 때 웹앱을 다른 포트에서 띄우는 경우에 쓴다. 출처로 읽을 수 없는 값이 있으면 시작하지 않는다 |
| `websocket_ping_seconds` | `FVOCI_WEBSOCKET_PING_SECONDS` | 정수(1–59) | `30` | WebSocket마다 Ping을 보내는 간격(초). 한가한 연결을 프록시가 끊지 않게 한다. Ping마다 연결의 세션도 다시 보고 끝났으면 닫는다. 브라우저의 Pong은 연결이 보낸 것으로 센다: 90초 동안 아무것도 보내지 않은 연결은 닫는다(설정이 아니다. `contracts/websocket.md` 3절의 "죽은 연결"). 타이머가 멈춘 페이지도 느린 망에서 그 안에 Pong을 돌려보내도록 30초를 남겨 59초까지만 받는다. 0이거나 60 이상이면 시작하지 않는다 |
| `public_link_connections_per_container` | `FVOCI_PUBLIC_LINK_CONNECTIONS_PER_CONTAINER` | 정수(1 이상) | `200` | 공개 링크로 한 보드나 위키를 함께 읽는 연결의 수. 링크의 읽기 토큰으로 블록을 따라가거나(`subscribeBlocks`) 그 토큰으로 방문을 알리는(`setPresence`) 연결을 하나로 센다(로그인한 사람의 연결도 링크로 읽으면 센다). 다 찼으면 새 연결의 구독은 받지 않고 `blocksUnsubscribed`(`reason` `public link connections full`)로 알리며, 방문은 받지 않아 보드의 "익명 n명"에 세지 않는다. 이미 읽는 연결과 보드의 구성원이 보통으로 여는 연결에는 닿지 않는다. 0은 시작 오류다 |
| `public_link_connections_per_address` | `FVOCI_PUBLIC_LINK_CONNECTIONS_PER_ADDRESS` | 정수(1 이상) | `10` | 위의 연결 가운데 한 주소에서 오는 것의 수. IPv6 주소는 /64로 센다. 주소는 요청 로그와 로그인 제한이 쓰는 것이다(`trusted_proxies` 뒤면 `X-Forwarded-For`). 넘으면 위와 같다. 0은 시작 오류다 |
| `compress_responses` | `FVOCI_COMPRESS_RESPONSES` | 참·거짓 | `true` | 참이면 API의 JSON 응답을 클라이언트의 `Accept-Encoding`에 따라 zstd, brotli, gzip으로 압축한다(32바이트 미만과 오류 응답은 그대로). 압축하는 프록시나 CDN 뒤라면 거짓으로 둔다. 내보내는 아카이브와 파일은 이것과 관계없이 압축하지 않는다(길이를 그대로 보낸다). 웹앱의 정적 파일은 빌드가 만든 `.zst`, `.br`, `.gz`를 고르므로 이것과 관계없다 |
| `security_contact` | `FVOCI_SECURITY_CONTACT` | 문자열 | `""` | `GET /.well-known/security.txt`(RFC 9116)의 `Contact`에 실을 보안 제보 연락처(`mailto:security@example.com`, `https://example.com/security`, `tel:+1-555-0100` 꼴). 비어 있으면 `/.well-known/security.txt`는 404다. 값이 있으면 `Expires`는 응답 시각 기준 180일 뒤(UTC RFC 3339)로 내고, `server_url`이 `https://`이면 출처 기준 `Canonical`을 함께 낸다. 옛 경로 `/security.txt`는 언제나 404다. 위 세 스킴의 URI가 아니거나 공백·제어 문자가 있으면 시작하지 않는다 |
| `terms_url` | `FVOCI_TERMS_URL` | 문자열 또는 `null` | `null` | 서비스의 이용약관이 있는 곳. `https://`로 시작하는 절대 URL(호스트가 있고 사용자 부분 `@`가 없다)이거나, 서버의 출처에서 `/` 하나로 시작하는 경로(`/terms`)다. 경로를 쓰면 그 문서는 앞단의 리버스 프록시나 CDN이 그 경로에 내도록 설정해야 한다: fvoci-server는 API와 `/static/` 밖의 모든 경로에 웹앱의 `index.html`을 내므로, 그렇지 않으면 링크가 약관 대신 웹앱을 연다. 그렇게 둘 수 없으면 `https://` 절대 URL을 쓴다. `getClientConfig`의 `termsUrl`로 웹앱에 가고, 웹앱은 로그인·가입 화면 아래와 계정 설정에 새 탭으로 여는 링크를 둔다. 이것이나 `privacy_url`이 있으면 가입(초대 링크로 하는 가입도)에 "만 14세 이상이며 약관에 동의합니다" 체크 상자가 붙고, 체크하지 않으면 웹앱이 가입을 보내지 않는다(서버가 동의를 따로 받거나 적어 두지는 않는다. 조직의 공급자로 처음 로그인해 생기는 계정도 이 화면을 지나지 않는다). 비거나 `null`이면 링크도 체크 상자도 없다. RFC 3986이 URI에 허락하는 글자로만 쓴다: 공백·제어 문자·`\`가 있거나, 그 밖의 글자(한글 등)를 퍼센트 인코딩하지 않았거나, `http://`·`javascript:`·`data:` 같은 다른 스킴이거나, `//`로 시작하는(다른 사이트를 가리키는) 값이면 시작하지 않는다 |
| `privacy_url` | `FVOCI_PRIVACY_URL` | 문자열 또는 `null` | `null` | 개인정보 처리방침이 있는 곳. 받는 값과 쓰임은 `terms_url`과 같다(`getClientConfig`의 `privacyUrl`). 처리방침에 적을 접속 기록과 메일 보낼함의 보존은 아래 "로그" |
| `annual_privacy_notice` | `FVOCI_ANNUAL_PRIVACY_NOTICE` | 참·거짓 | `false` | 개인정보 이용·제공 내역의 연 1회 통지(개인정보 보호법 제20조의2)를 서버가 스스로 보내는지. `privacy_notice_provision`이 없으면 참이어도 보내지 않는다(시작할 때 경고를 한 번 남긴다). 참이면 서버가 돌 때와 그 뒤 5분마다 그해(UTC 달력 연도)의 통지를 받을 계정을 계정 표의 식별자 순으로 500개씩(한 번에 50,000개까지, 남은 것은 다음 번이 이어 읽는다) 읽어, 계정마다 그해의 기록(`user_privacy_notice_log`)을 그 계정을 맡는 트랜잭션에서 적고(`claimed_at`) 같은 트랜잭션에서 그 메일을 보낼함에 넣는다. 통지는 다른 모든 메일 다음 차례다(`mail_per_second`의 속도). 보낼함에 기다리는 통지가 1,000통이면 읽기를 멈추고 5분 뒤에 이어 읽으며, 모든 계정을 끝까지 읽은 뒤에는 하루 쉰다. 기본값(`mail_per_second` 1)에서는 5분에 300통쯤, 하루 86,400통까지 보낸다: 더 많이 보내려면 `mail_per_second`를 올린다. 통지를 받는 계정은 쓰이고 있고(탈퇴 대기·삭제 중이 아니다), 처리 정지(제37조) 중이 아니며, 계정 자신의 주소(`users.email`)가 있고 만든 지 365일이 지난 것이다. 자신의 주소가 없는 계정(조직의 공급자(OIDC)가 만든 계정)에는 통지를 보내지 않는다: 공급자가 준 주소로도 보내지 않고, 앱 안의 알림도 아직 없으며, 그 사람은 계정 설정의 개인정보 화면에서 같은 내용을 읽는다. 기록에는 그 메일의 결과를 같은 트랜잭션에서 적는다: 메일 서버가 받으면 `delivered_at`, 받지 않겠다고 했거나(5xx) 주소가 억제 목록에 있으면 `refused_at`이고, 그해에는 다시 보내지 않는다. 메일을 포기했거나 거두었으면(보내기 전에 주소가 바뀌었다) 기록은 결과 없이 남고, 맡은 때로부터 하루가 지난 뒤 그 계정을 읽는 스윕이 다시 맡는다(늘 미루는 주소에도 하루에 한 번이다. 트리거도 하루보다 이른 다시 맡기를 거절한다). 메일이 보낼함에서 기다리는 동안은 다시 맡지 않는다: 한 계정의 한 해 통지는 보낼함에 하나만 기다린다(고유 색인). 통지는 적어도 한 번 간다. 두 번 갈 수 있는 것은 아래 메일 절의 세 경우(길이 받은 뒤 답을 잃음, 답과 결과를 적는 사이에 서버가 멈춤, 결과를 적는 것이 세 번 실패함)뿐이다. 통지는 처리 목적, 처리하는 항목, 위탁·국외 이전(`privacy_url`), 제3자 제공(`privacy_notice_provision`), 그 계정의 수집 출처(조직은 개인정보를 받을 때의 이름으로), 언제든 읽는 계정 설정의 개인정보 화면(`server_url`의 `/?settings=privacy`), 처리 정지와 계정 삭제를 말한다(계정의 언어, 정하지 않았으면 한국어와 영어 둘 다. 날짜는 UTC). 메일을 보내지 않는 서버(`mail_from` 없음)에서는 아무것도 하지 않는다. 거짓이어도 관리 소켓의 `POST /api/v1/admin/privacy-notices/send`가 같은 일을 지금 한 번 한다(본문 `{"after": …}`는 어느 계정 다음부터 읽을지, 없으면 처음부터. 답은 연도 `year`, 넣은 통지 수 `queued`, 모든 계정을 끝까지 읽었는지 `complete`(보낼함에 통지가 꽉 차 멈추었으면 거짓), 다음에 이어 읽을 곳 `nextAfter`다. `privacy_notice_provision`이 없으면 409): 정한 날에 보내려는 운영자는 `nextAfter`를 `after`로 넘겨 `complete`가 참이 될 때까지 부른다(보낼함이 차서 멈추었으면 조금 뒤에). 탈퇴한 계정이 지워지면 그 기록은 계정 대신 파기 기록(`privacy_destruction_log`)과 같은 다이제스트를 이름으로 남는다(기록은 적어도 3년 지나야 지울 수 있고, 서버는 지우지 않는다) |
| `privacy_notice_provision` | `FVOCI_PRIVACY_NOTICE_PROVISION` | 문자열 또는 `null` | `null` | 연 1회 통지(`annual_privacy_notice`)가 개인정보의 제3자 제공에 대해 말하는 것. `none`이면 "제3자에게 제공한 개인정보가 없습니다"라고 쓰고, `https://` 절대 URL이나 서버의 출처에서 `/` 하나로 시작하는 경로(받는 값은 `terms_url`과 같다)이면 제공받은 자, 그 이용 목적과 제공한 항목을 적은 운영자의 기록으로 링크한다. 비거나 `null`이면 통지를 보내지 않는다: `annual_privacy_notice`가 참이면 시작할 때 그 까닭을 경고하고, 관리 소켓의 명령은 409로 답한다. 그 밖의 값이면 시작하지 않는다 |

## 키: 데이터베이스

한 데이터베이스는 서버 하나가 쓴다. 서버 여럿이 한 데이터베이스를 나눠 쓰는 배치는 지원하지 않는다: WebSocket의 알림, 로그인 제한, 열린 업로드의 한도가 서버의 메모리에서 셈을 하고, 끝나지 않은 업로드의 부분은 그 서버의 `tmp_path`에 있다. 서버는 시작할 때, 스키마를 고치거나 남은 것을 치우기 전에 그 데이터베이스의 "서버 잠금"을 쥔다. 풀 밖의 전용 연결이 쥐는 세션 advisory lock이다(키는 표가 든 스키마의 해시. 다른 스키마의 서버끼리는 막지 않는다). 다른 프로세스가 쥐고 있으면 `server_lock_wait_seconds`만큼 0.25초마다 다시 해 보다가(DB에 잠깐 닿지 못한 것도 다시 해 본다), 누가 쥐고 있는지(그 연결의 `application_name` `fvoci-server process <pid>`, 백엔드 pid, 연결된 때) 말하고 시작을 거절한다. 서버는 잠금을 5초마다 보고, 잃으면(전용 연결이 끊김, 10초 안에 답이 없음) 배경 작업을 멈추고 준비 상태(`GET /api/v1/ready`의 `database`)를 거짓으로 하고 내려간다. 잃은 것을 알기까지 최대 15초와 요청을 마저 보내는 10초 동안은 그 서버의 요청이 아직 돌 수 있다: advisory lock은 그 틈을 막지 못한다. 다만 잃은 것을 안 뒤로는 객체 하나를 지우기 직전마다 잠금을 다시 보므로 더 지우지 않는다. 메일은 그 틈에도 막는다: 보낼함의 메일을 맡는 문장, 앞선 서버의 빌림을 푸는 문장, 메일을 쓰기 직전의 확인이 잠금을 쥔 세션(백엔드 pid와 그 시작 시각)이 아직 쥐고 있는지 같은 문장에서 데이터베이스에 묻는다. 그래서 잠금이 사라진 순간부터, 서버가 그것을 알기 전에도 더 맡거나 보내지 않는다(이미 길에 넘긴 하나는 빼고). 끝낼 때는 DB를 닫은 뒤 잠금을 놓는다. 5초 안에 닫히지 않으면(빌려 간 연결의 트랜잭션이 아직 돌면) 잠금을 스스로 놓지 않는다: 서버 프로세스는 곧 끝나고, 잠금은 그 트랜잭션의 연결과 함께 끊긴다(같은 프로세스에서 계속 돈다면 연결이 다 돌아온 뒤에 놓는다). 그래서 대개 재시작하는 서버는 앞선 서버가 내려가는 대로 0.25초 안에 잠금을 얻는다. 앞선 서버의 기기가 죽어 연결이 끊긴 것을 모르는 때는 PostgreSQL이 그 연결을 TCP keepalive(10초 뒤부터 5초마다 세 번)로 30초 안팎에 끊는다. 서버가 붙는 역할은 표의 주인이 아니어도 된다: 표의 SELECT·INSERT·UPDATE·DELETE와 시퀀스의 USAGE·SELECT만 가진 역할은 기록된 마이그레이션이 이 서버의 것과 같으면 스키마를 고치는 문장 없이 열고(그 역할이 읽고 쓰지 못하는 표가 있으면 그 표를 말하며 시작하지 않는다), 다르면(밀린 마이그레이션, 빈 스키마) 시작하지 않고 표의 주인으로 `fvoci-server --migrate`를 먼저 돌리라고 말한다. 권한은 마이그레이션하는 역할이 앞으로 만들 표에도 가게 첫 `--migrate` 전에 `ALTER DEFAULT PRIVILEGES FOR ROLE <그 역할> IN SCHEMA <스키마> GRANT …`로 준다. 두 역할의 `database_connection`은 같은 스키마를 가리켜야 한다(`search_path`를 주면 둘 다에): 서버 잠금의 키도 그 스키마다. 주인은 `ALTER TABLE`로 행 단위 보안을 끄거나 정책을 지울 수 있지만 주인이 아닌 역할은 그러지 못하므로, 서버가 뚫려도 조직 사이의 벽은 남는다. 서버의 역할이 표의 주인이거나 슈퍼유저면(역할 하나로 쓰는 설치) 시작할 때 마이그레이션한다. 주인 역할의 구성원일 뿐인 역할은 주인으로 치지 않는다(그 역할이 만든 표는 그 역할의 것이 된다). 잠금의 연결은 DB 서버의 세션 하나를 혼자 써야 한다: PgBouncer 같은 풀러는 세션 모드로만 거친다(트랜잭션 모드는 잠금이 다른 클라이언트에게 넘어간다). 새 서버가 준비된 뒤에 옛 서버를 내리는 배포(Kubernetes의 기본 rolling update)는 새 서버가 잠금을 얻지 못해 끝나지 않는다: 옛 서버를 먼저 내린다(`Recreate`).

스키마는 기준선 하나(`crates/store/schema/postgres/0001_baseline.sql`)에서 시작한다. 기록(`_sqlx_migrations`)의 기준선이 이 서버의 것과 다른 데이터베이스, 곧 기준선을 다시 쓰기 전의 서버가 만든 것은 무엇이 다른지 말하며 거절한다: 옮기는 이주는 없으므로 빈 데이터베이스에서 새로 시작한다.

데이터베이스는 PostgreSQL 하나다. SQLite는 지원하지 않는다: `database_kind`가 `sqlite`이면(설정 파일이든 `FVOCI_DATABASE_KIND`든) 데이터베이스나 파일에 닿기 전에 까닭과 대신할 것(PostgreSQL 17–19)을 한 줄로 말하고 시작을 거절한다. SQLite의 데이터베이스를 PostgreSQL로 옮기는 도구는 두지 않는다(출시 전이라 옮길 설치가 없다): 새 PostgreSQL에서 시작한다.

PostgreSQL은 17, 18, 19를 지원하고, 16 이하(`server_version_num`이 170000 미만)에는 붙자마자 판을 말하며 시작을 거절한다: 웹앱만 고친 것이 아니면 변경마다 CI가 시험을 도는 판이다(18에서는 시험 전부를, 17과 19에서는 스토어의 통합 시험 `crates/store/tests/store`를). `docker/compose.yaml`은 `pgvector/pgvector`의 18 이미지(`-pg18-trixie`)를 digest로 고정해 뜨고(값과 언제 올리는지는 `xtask/src/containers/images.rs`의 `POSTGRES_IMAGE`), CI의 17·18·19도 같은 `pgvector/pgvector`의 `-trixie` 이미지다(`.github/scripts/test-services.sh`의 `POSTGRES_17_IMAGE`·`POSTGRES_IMAGE`·`POSTGRES_19_IMAGE`): 공식 `postgres` 이미지와 같은 Debian(trixie)·같은 PostgreSQL에 pgvector의 확장 `vector`(PostgreSQL License)를 쓸 수 있게 더한 것이다. 스키마(`0001_baseline.sql`)가 `vector`를 만들므로 공식 `postgres` 이미지에서는 첫 문장에서 `extension "vector" is not available`로 거절되고 아무것도 만들지 않는다(CI의 `test-services.sh stock-18`이 이를 본다). `vector`는 신뢰된(trusted) 확장이 아니어서 이주하는 역할이 슈퍼유저가 아니면(관리형 DB의 마스터 사용자처럼) DB 관리자가 먼저 `CREATE EXTENSION vector`로 만들어 둔다. `docker/compose.yaml`의 `migrate`는 슈퍼유저 `postgres`로 이주하므로 따로 할 일이 없다. 로캘·정렬(glibc)·데이터 디렉터리가 공식 이미지와 같아, `postgres:18`로 띄운 설치는 이미지만 바꾸면 그 볼륨을 그대로 연다(`docker/update.sh`가 새 이미지를 받아 컨테이너를 새로 만든다). digest로 고정했으므로 부판(18.7에서 18.8로)도 이 저장소가 digest를 바꿀 때 온다. 주판(17, 18, 19처럼 주 버전의 수)마다 데이터 디렉터리의 형식이 달라, 이미지의 주판을 올리면 새 컨테이너는 옛 판이 만든 볼륨에서 시작을 거절한다(데이터는 그대로 남는다). 주판을 올릴 때는 `docker/backup.sh`로 뜬 백업을 새 볼륨에 `docker/restore.sh`로 되살리거나 `pg_upgrade`를 거친다.

| 키 | 환경 변수 | 타입 | 기본값 | 뜻과 범위 |
|---|---|---|---|---|
| `database_kind` | `FVOCI_DATABASE_KIND` | 문자열 | `"postgres"` | `postgres`만. 그 밖의 값(`sqlite`도)은 시작하지 않는다(위) |
| `database_connection` | `FVOCI_DATABASE_CONNECTION` | 문자열 | `"postgres://fvoci@localhost:5432/fvoci"` | 데이터베이스에 닿는 곳. `postgres://사용자:비밀번호@호스트:포트/DB?sslmode=disable` 꼴의 URL이고, 붙일 수 있는 것은 `sslmode`, `sslrootcert`, `sslcert`, `sslkey`, `application_name`, `search_path`, `connect_timeout`(초)이다. 그 밖의 꼴이나 붙인 것이면 시작하지 않는다. 다른 테이블과 한 DB를 나눠 쓰려면 `search_path`로 이 서버만의 스키마를 준다. 비밀번호가 들어 있을 수 있어 로그에 남기지 않는다 |
| `database_max_connections` | `FVOCI_DATABASE_MAX_CONNECTIONS` | 정수(1 이상) | `20` | 서버가 여는 데이터베이스 연결 풀의 최대 연결 수. 0이면 시작하지 않는다 |
| `database_connect_attempts` | `FVOCI_DATABASE_CONNECT_ATTEMPTS` | 정수(0 이상) | `5` | 시작할 때 DB에 닿으려고 해 보는 횟수. 0이어도 한 번은 해 본다 |
| `server_lock_wait_seconds` | `FVOCI_SERVER_LOCK_WAIT_SECONDS` | 정수(0 이상) | `30` | 시작할 때 다른 프로세스가 쥔 서버 잠금(위)을 기다리는 시간(초). 지나면 시작을 거절한다. 0이면 기다리지 않는다. 재시작에서 앞선 서버가 내려가는 시간보다 길게 둔다 |
| `org_creation` | `FVOCI_ORG_CREATION` | 문자열 | `"first_user_only"` | 서버가 조직을 하나만 두는가(`first_user_only`), 여럿을 받는가(`open`). 조직의 행은 행 단위 보안 정책이 갈라 둔다. 서버가 붙는 DB 역할이 슈퍼유저이거나 `BYPASSRLS`이면 그 정책이 걸리지 않는다: `open`이면 DB에 아무것도 만들기 전에 시작을 거부하고, `first_user_only`면 경고를 남기고 시작한다. 그 밖의 값은 시작 오류다. 가입(`register`)이 이 값을 따른다: `first_user_only`에서는 첫 사용자만 가입해 조직을 시작하고 그 뒤의 사람은 초대 링크로만 들어온다(403 `invitation_required`). `open`에서는 가입하는 사람마다 새 조직을 시작한다 |

`docker/compose.yaml`로 띄운 설치의 백업과 갱신은 그 곁의 스크립트가 한다(쓰는 법은 그 머리 주석). 세 스크립트는 compose가 그 파일들과 `.env`를 거절하거나 경고하면(값의 `$`는 compose에게 변수이고, 서비스는 그것을 뺀 값을 받는다: 받는 값을 지키려면 `$`와 그 뒤 이름을 지우고, `$`를 주려면 `$$`로 쓰거나 값을 작은따옴표로 감싼다. 그렇게 바뀐 비밀 키나 비밀번호는 그것으로 봉한 것을 열지 못한다) 아무것도 바꾸지 않고 멈추고, compose의 말을 그것이 따온 값 없이 보인다(아는 말은 줄 번호와 그 말로, 나머지는 줄 수로). `docker/backup.sh`는 DB를 `pg_dump -Fc`로, 파일이 볼륨에 있으면 그 파일을, 그리고 `.env`와 compose 파일의 사본을 주인만 읽는 폴더(700, 파일은 600) 하나에 뜨고, `--keep-days`(기본 14)보다 오래된 그 프로젝트의 백업을 지운다. 파일이 S3에 있으면 DB만 뜨고 그렇게 말한다(버킷은 운영자가 맡는다). `docker/restore.sh`는 빈 DB와 빈 파일 볼륨에만 되살린다: fvoci의 컨테이너가 있거나, 표가 하나라도 있거나, 파일이 있거나, 백업의 `made`가 다른 프로젝트(`--other-project`로 허용)·파일 저장 방식을 가리키거나, `FVOCI_SECRET_KEY`가 없거나(`--key-not-checked`로 허용) 백업과 다르면 아무것도 바꾸지 않고 거절한다. 되살린 뒤 `up`이 스키마를 올리고, 관리 소켓의 `files/reconcile`로 기록과 파일을 대조한다. `docker/update.sh`는 새 compose 파일과 `.env`를 먼저 검사해 모자란 줄을 이름하고 아무것도 멈추지 않은 채 끝낸다. 지나면 `pull`, 새 이미지의 `--migrate --check`(돌던 fvoci는 그대로, 열 수 없는 데이터베이스면 아무것도 바꾸지 않고 멈춘다), 백업, fvoci 멈춤, `up`(마이그레이션), 준비와 ping의 커밋 확인 순서이고, 내려가 있던 시간과 스키마의 판을 찍고, 그 전에 돌던 이미지에 `fvoci-server:before-update-<프로젝트>-<UTC 시각>` 태그를 붙여 둔다. 내리는 마이그레이션은 없다: 스키마가 바뀐 뒤 되돌리는 길은 백업에서 되살리는 것뿐이다. 따로 띄운 검색 서버(`search` 서비스)를 두던 판의 설치를 올릴 때는 `update.sh`가 그 서비스가 돌고 새 파일에는 없다며 아무것도 바꾸지 않고 멈추고, 지울 컨테이너를 이름한다: 이 판부터 검색은 데이터베이스의 것이다. 그 컨테이너를 `docker rm --force`로 지우고(그동안 돌던 fvoci의 검색만 503이다) `update.sh`를 다시 돌린 뒤, 볼륨 셋(`docker volume rm <프로젝트>_search-data <프로젝트>_search-tls <프로젝트>_search-ca`)과 `.env`의 `FVOCI_SEARCH_PASSWORD`·`FVOCI_SEARCH_HEAP`·`FVOCI_SEARCH_IMAGE` 줄(있다면 `FVOCI_SEARCH_ENGINE`도)을 지운다. 데이터베이스의 색인은 새 서버가 스스로 만든다.

### PostgreSQL 컨테이너의 튜닝

`docker/compose.yaml`의 `postgres`는 기기와 관계없는 다섯 값, `default_toast_compression=lz4`·`wal_compression=zstd`·`shared_preload_libraries=pg_stat_statements`·`pg_stat_statements.track=top`·`idle_in_transaction_session_timeout=5min`을 걸고(아래 목록의 그 줄), 나머지는 PostgreSQL 18 이미지의 기본값과 Docker의 기본 `/dev/shm`(64 MiB)으로 뜬다: `shared_buffers=128MB`, `work_mem=4MB`, `jit=on`. 써 보기에는 되지만 실서버에서는 정렬과 해시(목록의 정렬, 창 함수, 해시 조인)가 `work_mem`을 넘어 디스크의 임시 파일로 넘치고, `org_wall`의 행 단위 보안이 걸린 짧은 질의도 큰 표에서 비용 추정이 `jit_above_cost`(기본 100000)를 넘으면 실행보다 길 수 있는 LLVM 컴파일을 먼저 한다. 그래서 실서버에서는 기기에 맞춘 값을 저장소에 넣지 않는 자기 파일(아래는 `override.yaml`)에 적어 `docker/compose.yaml` 뒤에 준다: `docker compose -f docker/compose.yaml -f override.yaml up -d`. 뒤의 파일이 앞의 것을 덮고(`command`는 통째로 바뀐다) `.env`는 첫 파일 곁의 것을 읽으므로 `docker/compose.yaml`을 먼저 둔다. 세 스크립트에도 같은 `-f` 둘을 준다(`docker/backup.sh -f docker/compose.yaml -f override.yaml`, `restore.sh`와 `update.sh`도): `restore.sh`와 `update.sh`는 받은 파일들로 `up`하고 `backup.sh`는 그 사본을 백업에 넣으므로, 빠뜨리면 PostgreSQL이 기본값으로 다시 만들어지고 백업에 그 파일이 없다. 값을 바꾸면 `up`이 postgres 컨테이너를 새로 만들어 그동안 DB가 내려간다: fvoci를 먼저 멈추고(`stop fvoci`) `up -d`한다.

4 vCPU, 24 GiB, SSD(NVMe나 클라우드의 블록 SSD)에서 fvoci가 함께 도는 서버 하나의 `override.yaml`:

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

- `shm_size: "2g"`: 병렬 질의의 일꾼들이 나눠 쓰는 메모리(`dynamic_shared_memory_type=posix`)가 `/dev/shm`에 잡히고, 모자라면 그 질의가 `could not resize shared memory segment … No space left on device`로 실패한다. 병렬 해시 하나가 `work_mem`×`hash_mem_multiplier`(2)×(`max_parallel_workers_per_gather`+1)까지, 여기서는 192MB를 쓰므로 `work_mem`을 올리면 함께 올린다(2g는 그런 해시 열 개쯤). 한도일 뿐 미리 잡지 않고, `shared_buffers`는 여기 들지 않는다(`shared_memory_type=mmap`).
- `max_connections=40`(기본 100): fvoci의 풀(`database_max_connections`, 기본 20)과 서버 잠금의 전용 연결 하나에, 마이그레이션(`migrate`, `update.sh`의 `--migrate --check`)과 `pg_dump`, `psql`로 하는 점검의 몫, 슈퍼유저 몫(`superuser_reserved_connections`, 3)을 더한 수다. 연결마다 정렬·해시마다 `work_mem`을 쓸 수 있으므로 쓰지 않을 연결을 열어 두지 않는다. `database_max_connections`를 올리면 그만큼 올린다.
- `shared_buffers=4GB`, `effective_cache_size=16GB`: `shared_buffers`는 메모리의 약 17%로, DB만 도는 기기의 흔한 값(25%)보다 낮다: fvoci(협업 일꾼들과 형태소 분석기의 사전 약 85 MB)와 파일의 페이지 캐시가 같은 메모리를 쓴다. 검색은 DB의 일이어서 따로 띄우는 검색 서버의 힙은 없다. `effective_cache_size`는 메모리를 잡지 않는 계획기의 짐작으로, `shared_buffers`와 OS의 페이지 캐시를 합쳐 DB가 기대할 수 있는 크기다: 클수록 색인 스캔을 고른다. `wal_buffers`는 기본(-1)이 `shared_buffers`의 1/32을 16MB까지 잡으므로 여기서는 이미 16MB다.
- `work_mem=32MB`, `maintenance_work_mem=512MB`: `work_mem`은 질의의 정렬·해시 하나의 한도다(병렬 일꾼은 저마다, 해시는 그 2배까지). 40 연결이 하나씩 쓰면 1.25GB다. `maintenance_work_mem`은 색인을 만들 때(마이그레이션, `restore.sh`의 `pg_restore`)와 `VACUUM`의 것이고, autovacuum 일꾼(`autovacuum_max_workers`, 3)도 저마다 이만큼까지 쓴다. 넘치는지는 `pg_stat_database`의 `temp_files`·`temp_bytes`로 본다.
- `wal_compression=zstd`, `default_toast_compression=lz4`, `shared_preload_libraries=pg_stat_statements`, `pg_stat_statements.track=top`, `idle_in_transaction_session_timeout=5min`: `docker/compose.yaml`이 이미 거는 다섯 값이다. `override.yaml`의 `command`는 그 `command`를 통째로 바꾸므로 여기에도 적는다. 체크포인트 뒤 처음 고치는 페이지마다 WAL에 들어가는 페이지 전체(full-page write)를 zstd로 줄인다: 본문과 Yjs 상태처럼 큰 행을 자주 고치는 쓰기의 WAL과 디스크 쓰기가 준다. `default_toast_compression`은 TOAST가 압축하는 큰 값(행이 약 2KB를 넘게 하는 JSONB 본문, Yjs의 bytea)을 `pglz`보다 빠르게 압축하고 푼다. 그 뒤로 쓰는 값에만 걸리고, 있던 값은 다시 쓰일 때까지 `pglz`다. 이미지의 PostgreSQL은 lz4와 zstd를 넣어 지었다. `shared_preload_libraries=pg_stat_statements`와 `pg_stat_statements.track=top`은 클라이언트가 보낸 최상위 문장의 실행 시간과 행 수를 센다(뷰는 `postgres` 데이터베이스에 `roles`가 만들고 슈퍼유저가 읽는다). `idle_in_transaction_session_timeout=5min`은 할 일 없이 트랜잭션을 열어 둔 연결을 5분 뒤에 끊는다(fvoci 자신의 트랜잭션은 1분이다).
- `checkpoint_timeout=15min`, `max_wal_size=4GB`, `min_wal_size=512MB`: 체크포인트가 드물수록 full-page write가 준다. 대신 죽은 뒤 되살릴 때 최대 15분 치 WAL을 다시 읽고, 볼륨의 `pg_wal`이 `max_wal_size` 안팎까지 찬다. `pg_stat_checkpointer`의 `num_requested`가 `num_timed`보다 빨리 늘면 `max_wal_size`가 모자란 것이다. `checkpoint_completion_target`은 기본이 이미 0.9다.
- `random_page_cost=1.1`, `effective_io_concurrency=200`, `maintenance_io_concurrency=200`(기본 4, 16, 16. 17은 4, 1, 10): SSD에서는 임의 읽기가 순차 읽기와 거의 같은 값이므로 색인 스캔을 고르게 하고, 한 번에 미리 읽는 요청을 늘린다. 하드 디스크면 기본으로 둔다.
- `max_parallel_workers=4`(기본 8): 병렬 일꾼을 코어 수까지로 막아 fvoci의 몫을 남긴다. `max_parallel_workers_per_gather`와 `max_parallel_maintenance_workers`는 기본 2가 이 기기에 맞다. `max_worker_processes`는 기본 8로 둔다: 논리 복제 런처가 그 자리 하나를 차지하므로 4로 내리면 병렬 일꾼은 셋까지만 뜬다.
- `jit=off`: fvoci의 질의는 짧아서 JIT로 얻을 것이 적고, JIT가 걸리는 것(비용 추정만 큰 것)은 컴파일이 실행보다 길어지기 쉽다.

다른 기기에서는 비율을 따른다. 메모리를 따르는 것은 `shared_buffers` 15~25%(fvoci가 같은 기기면 낮은 쪽), `effective_cache_size` 65~70%, `maintenance_work_mem` 2% 안팎, `work_mem`은 그 `max_connections`배가 5% 안팎, `shm_size`는 `work_mem`의 60배 안팎이다: 8 GiB면 `1536MB`·`5GB`·`128MB`·`8MB`·`"512m"`, 16 GiB면 `3GB`·`11GB`·`256MB`·`16MB`·`"1g"`, 64 GiB면 `12GB`·`44GB`·`1GB`·`64MB`·`"4g"`. 코어를 따르는 것은 `max_parallel_workers`(코어 수), `max_parallel_workers_per_gather`와 `max_parallel_maintenance_workers`(그 절반, 4까지), `max_worker_processes`(`max_parallel_workers`+1 이상: 8코어면 `9`)이고, 병렬 해시 하나의 몫이 일꾼 수를 따라 커지므로 `shm_size`도 함께 늘린다. `max_connections`는 메모리가 아니라 `database_max_connections`를 따르고, WAL과 체크포인트의 값은 쓰는 양과 디스크를 따른다.

이 절이 말하는 기본값은 18 이미지의 것이다. 19 이미지는 `jit=off`와 `default_toast_compression=lz4`가 이미 이미지의 기본값이고, 17 이미지는 데이터 체크섬이 꺼진 채(`data_checksums=off`) 만들어지며 `effective_io_concurrency=1`, `maintenance_io_concurrency=10`이 기본값이다. 위 `override.yaml`의 값 18개는 17, 18, 19 어디서나 그대로 걸린다(19에서 두 줄은 기본값과 같을 뿐이다).

새 설치를 17로 띄우거나 백업을 17에 되살릴 때는 `override.yaml`의 `postgres`에 `image:`로 `.github/scripts/test-services.sh`의 `POSTGRES_17_IMAGE` 값(pgvector의 17 이미지, digest로 고정)을 주고 그와 함께 `environment: { PGDATA: /var/lib/postgresql/17/docker }`를 준다. 17 이미지는 `VOLUME /var/lib/postgresql/data`를 선언하므로, `docker/compose.yaml`의 마운트(`postgres-data:/var/lib/postgresql`)만 두면 데이터가 이름 붙은 볼륨이 아니라 그 안에 따로 걸리는 익명 볼륨에 들어간다: `down`이나 `rm`으로 컨테이너를 지운 뒤 다시 `up`하거나 볼륨을 다른 기기로 옮기면 빈 클러스터가 뜨고 표가 없다(지운 컨테이너의 데이터는 `down -v`가 아니었으면 떨어져 나간 익명 볼륨에 남는다). 값을 바꾼 뒤의 `up`처럼 컨테이너를 지우지 않고 새로 만들 때는 compose가 익명 볼륨을 새 컨테이너에 이어 붙여 데이터가 남는다. `PGDATA`를 주면 데이터가 18, 19와 같은 자리(볼륨의 `<주판>/docker`)에 들어가 새 컨테이너에서도 남는다. 마운트를 `/var/lib/postgresql/data`로 바꾸는 길은 쓰지 않는다: compose는 뒤 파일의 `volumes`를 앞 파일의 것과 합치므로 기본 마운트도 남고, 같은 마운트로 18이나 19에 올리면 그 이미지가 시작을 거절한다. `roles`는 `docker/compose.yaml`의 18 이미지 그대로 둔다(18의 `psql`이 17 서버에 역할을 만든다). 17을 `postgres:17`로 띄운 설치는 `image`만 이 17 이미지로 바꾼다: `PGDATA`와 볼륨은 그대로다.

## 키: 파일 저장소

| 키 | 환경 변수 | 타입 | 기본값 | 뜻과 범위 |
|---|---|---|---|---|
| `file_storage` | `FVOCI_FILE_STORAGE` | 문자열 | `"local"` | `local`(디스크) 또는 `s3`(S3와 S3 호환 저장소). 그 밖의 값이면 시작하지 않는다 |
| `file_storage_path` | `FVOCI_FILE_STORAGE_PATH` | 문자열 | `"./files"` | `local`일 때 파일을 두는 디렉터리. 파일은 그 아래 `.tmp/writing`에 다 쓴 뒤 제자리로 옮긴다(같은 파일시스템이라 원자적이다. `tmp_path`와 상관없다). 이 DB의 서버만 쓴다: 관리 소켓의 파일 대조(`removeUnrecorded`)는 서버가 만드는 모양의 자리(`<조직>/<보드>/<비밀>`)에서 이 DB가 이름하지 않는 파일을 지운다. 준비 상태(`GET /api/v1/ready`)는 5초에 한 번까지 `<file_storage_path>/.fvoci-ready`를 같은 길로 써서 읽고 지워 보고, 디렉터리가 없으면 만든다 |
| `max_file_bytes` | `FVOCI_MAX_FILE_BYTES` | 정수(1 이상, 바이트) | `104857600` | 올릴 수 있는 파일의 가장 큰 크기(100 MiB). 0이나 음수는 시작 오류다(예전에는 0이 "한도 없음"이었다). `upload_part_bytes` × 10,000(S3 멀티파트의 부분 수 한도)을 넘어도 시작 오류다. 단일 요청(`uploadFile`)과 TUS v1.0.0 재개 업로드(`tusCreate`/`tusPatch`) 모두 유효 `max_file_bytes`(요금제와 서버 설정 중 더 작은 값)를 넘으면 413(`file_too_large`)으로 거절한다 |
| `max_org_storage_bytes` | `FVOCI_MAX_ORG_STORAGE_BYTES` | 정수(`max_file_bytes` 이상, 바이트) | `53687091200` | 조직 하나가 저장할 수 있는 논리 파일·옛 판·열린 예약 바이트의 누적 상한(50 GiB, 휴지통 포함). 원자적 카운터(`org_storage`)로 검사하며 넘으면 507(`storage_full`, `limit`)으로 거절한다. `max_file_bytes`보다 작으면 시작 오류다 |
| `file_storage_s3.access_key_id` | — | 문자열 | `""` | 액세스 키. **비워 두면 S3 클라이언트가 환경에서 자격을 읽는다**(`AWS_ACCESS_KEY_ID`, `AWS_SECRET_ACCESS_KEY`, `AWS_SESSION_TOKEN` 등. 아래 "S3의 예") |
| `file_storage_s3.secret_access_key` | — | 문자열 | `""` | 비밀 키. `access_key_id`가 있을 때만 쓴다. 로그에 남기지 않는다 |
| `file_storage_s3.bucket` | `FVOCI_FILE_STORAGE_S3_BUCKET` | 문자열 | `""` | 버킷. `s3`이면 비어 있을 수 없다. 자격에는 읽고 쓰고 지우는 것 말고 버킷을 나열하는 권한(`s3:ListBucket`)도 있어야 한다: 없는 파일을 물으면 그것 없이는 403이 오고, 준비 상태(`GET /api/v1/ready`)는 작은 파일(`<key_prefix>/.fvoci-ready`)을 써서 읽고 지워 본다(5초에 한 번까지). 그래서 자격은 그 키에도 쓰고 읽고 지울 수 있어야 한다. 버전 관리가 켜진 버킷에서는 검사마다 그 키에 옛 판과 지움 표시가 쌓이므로, 그 키에 옛 판을 하루 뒤 지우는 수명 주기 규칙(NoncurrentVersionExpiration, ExpiredObjectDeleteMarker)을 건다. 또한 버전 관리를 켰다면 접두어 전체에도 `NoncurrentVersionExpiration`과 `ExpiredObjectDeleteMarker`를 함께 건다: 그러지 않으면 보드·조직·계정이 영구 삭제된 뒤에도 객체의 옛 판 바이트가 버킷에 남는다 |
| `file_storage_s3.key_prefix` | `FVOCI_FILE_STORAGE_S3_KEY_PREFIX` | 문자열 | `""` | 모든 객체 키 앞에 붙는 접두어. 앞뒤의 `/`는 떼고 쓴다. 버킷의 이 접두어 아래는 이 DB의 서버만 쓴다(`file_storage_path`의 파일 대조와 같다) |
| `file_storage_s3.region` | `FVOCI_FILE_STORAGE_S3_REGION` | 문자열 | `""` | 버킷의 리전. 비우면 S3 클라이언트의 기본값이다 |
| `file_storage_s3.endpoint` | `FVOCI_FILE_STORAGE_S3_ENDPOINT` | 문자열 | `""` | AWS가 아닌 S3 호환 저장소의 호스트(포트 포함, 스킴 없이). 있으면 경로 방식(`호스트/버킷/키`)으로 부른다. 비우면 AWS다 |
| `file_storage_s3.https` | `FVOCI_FILE_STORAGE_S3_HTTPS` | 참·거짓 | `false` | `endpoint`에 HTTPS로 닿는지. 거짓이면 HTTP도 허락한다 |
| `file_storage_s3.server_side_encryption` | `FVOCI_FILE_STORAGE_S3_SERVER_SIDE_ENCRYPTION` | 참·거짓 | `false` | 참이면 저장하는 객체에 서버 쪽 암호화(SSE-S3, `AES256`)를 청한다(서명한 업로드도 그 헤더를 서명한다). R2는 이 헤더를 받지 않고 모든 객체를 스스로 암호화하니 R2에서는 거짓으로 둔다 |
| `file_storage_s3.timeout_ms` | `FVOCI_FILE_STORAGE_S3_TIMEOUT_MS` | 정수(밀리초) | `0` | S3 요청 하나의 시간 제한(연결부터 답의 마지막 바이트까지). 0 이하면 답의 첫 바이트와 이어지는 바이트를 30초씩 기다리고, 요청 하나는 한 시간까지 간다(움직이는 긴 내려받기는 끊지 않는다). 어느 쪽이든 연결은 5초, 실패한 요청은 두 번까지 다시 보내되 처음 보낸 뒤 10초가 지나면 다시 보내지 않는다. 4초 넘게 답이 없는 요청은 준비 검사가 버킷을 다시 확인하게 한다 |
| `file_storage_s3.public_url` | `FVOCI_FILE_STORAGE_S3_PUBLIC_URL` | 문자열(URL) | `""` | 브라우저가 버킷에 닿는 주소. 객체의 키가 그 아래 경로가 된다(R2는 S3 API의 주소 `https://<ACCOUNT_ID>.r2.cloudflarestorage.com/<버킷>`: 서명한 URL은 사용자 지정 도메인에서 받지 않는다). 있으면 웹 앱이 파일을 서버를 거치지 않고 버킷에 바로 올린다(아래 "서명한 업로드"). `https`(이 기기의 저장소면 `http`)의 절대 URL이어야 하고 사용자·쿼리·조각을 담을 수 없다. 비우면 모든 업로드가 서버를 거친다 |

**S3의 예.** MinIO 같은 호환 저장소에 HTTP로 닿는다.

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

자격은 파일에 적지 않고 환경에서 준다.

```sh
AWS_ACCESS_KEY_ID=… AWS_SECRET_ACCESS_KEY=… fvoci-server --config config.json
```

`file_storage_s3`의 키 가운데 자격(`access_key_id`, `secret_access_key`)이 아닌 것은 `FVOCI_FILE_STORAGE_S3_`에 키를 대문자로 이은 환경 변수로도 바꾼다(표의 "환경 변수" 칸). 컨테이너 하나를 여러 환경에 띄울 때 쓴다. 자격은 `FVOCI_*`로 받지 않는다. `access_key_id`를 비우고 위처럼 표준 `AWS_*` 변수로 준다.

청크로 올리는 파일(`createUpload`)은 S3에서 멀티파트 업로드가 된다. 세션을 열 때 최종 자리에 멀티파트 업로드를 시작하고, 부분마다 확인한 뒤 버킷으로 보내고, 완료할 때 객체로 만든다. 버리거나 끝난 세션은 서버가 중단(abort)하고, 그 자리에 파일의 기록이 없는 객체가 있으면(완료의 답을 잃었거나 기록하기 전에 서버가 멈춘 것) 그것도 지운다. 서버가 멈춰 세션이 남으면 다음 정리에서 그렇게 한다. 서버가 그 사이에 멈추면 중단하지 못한 멀티파트 업로드가 버킷에 남아 저장 요금이 나가므로(S3의 멀티파트 업로드에는 만료가 없다), 버킷에 수명 주기 규칙 `AbortIncompleteMultipartUpload`를 둔다. 세션은 24시간까지이므로 2일이면 넉넉하다. AWS CLI로는:

```sh
aws s3api put-bucket-lifecycle-configuration --bucket 버킷 --lifecycle-configuration \
  '{"Rules":[{"ID":"abort-incomplete-uploads","Status":"Enabled","Filter":{},"AbortIncompleteMultipartUpload":{"DaysAfterInitiation":2}}]}'
```

Cloudflare R2는 같은 규칙이 기본으로 7일이다(버킷의 Settings → Object lifecycle rules에서 보고 고친다. `wrangler r2 bucket lifecycle add`의 `--abort-multipart-days`도 같다). 객체를 읽고 쓰는 R2 토큰은 이 규칙을 읽지 못하므로(403) 서버는 규칙이 있는지 보지 않는다: 버킷을 가진 계정으로 확인한다. 다른 S3 호환 저장소는 그 문서를 본다.

**서명한 업로드.** `file_storage`가 `s3`이고 `public_url`이 있으면 웹 앱은 파일의 바이트를 서버 대신 버킷에 바로 보낸다(아니면 위의 `createUpload`로 서버를 거친다. WebDAV, Zotero 플러그인, 가져오기는 언제나 서버를 거친다). 서버는 `createUpload`와 같은 검사(쓰기 권한, 파일 크기, 조직의 저장 용량, 열린 업로드의 수와 크기)를 한 뒤 새 키 하나에 쓰는 요청 하나에 서명해 URL로 준다. 서명은 `host`, `content-length`, `content-type`, `if-none-match: *`를 덮고 5분 뒤 끝난다: 다른 길이나 형식의 본문, 같은 키의 두 번째 `PUT`, 끝난 뒤의 `PUT`은 버킷이 거절한다. 10 MiB가 넘는 파일은 서버가 연 멀티파트 업로드의 부분마다 URL을 하나씩 받고, 완료는 서버가 한다. 서명하는 키는 서버에만 있다(브라우저나 기기로 가는 키는 없다). 올린 뒤 서버가 객체의 길이를 보고 내용을 한 번 읽어(SHA-256 다이제스트와, `createUpload`가 읽는 것과 같은 검색할 글) 파일로 만든다. 형식은 읽어서 정하지 않는다: 올릴 때 말한 `Content-Type`은 서명에 들어가 버킷이 그 `PUT`에서 맞춰 볼 뿐이다. 부분으로 올린 파일은 첫 커밋이 말한 부분의 `ETag`들이 그 업로드의 것으로 정해진다. 완료의 답을 잃은 뒤에 다시 온 커밋은 객체의 `ETag`가 그 부분들이 만드는 것(부분 MD5들의 MD5에 `-`와 부분 수)일 때만 그 객체를 받고, 부분의 `ETag`가 MD5가 아닌 저장소에서는 받지 않는다. 같은 업로드의 다른 커밋이 일하는 동안 온 커밋과, 서버가 함께 받는 수(읽는 것 4개, 기다리는 것까지 16개)를 넘은 커밋은 429 `uploads_busy`와 `Retry-After`를 받는다: 웹 앱은 같은 커밋을 3분까지 다시 보낸다. 받지 않는 객체는 지운다. 웹 앱이 그만둔 업로드(`cancelSignedUpload`)와 한 시간 안에 파일이 되지 않은 업로드의 객체도 지운다(URL이 끝나기 전에 시작해 늦게 닿는 `PUT`이 있으므로 URL이 끝나고 한 시간 뒤에). 그런 업로드의 멀티파트 업로드는 서버가 적어 둔 업로드 ID로 중단한다. R2는 열린 멀티파트 업로드를 나열할 때 처음에 준 것과 다른 ID를 매번 새로 답하므로, 서버는 나열된 업로드가 제 것인지를 키로만 가린다: 어느 업로드의 키도 아닌 것은 시작한 지 24시간이 지나면 나열된 ID로 중단한다. 그러고도 남는 것(서버가 오래 멈춘 동안의 것, 중단하지 못한 것)은 위의 수명 주기 규칙이 끝내므로, 서명한 업로드를 켠 버킷에는 그 규칙이 있어야 한다. 앱 페이지의 `connect-src`에는 `public_url`의 출처 하나만 더해진다.

버킷에는 앱의 출처에서 오는 `PUT`만 허락하는 CORS 규칙을 둔다. 출처에 와일드카드를 두지 않는다. R2 대시보드에서 버킷의 Settings → CORS Policy → JSON 탭에 다음을 넣는다(`AllowedOrigins`는 `server_url`의 출처 그대로):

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

`AllowedHeaders`는 웹 앱이 서명대로 보내는 헤더다(`Content-Length`는 브라우저가 쓴다). `ExposeHeaders`의 `ETag`는 웹 앱이 부분마다 읽어 서버에 넘기고, 서버가 그것으로 멀티파트 업로드를 완료한다. 걸린 규칙은 `npx wrangler r2 bucket cors list <버킷>`으로 본다([출처](https://developers.cloudflare.com/r2/buckets/cors/), 2026-12-08 판).

## 키: 세션

| 키 | 환경 변수 | 타입 | 기본값 | 뜻과 범위 |
|---|---|---|---|---|
| `session_idle_days` | `FVOCI_SESSION_IDLE_DAYS` | 정수(1 이상 1000000 이하) | `14` | 쓰지 않은 채 이만큼의 날이 지나면 세션이 끝난다 |
| `session_max_days` | `FVOCI_SESSION_MAX_DAYS` | 정수(1 이상 1000000 이하) | `90` | 로그인한 뒤 이만큼의 날이 지나면 얼마나 쓰든 세션이 끝난다 |

세션 쿠키에 따로 설정은 없다. 이름과 `Secure`는 `server_url`이 정한다(위).

## 키: 로그인 제한과 비밀번호 작업

| 키 | 환경 변수 | 타입 | 기본값 | 뜻과 범위 |
|---|---|---|---|---|
| `login_pair_free_failures` | `FVOCI_LOGIN_PAIR_FREE_FAILURES` | 정수(0 이상) | `5` | 한 주소가 한 계정에 연달아 실패해도 기다리지 않는 횟수 |
| `login_pair_base_delay_seconds` | `FVOCI_LOGIN_PAIR_BASE_DELAY_SECONDS` | 정수(1 이상, 10년 이하) | `30` | 공짜가 아닌 첫 실패 뒤의 기다림(초). 실패마다 두 배가 된다 |
| `login_pair_max_delay_seconds` | `FVOCI_LOGIN_PAIR_MAX_DELAY_SECONDS` | 정수(1 이상, 10년 이하) | `3600` | 한 주소가 한 계정에서 기다리는 가장 긴 시간(초). `login_pair_base_delay_seconds`보다 작을 수 없다 |
| `login_account_max_failures` | `FVOCI_LOGIN_ACCOUNT_MAX_FAILURES` | 정수(1 이상) | `100` | 어디서든 연달아 이만큼 실패하면 계정을 잠근다 |
| `login_account_lock_seconds` | `FVOCI_LOGIN_ACCOUNT_LOCK_SECONDS` | 정수(1 이상, 10년 이하) | `3600` | 계정이 잠겨 있는 시간(초) |
| `login_address_attempts_per_minute` | `FVOCI_LOGIN_ADDRESS_ATTEMPTS_PER_MINUTE` | 정수(0 이상) | `20` | 한 주소가 1분에 해 볼 수 있는 로그인과 가입, 초대 링크의 미리보기와 수락. 한 주소의 시도는 한 번에 하나씩 지나간다. 0이면 주소로 세지 않는다(모든 사용자가 한 주소에서 오고 프록시도 없는 서버) |
| `password_hash_concurrency` | `FVOCI_PASSWORD_HASH_CONCURRENCY` | 정수(1 이상) | `4` | 한꺼번에 하는 비밀번호 해시와 확인. 하나에 19 MiB와 몇 밀리초의 처리기가 든다 |
| `password_hash_queue` | `FVOCI_PASSWORD_HASH_QUEUE` | 정수(0 이상) | `16` | 해시할 차례를 기다릴 수 있는 요청의 수 |
| `password_hash_queue_seconds` | `FVOCI_PASSWORD_HASH_QUEUE_SECONDS` | 정수(1 이상) | `5` | 차례를 기다리는 시간(초). 넘으면 다시 해 보라고 답한다(429) |

## 키: 프록시

| 키 | 환경 변수 | 타입 | 기본값 | 뜻과 범위 |
|---|---|---|---|---|
| `trusted_proxies` | `FVOCI_TRUSTED_PROXIES` | 문자열 목록 | `[]` | 서버 앞의 역방향 프록시의 주소나 주소 범위(`10.0.0.0/8` 꼴). 이 주소에서 온 요청만 `X-Forwarded-For`가 말하는 주소에서 온 것으로 본다. 비우면 클라이언트가 서버에 바로 닿는다고 본다. 터널(cloudflared 같은 것)도 이런 프록시다: 서버가 보는 터널의 주소를 적는다(`docker/compose.yaml`의 프로필 `tunnel`이면 그 머리 주석). 읽는 머리글은 `X-Forwarded-For`뿐이고 `CF-Connecting-IP`는 읽지 않는다. 읽을 수 없는 값이 있으면 시작하지 않는다. `server_url`이 https이고 `serve_https`가 거짓인데 이 목록이 비면 시작할 때 경고한다(모든 클라이언트가 프록시 하나로 보여 로그인 제한이 모두에게 한꺼번에 걸리고, 공개 링크로 한 보드를 읽는 연결도 `public_link_connections_per_address`개까지만 받는다) |
| `log_client_address` | `FVOCI_LOG_CLIENT_ADDRESS` | 문자열 | `"full"` | 요청의 로그가 클라이언트의 주소를 보이는 꼴: `full`(주소 그대로), `hmac`(`secret_key`의 HMAC, 그것이 없으면 시작하지 않는다), `off`(보이지 않는다). 로그만 바꾼다. 아래 "로그" |

`docker/compose.yaml`의 프로필 `tunnel`로 터널을 쓰면 이 목록에 네트워크 `edge`의 범위를 적는다. 그 범위에는 Docker의 포트 프록시가 나르는 연결(호스트 자신에서, Docker Desktop이나 rootless에서 게시한 포트로 들어오는 것)이 오는 곳인 그 네트워크의 게이트웨이도 든다. 다른 연결이 제 주소를 지키는지는 Docker의 설정에 달렸다. 그래서 프로필을 켠 채 `FVOCI_BIND`를 루프백이 아닌 주소(`0.0.0.0` 같은 것)로 두면, 호스트의 어느 망에서든 그 포트에 닿는 사람이 서버가 믿는 `X-Forwarded-For`를 써서 가입·로그인·재설정의 요청 제한을 자기가 고른 주소로 받는다. 기본값(`127.0.0.1`)을 그대로 두거나, 그 포트에는 `X-Forwarded-For`를 덧붙이는 역방향 프록시만 닿게 한다.

## 키: 한도와 휴지통, 임시 파일

| 키 | 환경 변수 | 타입 | 기본값 | 뜻과 범위 |
|---|---|---|---|---|
| `max_request_bytes` | `FVOCI_MAX_REQUEST_BYTES` | 정수(1 이상, 바이트) | `12582912` | JSON을 받는 API 요청 본문의 가장 큰 크기(12 MiB: 카드의 본문 8 MiB와 가장 큰 속성 약 3.3 MB가 한 요청에 들어간다). 넘으면 413. 본문의 한도(8 MiB)보다 낮추면 그보다 큰 본문은 본문의 한도가 아니라 이 한도에 걸린다. 파일 올리기(`uploadFile`과 TUS `tusCreate`/`tusPatch`)에는 쓰지 않는다. 아카이브 가져오기(`importArchive`)는 업로드를 이름으로만 받는 JSON이라 이것을 따른다. 세션 없는 요청(64 KiB)과 WebSocket 메시지(64 KiB. Binary 프레임은 `collab_update_bytes`에 32바이트를 더한 것이 더 크면 그것까지)의 한도는 설정이 아니다 |
| `max_concurrent_large_bodies` | `FVOCI_MAX_CONCURRENT_LARGE_BODIES` | 정수(1 이상) | `8` | JSON을 받는 경로가 한꺼번에 읽고 푸는 64 KiB 넘는 본문의 서버 전체 수. 세션이나 쓰는 토큰의 본문은 실제로 보낸 것이 64 KiB를 넘는 순간 자리를 하나 잡고(밝힌 `Content-Length`로는 잡지 않는다), 처리기가 답할 때까지 쥔다. 자리가 없으면 429(`large_bodies_busy`)로 거절하고, `Retry-After`는 길을 막은 자리 가운데 가장 최근 것이 지금까지 쥐어진 시간과 최근에 자리가 쥐어진 시간 가운데 긴 쪽(1–60초)이다. 그런 본문은 다 올 때까지 계속 와야 하고, 아니면 408(`request_too_slow`)로 끊어 자리를 곧바로 돌려준다. 429와 408은 정해지는 즉시 답하고(HTTP/1.1에서는 답 뒤에 연결을 닫는다), 클라이언트가 그동안 보내는 남은 본문은 답 뒤에서 5초·16 MiB까지 읽어 버린다: 그러지 않으면 읽지 않은 본문을 두고 닫힌 연결이 답 대신 리셋으로 갈 수 있다. 5초 넘게 멈추면 끊는다. 64 KiB를 넘기 전에는 11초(유예 10초와 64 KiB가 초당 64 KiB로 걸리는 1초) 안에 넘어야 한다(그 앞에 서서 기다릴 수 없다). 자리를 잡은 뒤로는 그 앞의 64 KiB까지 쳐서 평균 초당 64 KiB(바닥, 0.5 Mbit/s)보다 뒤처지면 끊는다. 유예 10초는 요청이 아니라 계정의 것이다: 한 번에 그 계정의 본문 하나에만, 서버 전체로는 자리의 절반까지만 빌려 주고, 그것이 필요했던(바닥보다 1초 넘게 뒤처진) 본문이 끝나면 그 계정은 60초 동안 유예가 없다(12 MiB는 바닥으로 3분 12초, 유예까지 3분 22초를 쥘 수 있다). 그래서 자리 하나를 지키려면 요청을 어떻게 나눠 보내든 초당 64 KiB를 올려야 하고(자리를 다시 잡는 요청은 그 앞의 64 KiB로 1초를 산다), 유예가 덜어 주는 것은 계정마다 71초에 한 번 64 KiB로 11초다. 한 계정으로는 자리 하나에 초당 약 55 KiB, 두 자리에 초당 약 119 KiB(자리마다 약 59.5 KiB), 네 계정이 8자리를 다 쥐려면 초당 약 476 KiB(3.9 Mbit/s)가 들고, 계정이 아무리 많아도 유예는 4자리까지라 초당 약 279 KiB(2.3 Mbit/s)보다 싸지 않다. 다 온 본문은 처리기가 답할 때까지 자리를 쥐는데 이것은 바닥이 묶지 않는다(AI 경로는 AI 호출 하나마다 최대 25초). 본문을 JSON 나무(`serde_json::Value`)로 풀면 본문의 약 21배가 든다(12 MiB 본문 하나에 268.4 MB를 쟀다). 문서(`body`), MCP 메시지, 대상이 거절한 본문의 오류 답이 그렇게 풀리고 본문의 버퍼가 12 MiB(길이를 밝히지 않으면 두 배씩 늘어 최대 16 MiB) 더 들므로, 최악의 메모리는 대략 `max_concurrent_large_bodies × max_request_bytes × 23`(기본 `8 × (268 MB + 16 MiB) ≈ 2.3 GB`)이다. 다른 본문은 나무 없이 바로 풀어 그보다 훨씬 적다. 64 KiB 이하의 본문은 세지 않는다(하나의 나무가 약 1.4 MB) |
| `max_concurrent_large_bodies_per_account` | `FVOCI_MAX_CONCURRENT_LARGE_BODIES_PER_ACCOUNT` | 정수(1 이상) | `2` | 그 가운데 한 계정(세션이든 개인 API 토큰이든, 그 사용자)이 한꺼번에 보내는 수. 한 계정이 서버의 자리를 다 잡지 못하게 한다. 넘으면 `Retry-After`와 함께 429(`large_bodies_busy`) |
| `trash_retention_days` | `FVOCI_TRASH_RETENTION_DAYS` | 정수(1 이상 1000000 이하) | `30` | 지운 보드와 블록이 휴지통에 남아 되살릴 수 있는 날. 지나면 영구히 지운다. 어느 블록도(휴지통의 것까지) 가리키지 않는 파일도 그렇게 된 지 이만큼 지나면 지운다 |
| `upload_part_bytes` | `FVOCI_UPLOAD_PART_BYTES` | 정수(5242880–5368709120, 바이트) | `8388608` | 시작 시 `max_file_bytes`와 `max_import_bytes` 상한(`upload_part_bytes` × 10,000) 검증에 쓰이는 기준값(8 MiB). 실제 S3/R2 멀티파트 업로드(`StreamingBlobSink`·TUS v1.0.0)는 이 값을 파트 크기로 쓰지 않고, Cloudflare R2의 동일 비-말단 파트 크기 규칙을 지키기 위해 고정 `10 MiB`(`10,485,760` B) 버퍼를 쓴다 |
| `max_concurrent_large_uploads` | `FVOCI_MAX_CONCURRENT_LARGE_UPLOADS` | 정수(1 이상) | `8` | 서버 전체에서 동시에 진행할 수 있는 대용량(`> 10 MiB`) 업로드 수. 넘으면 `Retry-After`와 함께 429(`uploads_busy`)로 거절한다. 최악 업로드 메모리 상한은 `max_in_flight_s3_parts × 10 MiB + max_concurrent_large_uploads × 10 MiB`(기본 `4 × 10 MiB + 8 × 10 MiB = 120 MiB`, 파일 크기와 무관한 O(1))이며 텍스트 추출 캡처는 RAM 대신 `tmp_path`로 스필한다 |
| `max_concurrent_large_uploads_per_org` | `FVOCI_MAX_CONCURRENT_LARGE_UPLOADS_PER_ORG` | 정수(1 이상) | `4` | 조직 하나가 동시에 진행할 수 있는 대용량(`> 10 MiB`) 업로드 수. 넘으면 `Retry-After`와 함께 429(`uploads_busy`)로 거절한다 |
| `max_in_flight_s3_parts` | `FVOCI_MAX_IN_FLIGHT_S3_PARTS` | 정수(1 이상) | `4` | S3/R2로 동시에 전송 중인 `10 MiB` 멀티파트 조각의 서버 전체 상한. 최악 메모리 공식(`parts × part size × concurrency`: 전송 중 파트 `max_in_flight_s3_parts × 10 MiB` + 활성 대용량 스트림 버퍼 `max_concurrent_large_uploads × 10 MiB`)을 직접 상한 짓는다 |
| `upload_expiration_seconds` | `FVOCI_UPLOAD_EXPIRATION_SECONDS` | 정수(60 이상, 초) | `7200` | TUS 업로드 세션(`Upload-Expires`)과 미정산 저장소 예약의 만료 시간(기본 2시간). 백그라운드 청소(5분 주기)가 만료된 세션·예약, `< 10 MiB` 잔여 테일, 고아 S3 멀티파트(`ListMultipartUploads`)를 중단·제거한다 |
| `max_pending_upload_bytes` | `FVOCI_MAX_PENDING_UPLOAD_BYTES` | 정수(`max_file_bytes`와 `max_import_bytes` 이상, 바이트) | `2147483648` | 서버의 열린 TUS 업로드(`tusCreate`) 모두가 걸어 둘 수 있는 크기의 합(2 GiB). 넘는 업로드를 열면 429이고 `reason`이 `server_uploads_pending`이다. `max_file_bytes`보다 작으면 가장 큰 파일을 언제나 429로 거절하게 되므로 시작 오류다 |
| `max_import_bytes` | `FVOCI_MAX_IMPORT_BYTES` | 정수(1 이상, 바이트) | `268435456` | 가져올 수 있는 아카이브의 가장 큰 크기(256 MiB). 아카이브도 청크로 올리므로 `upload_part_bytes` × 10,000을 넘으면 시작 오류이고, `max_pending_upload_bytes`보다 커도 시작 오류다. 풀린 합계는 1 GiB까지다(고정). 메모리 과할당을 막은 기기(`vm.overcommit_memory=2`)에서는 항목 수를 꾸민 아카이브 하나가 서버를 멈출 수 있다: 읽는 크레이트가 선언된 항목 수만큼 먼저 잡는 자리는 여기서 막지 않는다 |
| `max_concurrent_exports` | `FVOCI_MAX_CONCURRENT_EXPORTS` | 정수(1 이상) | `2` | 서버가 한꺼번에 하는 내보내기(`exportContainerArchive`, `exportWorkspaceArchive`)의 수. 한 사용자는 하나씩이다(설정이 아니다). 내보내기는 아카이브를 다 보낼 때까지(클라이언트가 끊거나 `export_stall_seconds` 동안 아무것도 받지 않을 때까지) 자리를 잡는다. 넘으면 429이고 `reason`이 `server_exports_busy`(사용자의 것이 돌고 있으면 `export_running`)다. 0은 시작 오류다 |
| `export_stall_seconds` | `FVOCI_EXPORT_STALL_SECONDS` | 정수(1 이상) | `60` | 내보내기의 내려받기가 이 시간(초) 동안 한 바이트도 보내지 못하면 그만둔다: 임시 파일을 지우고 자리를 돌려주고 연결을 끊는다. 보낸 양은 서버의 버퍼(커널의 송신 버퍼와 HTTP 계층, 합쳐 몇 MiB)를 떠난 양이라, 클라이언트는 이 시간에 그만큼은 받아야 끊기지 않는다. 0은 시작 오류다 |
| `reader_memory_bytes` | `FVOCI_READER_MEMORY_BYTES` | 정수(바이트) | `0` | 파일을 읽는 자식 프로세스들(PDF 글자, Anki 덱)이 함께 쓸 메모리를 셈하는 서버의 메모리. 서버의 cgroup(v2)이 `memory.max`를 두면(그 위의 cgroup까지 가장 작은 것) 그것을 쓰고, 이 값이 그보다 작으면 이 값을 쓴다. cgroup이 두지 않으면 이 값, 0이면 호스트의 메모리다. 여기서 `reader_memory_headroom_bytes`를 뺀 것이 자식들의 예산이고, 자식은 제 주소 공간(Anki 1 GiB, PDF 1 GiB)을 이 예산에서 잡은 뒤에야 뜬다: 자리가 없으면 마감까지 기다렸다가 Anki 덱은 429(`server_imports_busy`), PDF는 바쁨으로 거절하고, 예산 전체보다 큰 자식은 바로 503이다(시작할 때 오류로 남긴다). 자식은 뜨면서 `oom_score_adj`를 1000으로 올려 메모리가 모자라면 서버보다 먼저 죽는다. 헤드룸 이하는 시작 오류다 |
| `reader_memory_headroom_bytes` | `FVOCI_READER_MEMORY_HEADROOM_BYTES` | 정수(바이트) | `536870912` | 그 메모리 가운데 서버가 제 일로 남겨 두는 몫(512 MiB). 자식들의 예산은 나머지다. 메모리가 헤드룸 + 1 GiB보다 작은 컨테이너에서는 자식 하나도 들지 않아 모든 PDF와 Anki 덱이 503이 되니(시작할 때 오류로 남는다), 이 값을 줄인다 |
| `max_concurrent_imports` | `FVOCI_MAX_CONCURRENT_IMPORTS` | 정수(1 이상) | `2` | 서버가 한꺼번에 하는 가져오기(`importArchive`)의 수. 한 사용자는 하나씩이다. 넘으면 429이고 `reason`이 `server_imports_busy`(사용자의 것이 돌고 있으면 `import_running`)이며 업로드는 열린 채 남는다. 열린 업로드의 한도(`max_pending_upload_bytes`)는 따로다. 0은 시작 오류다 |
| `max_comment_versions` | `FVOCI_MAX_COMMENT_VERSIONS` | 정수(1 이상) | `50` | 댓글마다 남기는 고치기 전 글(판)의 수. 맨 처음 쓴 글은 늘 남고 그 수에 든다. 넘으면 그 다음으로 오래된 판부터 버린다(`getCardCommentVersions`). 줄이면 그 뒤에 고쳐지는 댓글부터 줄어든다. 0은 시작 오류다 |
| `max_file_versions` | `FVOCI_MAX_FILE_VERSIONS` | 정수(1 이상) | `50` | 파일마다 남기는 판의 수. 지금의 판도 그 수에 든다. 새 판을 올리거나 지난 판으로 되돌려 넘으면 가장 오래된 판부터 버리고, 그 판의 바이트는 정리 작업이 지운다(`getFileVersions`). 줄이면 그 뒤에 새 판이 쓰이는 파일부터 줄어든다. 0은 시작 오류다 |
| `wiki_page_depth` | `FVOCI_WIKI_PAGE_DEPTH` | 정수(1 이상) | `10` | 위키의 페이지가 들어갈 수 있는 깊이(맨 위의 페이지가 1). 더 깊게 만들거나 옮기거나 되살리거나 복제하거나(페이지, 위키 통째) 아카이브에서 가져오면 400이고 `reason`이 `page_too_deep`이다(만들기와 옮기기는 `errors[0].pointer`가 `/parentId`). 조직의 한도로 읽는다(`App::limits`). 0은 시작 오류다 |
| `wiki_pages` | `FVOCI_WIKI_PAGES` | 정수(1 이상) | `5000` | 위키 하나가 가질 수 있는 페이지의 수(휴지통의 것은 세지 않는다). 넘게 만들거나 되살리거나 복제하거나(페이지, 위키 통째) 아카이브에서 가져오면 400이고 `reason`이 `too_many_pages`, `limit`이 이 값이다. 조직의 한도로 읽는다(`App::limits`). 0은 시작 오류다 |
| `tmp_path` | `FVOCI_TMP_PATH` | 문자열 | `""` | 서버의 임시 파일을 두는 디렉터리. 청크로 올리는 부분은 `file_storage`가 `s3`이어도 여기에 받는다(S3로 보낸 뒤 지운다). 업로드에 필요한 자리는 열린 업로드가 걸어 둔 크기의 합까지다(`max_pending_upload_bytes`). 가져오는 중인 아카이브는 업로드가 끝난 것으로 세어 이 합에 들지 않고, 가져오는 동안 아카이브 하나와 부분 하나, 풀어 낸 파일 항목 하나(`max_file_bytes`까지)의 자리를 차지한다. Anki 덱(`.apkg`)은 여기에 더해 그 컬렉션을 풀어 둔 사본 하나(`anki-…/`, 256 MiB까지)를 읽는 동안 두고, 어떤 길로 끝나든 답하기 전에 지운다(가져오는 중에 서버가 멈추어 남은 것은 다음 시작에 지운다). 사본은 서버가 읽지 않는다: 서버의 실행 파일을 갇힌 자식으로 띄워 파이프로 보내고, 자식은 그것을 메모리에서 SQLite로 읽는다(SQLite의 임시 저장도 메모리다. 자식은 파일을 열지 못한다). 동시에 가져오는 수는 `max_concurrent_imports`까지다. 내보내는 아카이브는 쓰고 보내는 동안 자리를 차지하고, 그 크기에는 한도가 없고 수는 `max_concurrent_exports`까지다. 끝나지 않은 업로드의 부분(`uploads/<uploadId>/`), 가져오는 중인 아카이브(`uploads/<uploadId>.importing-…/`)와 내보내는 중인 아카이브(`exports/`. 다 보내거나 그만두면 지운다)를 둔다. 그 아래 `uploads`와 `exports`는 서버의 것이다: 서버가 시작할 때 어느 업로드의 것도 아닌 것과 내보내다 남은 것, 그리고 `tmp_path` 바로 아래의 `anki-…/`를 지운다. 한 디렉터리를 두 서버가 함께 쓰지 않는다(`file_storage_path`도 그렇다. 시작할 때 `file_storage_path/.tmp/writing`을 비운다). 이 청소는 서버 잠금을 쥔 뒤에 하므로 같은 DB의 둘째 서버는 하지 못하지만, DB가 다른 두 서버가 한 디렉터리를 쓰는 것은 막지 않는다. 비우면 `file_storage_path` 아래 `.tmp`다. 시스템의 임시 디렉터리는 메모리에 있을 수 있어 쓰지 않는다 |

## 키: 본문의 공동 편집

카드 본문을 함께 고치는 동안 그 Y 문서는 서버가 자기 실행 파일을 작업자 모드로 띄운 자식 프로세스(작업자)가 쥔다. 서버와 작업자는 표준 입출력의 프레임으로만 이야기하고, 작업자는 파일·소켓·DB를 열지 않는다. 작업자가 죽거나 시간 안에 답하지 않으면 서버가 죽이고 다시 띄우며, 문서는 저장된 마지막 상태에서 다시 열린다. 잇달아 죽으면 다시 띄우기 전에 0.1초부터 두 배씩, 10초까지 기다린다. 한 문서에 대한 요청이 15분 안에 두 번 작업자를 죽이면 그 문서는 10초 동안 닫히고(`document_unavailable`), 거듭될 때마다 두 배씩, 5분까지 닫힌다.

| 키 | 환경 변수 | 타입 | 기본값 | 뜻과 범위 |
|---|---|---|---|---|
| `collab_workers` | `FVOCI_COLLAB_WORKERS` | 정수(1–64) | `1` | 띄우는 작업자의 수. 문서는 열 때 가장 적게 받은 작업자에게 간다. 한 조직의 한 사용자가 보낸 업데이트는 작업자가 몇이든 한 번에 하나씩 보낸다(두 카드에 함께 친 것은 차례로 받는다): 작업자를 끝낸 업데이트의 보낸 사람은 다음 것을 보내기 전에 거절된다 |
| `collab_documents_per_worker` | `FVOCI_COLLAB_DOCUMENTS_PER_WORKER` | 정수(1 이상) | `500` | 작업자 하나가 한꺼번에 쥐는 문서의 수. 그 밖에 열린 문서가 없는 카드의 기록을 카드에 쓰려고 잠깐 여는 문서는 서버 전체로 넷까지 따로 쥔다(모자라면 기다린다). 작업자는 문서들의 상태와 아직 접지 않은 되돌리기용 업데이트를 합쳐 (`collab_worker_memory_bytes` − 512 MiB) ÷ 32까지만 쥔다(기본값으로 32 MiB). 512 MiB는 업데이트 하나를 제자리에서 받아 고치는 동안 쓰는 여유 몫이고(증분 캐시로 100,000노드·8 MiB 본문 전 형상에서 라이브 편집·삭제 복구 시 추가 힙 스파이크 +0.0 MB, 최악 상주 힙은 `marks and formulas` 210 MB를 쟀다. 모자라 죽은 작업자는 다시 띄우고, 그때 받던 업데이트를 보낸 사람은 잠시 거절된다), 32는 상태 1바이트가 메모리에서 차지하는 양이다(노드가 많은 문서에서 프로그램이 청하는 것만 20–26배를 쟀고, 할당기가 그 둘레에 두는 것을 더했다). 넘게 하는 열기와 업데이트는 거절한다 |
| `collab_state_bytes` | `FVOCI_COLLAB_STATE_BYTES` | 정수(16777216–1073741824, 바이트) | `16777216` | 문서 하나의 저장된 상태의 가장 큰 크기(16 MiB). 8 MiB·100,000노드 본문의 문서(꾸밈이 가장 촘촘한 본문 포함)와 편집·삭제 여유를 담는다. 문서는 지운 것도 쥐고 있어 고칠수록 자란다. 넘게 하는 업데이트는 거절하고, 4분의 3에 이르면(새로 만든 직후에 이미 가까운 문서는 한도의 4분의 1 이상 더 자란 뒤) 서버가 카드의 본문에서 문서를 새로 만든다(편집자는 새로 받는다). 낮춰도 이미 저장된 문서는 받아들인 그대로 열리고, 넘는 문서는 본문을 카드에 쓴 뒤 새로 만든다 |
| `collab_update_bytes` | `FVOCI_COLLAB_UPDATE_BYTES` | 정수(1–`collab_state_bytes`, 바이트) | `65536` | 클라이언트가 보내는 업데이트 하나의 가장 큰 크기(64 KiB). 업데이트 하나에 드는 작업자의 시간은 주로 문서의 크기를 따른다. 변경마다 문서의 긴 목록을 걷게 하거나 긴 글을 여러 군데 자르게 지은 업데이트는 걸음이 3 Mi(약 315만)를 넘으면 거절한다(설정이 아니다. 지나가는 변경 하나, 또는 자르는 변경의 글자 256개가 한 걸음이다). 그런 변경은 문서를 상태에서 읽을 때마다 다시 걷는다: 받아들이면 문서를 읽는 걸음이 1 Mi(약 105만)를 넘게 되는 업데이트는(설정이 아니다) 고칠 것이 있으면 제자리에서 고친 뒤 기록하고 본문을 카드에 쓴 다음 곧바로 본문에서 문서를 다시 만들어(`docReset`) 보낸 업데이트를 잃지 않는다(기록한 뒤 카드에 쓰기 전에 서버가 내려가도 다시 열 때 기록에서 되살려 다시 만든다). 걷게 지은 변경이 없어도 세션 수천 개가 앞 세션에 이어 쓴 문서는 그 걸음에 이른다(세션마다 클라이언트 하나이고, 라이브러리는 앞 세션을 기다리는 변경들을 훑는다): 걸음이 거의 없다가도 가장 먼저 읽히는 세션 하나의 첫 문단으로 한 번에 넘는다. 그런 업데이트가 오기 전에 서버는 세션 하나가 더 먼저 읽히면 문서의 지금 변경들에 들 수 있는 걸음(센 걸음에서, 기다리는 변경을 훑는 몫만 가장 많은 경우인 문서의 변경 수 × 클라이언트 수 ÷ 128로 바꾼 것)을 보고 문서를 본문에서 미리 다시 만든다: 마지막 연결이 방을 나가 문서를 닫을 때는 그것이 한도의 8분의 1에 이르렀거나 클라이언트가 2,048개이면(쥔 연결이 없어 아무도 다시 받지 않는다), 방이 비지 않는 문서는 4분의 3에 이르면 연결들이 쥔 채로(`docReset`). 업데이트가 더하는 변경과 남의 변경 안에 쓰거나 지워 둘로 자르는 변경은 그 셈에 없다(하나마다 클라이언트 128개에 한 걸음): 클라이언트 수천 개의 문서에 그런 변경 수만 개를 넣는 업데이트도(고칠 것이 함께 있어도) 제자리에서 고쳐 받아들이고 곧바로 본문에서 다시 만든다. 걸음을 세기 전에 저장된 문서가 그 한도를 넘으면 읽지 않고 카드의 본문에서 다시 만든다(카드에 아직 쓰이지 않은 업데이트는 버린다). 한 클라이언트의 지우는 범위가 거꾸로 가거나 겹치는 업데이트도 거절한다. 문서가 이름 짓는 클라이언트가 16,384개를 넘게 하거나(상태를 읽는 시간이 클라이언트 수의 제곱으로 는다), 한 클라이언트의 변경이 지운 것까지 524,288개를 넘게 하거나(그 클라이언트의 변경을 자를 때마다 뒤의 변경을 모두 옮긴다), 문서 전체의 변경이 지운 것까지 786,432개(`768 × 1024`)를 넘게 하는 업데이트도 거절하고, 그 4분의 3에 이른 문서는 본문에서 다시 만든다(문서 전체 변경은 새로 만든 뒤 한도의 4분의 1 이상 더 자란 경우). 이것들보다 오래 걸리게 지은 업데이트는 `collab_worker_timeout_ms`에 작업자와 함께 끝나고, 저장되지 않으며, 보낸 연결은 닫히고, 보낸 사용자의 업데이트는 10초부터 두 배씩 1시간까지 거절된다(같은 조직에서 하루 안에 그런 사용자가 세 번째인 때부터는 조직 전체가). 받아들일 때의 한도다: 이미 기록된 업데이트는 낮춘 뒤에도 다시 적용된다 |
| `collab_worker_timeout_ms` | `FVOCI_COLLAB_WORKER_TIMEOUT_MS` | 정수(1 이상, 밀리초) | `10000` | 작업자의 답을 기다리는 시간. 넘으면 그 요청은 거절되고 작업자는 죽였다가 다시 띄운다 |
| `collab_recheck_seconds` | `FVOCI_COLLAB_RECHECK_SECONDS` | 정수(1–3600, 초) | `30` | 본문을 함께 고치는 방(`contracts/websocket.md` 6절)에 든 연결마다 아직 들어 있어도 되는지, 쓰는지 읽기만 하는지를 다시 묻는 간격. 보드에서 빠지거나 역할이 내려간 사람은 보통 이 안에, 길어야 이것의 두 배(묻는 데 걸리는 시간이 한 간격까지다) 뒤에 내보내지거나 읽기 전용이 된다. 한 번 물을 때 방에 든 사용자 하나에 DB 읽기 다섯 번이고(같은 사용자가 같은 방식(비밀번호, 어느 공급자)으로 만든 세션의 연결 여럿은 한 번에 묻는다), 한 방에서 여덟 사용자씩 함께 묻는다. 저장소가 답하지 못했거나 한 간격 안에 답을 얻지 못한 사용자는 2초 뒤에 한 번 더 묻고, 그래도 답이 없으면 그 연결을 방에서 내보낸다. 조직이 비밀번호를 받지 않게 되면(`ssoRequired`) 그 공급자로 만들지 않은 세션의 연결은 이 간격을 기다리지 않고 곧바로 그 조직의 방에서 나간다 |
| `collab_documents_per_connection` | `FVOCI_COLLAB_DOCUMENTS_PER_CONNECTION` | 정수(1–1024) | `8` | WebSocket 연결 하나가 한꺼번에 들 수 있는 방의 수. 넘는 `joinDoc`은 `docRefused`이고 `reason`이 `too_many_documents_joined`다 |
| `collab_connections_per_document` | `FVOCI_COLLAB_CONNECTIONS_PER_DOCUMENT` | 정수(1–10000) | `50` | 본문 하나의 방에 들 수 있는 연결의 수(같은 사용자의 탭도 하나씩 센다). 넘는 `joinDoc`은 `docRefused`이고 `reason`이 `document_full`이다. 변경 하나는 방의 다른 연결 모두에게 간다 |
| `collab_connections_per_user` | `FVOCI_COLLAB_CONNECTIONS_PER_USER` | 정수(1–10000) | `5` | 본문 하나의 방에 든 연결 가운데 한 사용자의 것일 수 있는 수(탭과 기기마다 하나). 넘는 `joinDoc`은 `docRefused`이고 `reason`이 `too_many_connections_joined`다. 한 사용자가 방(`collab_connections_per_document`)을 혼자 채우지 못하게 한다 |
| `collab_frames_per_second` | `FVOCI_COLLAB_FRAMES_PER_SECOND` | 정수(10–1000000) | `50` | 연결 하나가 1초에 보낼 수 있는 방의 Binary 프레임(sync 메시지와 커서)의 수. 쉬고 난 뒤에는 이만큼을 한꺼번에 보낼 수 있고 그 뒤로 1초에 이만큼씩이다. 문서 전체로 답하는 `joinDoc`과 sync step 1은 다섯으로, `leaveDoc`은 하나로 센다. 서버가 그 연결의 일을 하느라 읽지 못한 동안 쌓인 것은 그 시간만큼 더 받는다(60초 치까지): 한도 안에서 보낸 클라이언트가 서버가 느려서 넘지는 않는다. 넘는 `joinDoc`은 `docRefused`, 넘는 프레임은 그 프레임의 방에서 내보내기(`docLeft`)이고 `reason`이 `too_many_frames`다. 커서 프레임만은 넘어도 버릴 뿐이다 |
| `collab_queue_messages` | `FVOCI_COLLAB_QUEUE_MESSAGES` | 정수(16–65536) | `512` | 연결 하나에 보내려고 기다리게 두는 방의 메시지의 수. 바이트로는 `collab_state_bytes`의 두 배까지다(설정이 아니다). 넘으면 그 연결을 그 방에서 내보내고(`docLeft`, `connection_too_slow`) 방의 다른 연결은 그대로 받는다. 구독의 메시지(512개, 넘으면 연결을 닫는다)와는 따로 센다 |
| `collab_body_versions` | `FVOCI_COLLAB_BODY_VERSIONS` | 정수(2–1000) | `50` | 카드 하나의 본문에서 남겨 두는 판의 수(본문을 통째로 쓰면 앞의 본문과 쓴 본문이 함께 남으므로 둘부터다). 새 판이 생겨 이 수를 넘으면 가장 오래된 판부터 지운다(판의 번호는 이어서 센다. 편집자가 손으로 남긴 판도 함께 센다). 판 하나는 본문 전체이고, 판이 보여 주는 이미지의 파일은 그 판이 남아 있는 동안 지우지 않는다. 낮추면 카드마다 다음 판이 생길 때 넘는 판이 지워진다 |
| `body_versions_max_bytes` | `FVOCI_BODY_VERSIONS_MAX_BYTES` | 정수(1 이상, 바이트) | `67108864` | 카드 하나의 남겨 둔 본문 판들이 합쳐 차지할 수 있는 비압축 JSON 바이트 예산(기본 64 MiB). 새 판이 남아 합계가 이 값을 넘으면 가장 오래된 판부터 지운다(가장 새 판 하나는 이 값보다 커도 남긴다). 지워진 판만 보여 주던 파일은 정리 대상이 된다. 낮추면 카드마다 다음 판이 생길 때 넘는 판이 지워진다. 0은 시작 오류다 |
| `collab_version_minutes` | `FVOCI_COLLAB_VERSION_MINUTES` | 정수(1–1440, 분) | `10` | 본문을 함께 고치는 동안 판을 남기는 간격. 어느 판에도 없는 첫 변경에서 이만큼 지난 뒤 본문이 카드에 쓰일 때(또는 그다음 변경을 받을 때) 판을 남긴다. 그 밖에 가장 새 판 뒤로 본문을 고친 사람이 모두 방을 떠날 때(고치지 않은 사람은 남아 있어도 된다), 본문을 통째로 쓸 때, 서버가 멈출 때 남기고, 죽은 서버가 남기지 못한 판은 다음 시작 때 남긴다. 편집자가 지금 판을 남기라고 하면(`keepCardBodyVersion`, `keepPageBodyVersion`) 그때 남기고(손으로 남긴 판 뒤 1분 안에는 남기지 않는다), 간격은 그 뒤의 첫 변경부터 다시 센다. 본문이 가장 새 판과 같으면 남기지 않는다. 고치다가 멈춘 채 방에 머무는 동안에는 시간이 지나도 남기지 않고, 떠나거나 다시 고칠 때 남긴다 |
| `collab_worker_memory_bytes` | `FVOCI_COLLAB_WORKER_MEMORY_BYTES` | 정수(1073741824 이상이고 536870912 + `collab_state_bytes`의 32배 이상, 바이트) | `1610612736` | 작업자의 주소 공간 한도(1.5 GiB, 유닉스의 `RLIMIT_AS`). `collab_state_bytes`를 올리면 이것도 함께 올려야 한다. 모자라면 서버가 시작하지 않고 필요한 값을 알린다. 유닉스에서는 그 밖에 코어 파일 0, 열린 파일 16, 자기 프로세스 그룹, 리눅스에서는 서버가 죽으면 함께 죽기가 걸린다. Windows에는 이 한도가 없다 |

## 키: 공유와 보이는 것

| 키 | 환경 변수 | 타입 | 기본값 | 뜻과 범위 |
|---|---|---|---|---|
| `allow_public_links` | `FVOCI_ALLOW_PUBLIC_LINKS` | 참·거짓 | `false` | 참이면 보드와 위키를 읽기 토큰으로 공개 공유할 수 있다. 거짓이면 어느 읽기 토큰도 맞지 않는다 |
| `feedback_form_token` | `FVOCI_FEEDBACK_FORM_TOKEN` | 문자열 | `""` | 비어 있지 않으면 앱 안의 네이티브 피드백(`POST /api/v1/feedback`)을 저장하면서 해당 보드 접수 폼으로도 함께 전달한다 |
| `feature_flags` | — | 문자열에서 문자열로의 객체 | `{}` | 웹앱에 넘기는 기능 표시(`getClientConfig`의 `featureFlags`) |
| `name_display` | `FVOCI_NAME_DISPLAY` | 문자열 | `"username"` | 웹앱이 다른 사용자의 이름을 보이는 방식(`getClientConfig`의 `nameDisplay`) |
| `show_email_addresses` | `FVOCI_SHOW_EMAIL_ADDRESSES` | 참·거짓 | `false` | 사용자 목록에 이메일을 싣는지 |
| `allow_hwp_viewer` | `FVOCI_ALLOW_HWP_VIEWER` | 참·거짓 | `true` | 웹앱이 한글(HWP·HWPX) 문서를 보기 창에서 보여 주고 편집기(rhwp)로 고치게 하는지(`getClientConfig`의 `allowHwpViewer`). 거짓이면 카드의 첨부와 본문의 파일 블록에서 한글 문서는 다운로드로만 내준다: 보기 창은 그렇다고 말하고 다운로드 단추만 두며, rhwp의 엔진(WebAssembly)과 편집기는 받지도 띄우지도 않고 "편집"도 없다. 파일 이름이 아니라 내용으로 가리므로 이름을 바꾼 한글 문서도 같다. 이미 올라간 파일과 그 판은 그대로다. `entitlements = on`에서는 편집과 저장에 추가로 조직 요금제의 `can_edit_hwp_studio`가 필요하며, 거짓이면 한글 문서는 읽기 전용 미리보기로만 열린다 |

## 키: 관리자 소켓

관리 소켓에서 `POST /api/v1/admin/users/{username}/password-reset`을 보내면 `url`에 재설정 링크를 받는다. 운영자가 사용자에게 전달한다. 링크는 256비트 비밀값을 URL 조각(`#` 뒤)에 담고 서버에는 그 해시만 남는다. 비밀번호가 있는, 쓰이는 계정과 삭제를 기다리는 계정만 발급받는다. `POST /api/v1/password-reset/complete`에 `token`과 새 `password`를 보내면 1시간 안에 한 번 쓸 수 있고, 비밀번호 변경과 모든 세션 삭제가 함께 저장된다. 열린 WebSocket도 닫힌다. 관리 경로는 HTTP 리스너에서 열리지 않는다. 메일이 닿지 않는 사람의 가입은 `POST /api/v1/admin/users/{username}/email-verification`이 링크처럼 확인한다(로그인시키지는 않는다; 확인을 기다리는 가입이 없으면 404). 구성원 링크로 한 가입이면 들어간 조직에 운영자의 기록(`email_verified_by_operator`)이 남고, 제 조직을 세우는 가입과 손님은 그 전에 속한 조직이 없어 기록이 없다.

계정 삭제: 사용자가 계정 설정에서 삭제를 요청하면(비밀번호, 또는 비밀번호가 없는 계정은 방금 한 SSO 로그인으로 본인임을 보인다) 계정은 30일 동안 기다린다. 그동안 로그인하면 삭제 취소만 할 수 있고, 그 계정이 만든 초대 링크는 아무도 들이지 않는다. 기다림이 끝난 계정은 세션 정리 작업(시작할 때와 한 시간마다)이 지운다. 운영자는 관리 소켓에서 `POST /api/v1/admin/users/{username}/erase`로, 요청하지 않은 계정도 기다리지 않고 지울 수 있다(204, 그런 이름의 계정이 없으면 404, 아래의 유일한 관리자는 409). 유예 중에 비밀번호를 잊은 사람도 재설정 메일(또는 운영자의 재설정 링크, 비밀번호 지정 명령)로 새 비밀번호를 정하고, 로그인하면 취소 화면이 나온다. 재설정은 취소가 아니다. 지우기가 시작된 계정과 지운 계정에는 재설정 링크가 나가지 않고, 나간 링크도 듣지 않는다. 지우면 계정은 모든 조직·워크스페이스·보드·팀에서 빠지고 이름·이메일·비밀번호·SSO 연결·세션·설정·사이드바 분류·구독, 아무도 쓰지 않은 그 계정의 초대 링크가 지워지며, 식별자만 남은 행이 남는다. 쓴 것(카드, 페이지, 댓글, 버전)은 남고 작성자는 "탈퇴한 사용자"로 보인다. 감사 기록은 남고 그 사람의 신원(연결한 SSO 주소나 subject)만 지워진다. 혼자 관리하던 보드는 그 워크스페이스의 다른 관리자에게 넘어간다. 넘길 관리자가 없는 보드와, 혼자 관리하던 워크스페이스는 관리자 없이 남고 서버 로그에 경고로 남는다(조직 관리자가 들어가 정한다). 서버의 유일한 관리자와, 다른 사람이 있는 조직의 유일한 관리자는 지워지지 않는다(409, 로그에 남고 다음 정리 때 다시 본다). 아무도 없이 혼자 쓰던 조직은 계정과 함께, 안에 든 것까지 지워진다(파일의 객체는 파일 정리 작업이 이어서 지운다). 지우기를 시작할 때 그 조직의 SSO 설정을 지우고 초대 링크를 무효로 해 아무도 들어오지 못하게 한다. 그래도 그 사이에 누가 들어왔으면 조직은 남기되 관리자, SSO 설정, 초대 링크가 없는 상태가 되고 로그에 경고가 남는다(운영자가 관리자를 정해 주어야 한다). 지우는 것은 그 계정 자신의 주소로 온 초대뿐이고, SSO 공급자가 알려 준 주소로 온 초대는 건드리지 않는다. 서버의 첫 조직(서버 관리자가 따라오는 조직)은 예외로, 혼자 쓰고 있어도 계정과 함께 지워지지 않고 그 유일한 관리자도 지워지지 않는다. 이미 내려받은 아카이브, 이미 보낸 메일, 서버 로그, DB 백업에 남은 것은 지우지 못한다.

메일 주소 바꾸기: 사용자가 계정 설정에서 새 주소와 지금 비밀번호를 내면(틀린 비밀번호는 로그인과 같은 한도에 걸린다; 비밀번호가 없는 계정은 먼저 정한다) 메일을 보내는 서버는 새 주소로 확인 링크(`/confirm-email#토큰`, 24시간, 한 번, 서버에는 해시만)를 보내고, 링크를 열 때까지 계정의 주소는 그대로다(재설정 메일도 옛 주소로 간다). 링크는 로그인하지 않은 브라우저에서 열어도 된다. 바뀌면 옛 주소로 나가 있던 재설정 링크는 듣지 않고, 옛 주소로 알림 메일이 한 통 간다(새 주소는 적지 않는다). 기다리는 바꾸기는 계정마다 하나이고 7일 뒤 사라지며, 다시 요청하면 앞의 것을 무르고, 취소할 수 있고, 비밀번호가 바뀌거나 계정 삭제를 요청하면 함께 끝난다. 새 주소가 다른 계정이나 확인을 기다리는 가입의 것이면 답은 같고(204) 링크만 나가지 않는다. 기다리는 바꾸기는 주소를 쥐지 않으므로, 그 사이 다른 사람이 그 주소로 가입하면 링크는 듣지 않는다. 링크와 알림은 재설정 메일의 줄로 가고 `mail_reset_per_account_hour`를 계정마다(링크와 알림을 따로), 받는 주소마다 센다. 계정의 수는 링크를 청할 때마다 센다: 메일이 나가지 않은 요청도 하나이므로, 뒤에 받는 메일의 수로 그 주소가 남의 것인지 가를 수 없다. 메일을 보내지 않는 서버는 주소를 확인하지 않는 가입과 같이 비밀번호만으로 바로 바꾸고, 그때는 남의 주소를 409(`email_taken`)로 말한다. 삭제를 기다리는 계정은 바꾸지 못한다.


| 키 | 환경 변수 | 타입 | 기본값 | 뜻과 범위 |
|---|---|---|---|---|
| `serve_admin_socket` | `FVOCI_SERVE_ADMIN_SOCKET` | 참·거짓 | `false` | 참이면 관리 API를 유닉스 소켓으로 연다(비밀번호 재설정, 관리자 지정 등) |
| `admin_socket_path` | `FVOCI_ADMIN_SOCKET_PATH` | 문자열 | `"/var/tmp/fvoci_local.socket"` | 그 소켓의 경로 |

## 키: 지표

| 키 | 환경 변수 | 타입 | 기본값 | 뜻과 범위 |
|---|---|---|---|---|
| `metrics_address` | `FVOCI_METRICS_ADDRESS` | 문자열(`호스트:포트`) | `""` | Prometheus 지표를 내는 주소. 비어 있으면 지표를 모으지 않고 아무것도 듣지 않는다. 주소가 있으면 API와 **다른 리스너**를 그 주소에 열고 `GET /metrics`만 Prometheus의 글 형식으로 답한다(그 밖의 길은 404이고, 거절은 API와 같은 `application/problem+json`이며 그것이 가리키는 `/problems`의 글도 여기서 내준다). API의 리스너에는 지표의 길이 없다. 호스트는 이름(글자·숫자·`-`의 마디를 점으로 이은 것, 끝 마디는 글자로 시작), 점 넷의 IPv4, 괄호 안의 IPv6(`[::1]:9092`)이고 빠질 수 없다(`0x7f.1`, `127.1` 같은 다른 IPv4 표기는 받지 않는다). 모든 인터페이스는 `0.0.0.0:9092`(IPv4)나 `[::]:9092`(IPv6)이고, `listen_loopback_only`가 참이면 모든 인터페이스에서 듣게 되는 주소(이 둘, `[::ffff:0.0.0.0]`, 그리로 풀리는 이름)는 시작 오류다. 그 밖의 주소는 적힌 대로 듣는다. 포트는 0–65535의 수(앞에 0 없이)이고, 0은 빈 포트 아무것이며 고른 주소를 로그에 남긴다. 꼴이 틀리면(`:9092`, `localhost`, 괄호 없는 IPv6, 영역이 붙은 IPv6, 서비스 이름) 무엇이 틀렸는지 말하며, 그 주소에서 들을 수 없으면(이미 쓰임, 이 기기의 주소가 아님) 시작하지 않는다. 인증은 `metrics_token`을 따르고, `serve_https`와 관계없이 평문 HTTP다. 모니터링만 닿는 안쪽 주소(루프백, 사설망)에 묶는다. 요청 로그에 남기지 않는다. 긁을 때 DB를 세는 조회가 둘 있다: 열린 업로드는 5초에 한 번까지, 살아 있는 세션은 1분에 한 번까지(세션 표 전체를 훑는다). 긁기가 아무리 잦아도 DB에 묻는 것은 그만큼이다. 둘은 나란히 돌고 긁기는 각각 2초까지 기다리며, 같은 조회는 DB가 답할 때까지 동시에 하나다. 준비 상태(`GET /api/v1/ready`의 확인, 5초 동안 기억한다)도 긁을 때 보고 `fvoci_ready`로 낸다 |
| `metrics_token` | `FVOCI_METRICS_TOKEN` | 문자열 | `""` | 지표 리스너의 `GET /metrics`가 요구하는 bearer 토큰. 비어 있으면 인증이 없다. 값이 있으면 `Authorization: Bearer <토큰>`이 맞아야 하고, 없거나 틀리면 401(`WWW-Authenticate: Bearer realm="metrics"`, 틀린 것에는 `error="invalid_token"`)이며 그때는 아무것도 읽지 않는다. `Authorization` 머리글이 둘 이상이면 어느 것도 받지 않고 순서와 값에 상관없이 401(`error="invalid_request"`)이다. 환경 변수가 빈 값이면 파일의 값을 둔다. 글자열이 아닌 값(따옴표 없는 수)은 그 값을 되풀이하지 않는 오류로 시작하지 않는다. 설정돼 있으면 32자 이상이어야 하고, 짧으면(환경 변수로 준 것도) 키 이름과 '32자 이상'만 말하고 값도 그 길이도 말하지 않는 오류로 시작하지 않는다. 비교는 SHA-256 다이제스트를 일정 시간에 견준다. 글자는 RFC 6750의 것(영문자, 숫자, `-._~+/`, 끝의 `=`)만 받고, 아니면 시작하지 않는다. 로그, 오류 문구, `Debug` 출력에 나오지 않는다. 토큰이 있어도 평문 HTTP이므로 지표 리스너는 안쪽 주소에 둔다 |

## 키: 메일 보내기

메일은 선택 사항이다. 보내는 길은 `mail_transport`가 정한다: SMTP 릴레이(직접 설치), 또는 공급자의 HTTP API(Cloudflare Email Service, Amazon SES, OCI Email Delivery). 비우면 `smtp_host`가 있을 때 SMTP, 없으면 메일을 보내지 않는다. 메일이 켜지면 보낼함의 봉인한 링크를 재시작 뒤에도 열 수 있어야 하므로 `FVOCI_SECRET_KEY`가 필수이며, 없으면 `FVOCI_SECRET_KEY`를 말하며 시작하지 않는다. 고른 길이 읽지 않는 키(다른 공급자의 키, SMTP가 아닌 길의 `smtp_host`·`smtp_user`)가 있으면 그 키를 말하며 시작하지 않고, 고른 길에 필요한 키가 빠져도 그 키를 말하며 시작하지 않는다. 비밀 값(Cloudflare의 API 토큰, SES의 비밀 키, OCI 개인 키 파일의 내용)은 로그·오류·`Debug`에 나오지 않는다. SES에는 `SendEmail`(API v2)로 MIME 그대로(`Content.Raw`) 한 사람씩 보낸다. OCI에는 `SubmitEmail`(`/20220926/actions/submitEmail`)로 제목·평문·HTML을 한 사람씩 보내고, 요청은 API 키로 서명한다(HTTP Signatures, `rsa-sha256`). OCI의 메시지는 2 MB(머리글·base64 포함)까지다. OCI는 승인되지 않은 보내는 사람만이 아니라 없는 구획·정책도 `404 NotAuthorizedOrNotFound`로 답하고, Cloudflare는 틀린 계정 ID에 `404`로 답한다: 둘 다 모든 메일이 같은 답을 받는 설정의 잘못이라 길이 막힌 것으로 본다(아래). SES 샌드박스 계정은 확인된 주소에만, 하루 200통·초당 1통까지 보낸다(`mail_per_second` 기본 1이 맞는다). 공급자 쪽의 도메인·보내는 사람 승인은 운영자의 일이다: SES가 승인되지 않은 보내는 사람을 거절하면(`400`) 그 메일의 영구 실패이고 로그에는 응답 코드만 남는다. 메일이 켜지면 로그인 화면에서 비밀번호 재설정 메일을 요청하고, 사람 관리·손님 초대 화면에서 기존 초대 링크를 여러 주소로 보낸다. 초대 메일은 주소마다 따로 보낸다. 구성원 링크는 그대로 보내고 만료·사용 횟수를 바꾸지 않는다. 손님 링크는 한 사람이 한 번 쓰므로, 받는 사람마다 같은 보드·역할·만료의 한 번 쓰는 손님 링크(자식 링크)를 보낼 차례에 따로 만들어 보낸다. 자식 링크는 요청에 쓴 링크(부모)와 받는 주소를 적고, 만든 사람은 보낸 사람이다. 영구 실패나 확인된 지연 실패로 포기한 메일의 새 자식 링크는 거둔다(보낸 사람이 다시 보낼 수 있다). 반대로 시간 초과나 연결 끊김처럼 전달 여부가 불확실한 시도에서는 만든 자식 링크를 거두지 않고 보낼함에 봉인해 두었다가 다음 시도에서 같은 링크를 그대로 다시 쓴다. 부모 링크는 그대로 남고 틀일 뿐이라, 쓰인 뒤에도 거두거나 만료되기 전에는 메일이 나간다. 부모 링크를 거두면 아직 쓰이지 않은 자식 링크도 함께 거둔다. 사람 관리 화면과 보드 공유 창의 손님 링크 목록은 자식 링크의 받는 주소를 보인다. 보내기 전마다 초대 권한과 링크를 다시 확인한다. 비밀번호 재설정 요청의 답은 계정 유무와 관계없이 같고, 계정 조회와 보내기는 배경 작업이다. 비밀번호 없는 계정에는 재설정 메일을 보내지 않는다. 요청은 출처 주소마다 로그인과 같은 설정(`login_address_attempts_per_minute`)으로 따로 세고, 이메일로는 세지 않는다: 남이 내 주소로 요청해도 나는 막히지 않는다. 한 계정에 가는 메일은 `mail_reset_per_account_hour`까지이고, 넘은 요청도 답은 같으며 아무것도 잠그지 않는다. 재설정을 마치면 그 계정(사용자 이름과 이메일)의 로그인 잠금과 재설정을 마친 주소의 기다림이 끝난다(다른 주소의 기다림은 남는다). 메일은 영어·한국어 평문과 HTML로 보낸다: 받는 사람의 언어 설정에 맞는 글이 있으면 그것, 없으면(`auto`, `ja` 같은 것) 보낸 사람의 설정과 요청한 화면의 언어, 그것도 없으면 영어다. `/ready`는 SMTP에 연결하지 않는다. 메일의 링크는 `server_url`에서 나오므로 받는 사람이 닿는 공개 주소여야 한다(루프백 주소면 시작할 때 경고를 남긴다).

`docker/compose.yaml`은 이 표의 환경 변수를 모두 서버에 넘긴다(`mail_transport`, `email_verification`, 공급자의 키와 한도는 `.env`가 정할 때만 넘겨 덮어 쓴 `config.json`의 값을 지우지 않는다. `smtp_*`·`mail_from`과 비밀의 `*_FILE`은 늘 넘기므로, 비어 있어도 그 파일의 값보다 앞선다). 비밀(`FVOCI_SMTP_PASSWORD`, `FVOCI_CLOUDFLARE_API_TOKEN`, `FVOCI_SES_SECRET_ACCESS_KEY`, OCI 개인 키의 PEM인 `FVOCI_OCI_PRIVATE_KEY`)은 `.env`에서 Docker secret으로 받고, 서버에는 `/run/secrets/` 아래의 파일로 닿는다(OCI의 것은 그 파일이 `oci_private_key_file`이 된다). 쓰지 않는 공급자의 비밀은 `.env`에 빈 값으로 둔다(`docker/.env.example`): 그 줄이 없으면 compose가 시작하지 않는다.

| 키 | 환경 변수 | 타입 | 기본값 | 뜻과 범위 |
|---|---|---|---|---|
| `email_verification` | `FVOCI_EMAIL_VERIFICATION` | 불 | `false` | 켜면 가입은 계정을 만들지 않고(답은 202, 세션 없음) 가입한 주소로 확인 링크(`/verify-email#토큰`, 24시간, 한 번)를 보낸다. 링크를 열면 그때 계정과 조직·첫 워크스페이스를 만들고 그 브라우저를 로그인시킨다. 확인은 가입한 사람만 끝낸다: 가입한 브라우저(202가 준 `HttpOnly` 쿠키 `fvoci_signup`, https에서는 `__Host-fvoci_signup`, 7일, 세션이 아니다)에서는 링크만으로, 다른 곳에서는 가입 때 정한 비밀번호를 함께 내야 한다(없으면 403 `password_required`, 틀리면 로그인의 401과 같은 한도, 링크는 쓰이지 않는다). 그 전의 가입은 누구의 조회에도 나오지 않고 이름과 주소만 쥐며(같은 이름·주소의 가입은 409. 다만 가입한 브라우저에서 다시 가입하면 앞 가입을 버리고 받아, 주소를 고쳐 같은 사용자 이름으로 바로 가입할 수 있고 초대 링크의 쓰임도 돌아온다), 7일 안에 확인하지 않으면 주기 청소가 지워 이름과 주소가 다시 풀린다. 확인 전의 로그인은 비밀번호가 맞을 때만 403(`email_unverified`)이고, 틀리면 계정이 없을 때와 같은 401이다. 확인 메일은 재설정 메일과 같은 줄·차례로 가고 한 주소에 시간당 `mail_reset_per_account_hour`통까지다. 메일을 보낼 길이 없으면 이 키를 말하며 시작하지 않는다. 켜기 전에 만든 계정, 공급자로 만든 계정은 그대로 들어온다. 조직의 공급자가 주소를 증명하며 들어오면(새 계정이든 있던 계정이든) 같은 주소로 그 조직의 초대 링크에서 기다리던 가입은 그때 지워진다(이름과 링크의 쓰임이 풀린다). `getLoginOptions`의 `emailVerification`이 웹에 알린다 |
| `mail_transport` | `FVOCI_MAIL_TRANSPORT` | 문자열 | `""` | `smtp`, `cloudflare`, `ses`, `oci`. 비우면 `smtp_host`가 있을 때 `smtp`, 없으면 메일을 보내지 않는다. 다른 값은 시작하지 않는다 |
| `mail_api_endpoint` | `FVOCI_MAIL_API_ENDPOINT` | 문자열 | `""` | 공급자의 요청이 공급자의 공식 주소 대신 가는 곳(`https://호스트[:포트]`, 경로·질의·자격 없이). 테스트의 가짜 공급자를 위한 것이고 `http`는 루프백 IP로 쓴 주소(`127.0.0.1`, `[::1]`)만 받는다(이름은 받지 않는다). 공급자로의 요청은 프록시 환경 변수를 쓰지 않는다. 비우면 공급자의 주소(Cloudflare `https://api.cloudflare.com`, SES `https://email.{ses_region}.amazonaws.com`, OCI `https://cell0.submit.email.{oci_region}.oci.oraclecloud.com`: 다른 렐름은 이 키로 준다). SMTP에는 쓰지 않는다 |
| `cloudflare_account_id` | `FVOCI_CLOUDFLARE_ACCOUNT_ID` | 문자열 | `""` | `cloudflare`일 때 필수. Email Service로 보내는 Cloudflare 계정 ID(영문자·숫자) |
| `cloudflare_api_token` | `FVOCI_CLOUDFLARE_API_TOKEN` | 문자열 | `""` | `cloudflare`일 때 필수. 메일 보내기 권한이 있는 API 토큰(`Authorization: Bearer`). 로그에 남기지 않고, 글자열이 아닌 값은 그 값을 되풀이하지 않는 오류로 시작하지 않는다 |
| `ses_region` | `FVOCI_SES_REGION` | 문자열 | `""` | `ses`일 때 필수. SES가 보내는 AWS 지역(`us-east-1` 같은 것, 영소문자·숫자·`-`). 끝점의 호스트와 서명(SigV4, 서비스 `ses`)에 쓴다 |
| `ses_access_key_id` | `FVOCI_SES_ACCESS_KEY_ID` | 문자열 | `""` | `ses`일 때 필수. `ses:SendEmail`을 할 수 있는 IAM 사용자의 장기 접근 키(영문자·숫자). 세션 토큰이 필요한 임시 키(`ASIA`로 시작)는 시작하지 않는다 |
| `ses_secret_access_key` | `FVOCI_SES_SECRET_ACCESS_KEY` | 문자열 | `""` | `ses`일 때 필수. 그 비밀 키. 로그에 남기지 않고, 글자열이 아닌 값은 그 값을 되풀이하지 않는 오류로 시작하지 않는다 |
| `oci_region` | `FVOCI_OCI_REGION` | 문자열 | `""` | `oci`일 때 필수. Email Delivery가 보내는 OCI 지역(`us-ashburn-1` 같은 것, 영소문자·숫자·`-`). 승인된 보내는 사람이 있는 지역이어야 한다 |
| `oci_tenancy` | `FVOCI_OCI_TENANCY` | 문자열 | `""` | `oci`일 때 필수. 테넌시의 OCID(서명의 `keyId` 첫 조각) |
| `oci_user` | `FVOCI_OCI_USER` | 문자열 | `""` | `oci`일 때 필수. API 키를 가진 사용자의 OCID |
| `oci_fingerprint` | `FVOCI_OCI_FINGERPRINT` | 문자열 | `""` | `oci`일 때 필수. 그 API 키의 지문: 콘솔이 보이는 꼴대로 소문자 16진수 두 자리 16쌍을 `:`로 이은 것(`12:34:…`). 다른 꼴은 시작하지 않는다 |
| `oci_private_key_file` | `FVOCI_OCI_PRIVATE_KEY_FILE` | 문자열 | `""` | `oci`일 때 필수. API 키의 개인 키 파일(PEM, PKCS#8 또는 PKCS#1, 암호 없이, RSA 2048–8192비트). 시작할 때 읽고, 읽지 못하거나 쓸 수 없으면 이 키를 말하며(내용은 말하지 않고) 시작하지 않는다 |
| `oci_compartment` | `FVOCI_OCI_COMPARTMENT` | 문자열 | `""` | `oci`일 때 필수. 승인된 보내는 사람(`mail_from`)이 있는 구획의 OCID |
| `smtp_host` | `FVOCI_SMTP_HOST` | 문자열 | `""` | SMTP 호스트 이름이나 IP. `mail_transport`가 비었을 때 이것이 있으면 SMTP로 보낸다. 스킴·포트·공백 없이 쓴다 |
| `smtp_port` | `FVOCI_SMTP_PORT` | 정수(1–65535) | `587` | SMTP 포트 |
| `smtp_tls` | `FVOCI_SMTP_TLS` | 문자열 | `"starttls"` | `starttls`(필수 업그레이드), `tls`(처음부터 TLS), `none`(암호화 없음). TLS는 시스템의 인증서 신뢰를 쓴다 |
| `smtp_user` | `FVOCI_SMTP_USER` | 문자열 | `""` | SMTP 인증 사용자. 비밀번호와 함께 주거나 둘 다 비운다 |
| `smtp_password` | `FVOCI_SMTP_PASSWORD` | 문자열 | `""` | SMTP 인증 비밀번호. 로그에 남기지 않는다 |
| `mail_from` | `FVOCI_MAIL_FROM` | 문자열 | `""` | 모든 메일(어느 길이든)의 보내는 주소 하나. 메일이 켜지면 필수이고 시작할 때 검사한다. 표시 이름과 줄바꿈은 받지 않는다 |
| `mail_per_second` | `FVOCI_MAIL_PER_SECOND` | 정수(1 이상) | `1` | 모든 메일(재설정과 초대, 다시 하는 것까지)이 함께 지키는 초당 보내기 시도 수. 기다리는 재설정 메일이 초대보다 먼저 차례를 얻는다. 기본 1은 새 공급자 계정(샌드박스)의 한도에도 맞는다: 공급자가 허락하는 만큼 올린다 |
| `mail_reset_per_account_hour` | `FVOCI_MAIL_RESET_PER_ACCOUNT_HOUR` | 정수(1 이상) | `3` | 한 계정에 지난 한 시간에 보낼함에 넣은 재설정 메일의 천장(메모리에서 센다). 재설정 메일의 수는 이것과 복구 메일의 15분이 묶는다. 넘으면 메일을 보내지 않고(답은 그대로 204) 정보 로그와 `fvoci_password_reset_mail_dropped_total{reason="account_limit"}`에 센다. 계정도 출처도 잠그지 않는다 |
| `mail_drain_concurrency` | `FVOCI_MAIL_DRAIN_CONCURRENCY` | 정수(3–64) | `4` | 보낼함에서 동시에 보내는 메일의 수. 하나는 늘 복구(재설정·가입 확인·주소 변경)의 몫이고 나머지를 초대·마감 알림·연 1회 통지가 쓴다. 조직이 여럿이면 다른 조직의 메일이 기다리는 동안 한 조직은 이보다 둘 적게(적어도 1) 쓴다. 공급자의 동시 연결 한도를 넘지 않게 정한다 |
| `mail_attempts` | `FVOCI_MAIL_ATTEMPTS` | 정수(1–20) | `8` | 메일 하나의 시도의 천장. 길이 "잠시 뒤 다시"라고 하면 1초에서 네 배씩 자라 한 시간까지 기다리며 이만큼 시도하고 포기한다(`given_up`). 기본 8이면 마지막 시도는 첫 시도의 40분에서 83분 뒤다. 막힌 길의 시도는 세지 않는다 |
| `mail_outbox_retention_days` | `FVOCI_MAIL_OUTBOX_RETENTION_DAYS` | 정수(1–90) | `7` | 결과가 난 메일을 받는 주소와 함께 보낼함에 두는 날 수. 지나면 매시간 지우며, 메일 보내기가 꺼진 서버에서도 잠금을 쥔 서버가 보존 기간이 지난 행을 계속 정리한다. 결과 없이 그만큼 기다린 메일은 포기로 적는다 |
| `invitation_mail_recipients` | `FVOCI_INVITATION_MAIL_RECIPIENTS` | 정수(1 이상) | `20` | 초대 메일 요청 하나의 받는 사람 수(중복 포함)의 천장. 넘으면 400(`too_many_recipients`) |
| `invitation_mail_per_hour` | `FVOCI_INVITATION_MAIL_PER_HOUR` | 정수(`invitation_mail_recipients` 이상) | `100` | 워크스페이스마다 지난 한 시간에 줄 세운 초대 메일의 천장(메모리에서 센다). 이 요청의 메일까지 넘으면 아무것도 보내지 않고 429(`invitation_mail_limit`, `Retry-After`) |
| `invitation_mail_per_org_hour` | `FVOCI_INVITATION_MAIL_PER_ORG_HOUR` | 정수(`invitation_mail_recipients`와 `invitation_mail_per_hour` 이상, 작으면 시작하지 않는다) | `300` | 한 조직(그 워크스페이스 모두)이 지난 한 시간에 줄 세운 초대 메일의 천장(메모리에서 센다). 이 요청의 메일까지 넘으면 아무것도 보내지 않고 429(`invitation_mail_limit`, `Retry-After`). 지금은 모든 조직이 이 값이고, 서버는 조직의 한도(`App::limits`)로 읽는다 |
| `invitation_mail_per_address_hour` | `FVOCI_INVITATION_MAIL_PER_ADDRESS_HOUR` | 정수(1 이상) | `5` | 받는 메일 주소 하나에 서버 전체(모든 조직 합산)에서 지난 한 시간에 보낼 수 있는 초대 메일의 천장(메모리에서 센다). 넘은 주소는 응답 차이 없이 조용히 건너뛰며 손님 초대 링크도 만들지 않는다. 0은 시작 오류다 |

메일은 보낼함(`mail_outbox`, 조직의 벽 밖의 표 하나)에 받는 사람 하나에 한 줄로 쌓이고, 서버 잠금을 쥔 서버가 비운다. 줄은 그 원인과 같은 트랜잭션에서 넣는다: 가입과 초대된 가입(가입 확인), 주소 변경 요청(변경 확인 링크), 주소 변경의 확인(옛 주소로 가는 알림), 되돌리기(그 알림), 마감 알림(앱 안의 알림과 함께), 연 1회 통지(그해의 기록과 함께). 원인이 데이터베이스의 쓰기가 아닌 것(재설정 요청, 가입 확인을 다시 보내기, 주소 변경 링크를 다시 보내기, 초대 메일 요청)은 요청이 따로 한 트랜잭션에서 넣는다. 보내기는 `mail_drain_concurrency`까지 동시이고 하나는 늘 복구(재설정·가입 확인·주소 변경과 그 알림)의 몫이다. 줄은 복구, 초대와 마감 알림, 연 1회 통지의 차례로, 같은 차례에서는 보낼 때가 이른 것부터 맡는다. 조직이 여럿인 서버에서 다른 조직의 메일이 기다리면 한 조직은 `mail_drain_concurrency − 2`(적어도 1)까지만 동시에 보낸다. 맡기(`FOR UPDATE SKIP LOCKED`의 짧은 문장 하나)는 그 줄을 한 시간 빌리고 시도를 하나 센다. 보내기는 트랜잭션 밖에서 하고, 시도마다 `mail_per_second`의 차례를 받으며, 그 결과를 적는다. 한 번의 시도는 10초까지다(HTTP 연결은 그 가운데 5초까지, 리다이렉트는 따르지 않는다). 보내는 길의 답이 "잠시 뒤 다시"(SMTP 4xx, `454` 포함, 답이 없는 시간 초과, 연결이 도중에 끊김, HTTP `408`·`429`·`5xx`와 HTTP의 연결·시간 초과, SES의 `ThrottlingException`·`TooManyRequestsException`·`LimitExceededException`(초당·하루 한도), OCI의 `400 LimitExceeded`(분당·하루 한도))이면 1초에서 네 배씩 자라 한 시간까지 기다린 뒤(위쪽 절반은 무작위, 길이 기다릴 시간을 말하면 적어도 그만큼) 다시 하고, `mail_attempts`번째 시도도 그러면 포기한다(`given_up`). "영구 실패"(SMTP 5xx, HTTP의 그 밖의 4xx, Cloudflare가 2xx로 받고 `permanent_bounces`에 둔 받는 사람)이면 `refused`로 끝나고 다시 하지 않는다. 인사에서 서버를 거절하는 릴레이(`554`)는 받는 사람의 거절과 가를 수 없어 메일마다의 영구 실패로 센다. "길이 막힘"(SMTP `530`·`534`·`535`·`538`처럼 서버의 자격을 받지 않는 답, 연결·TLS를 맺지 못함, `smtp_tls`가 바라는 STARTTLS나 자격에 맞는 인증 방식이 없는 릴레이, HTTP `401`·`403`과 따르지 않는 `3xx`, OCI와 Cloudflare의 `404`, SES의 `SendingPausedException`·`AccountSuspendedException`)은 메일의 잘못이 아니므로 그 시도를 세지 않고 1분 뒤에 다시 한다. 막힌 동안에는 1분에 한 번만 시도하고 그 시도는 복구 메일이 먼저 쓴다. 복구 메일 가운데 `email_changed`를 뺀 나머지는 넣은 지 15분이 지나면 포기한다: 늦은 링크는 도움이 되지 않는다(`email_changed`는 7일 유효한 되돌리기 링크를 실으므로 복구 우선순위를 유지하되 15분으로 버리지 않고 장애 뒤에도 보낸다). 길이 막히면 오류 로그 한 줄과 `fvoci_mail_path_down`(막힘 1, 아님 0)이 남고, 메일을 받거나 길의 답으로 한 메일만 거절하면 길이 열린 것으로 보고 정보 로그를 남긴다. "잠시 뒤 다시"가 세 번 잇따르면(공급자의 하루 한도로 본다) 초대 메일은 1분(길이 말한 시간, 15분까지) 기다리고 재설정 메일만 시도한다. 보낸 메일이 하나 나오면 초대도 다시 나간다.

결과는 한 번만 적고 바꾸지 않는다(트리거가 막는다): `sent`(길이 받음), `refused`(영구 실패), `suppressed`(억제 목록), `given_up`(시도를 다 씀, 늦은 복구 메일, 봉인한 비밀을 열지 못함, 보존 기간 동안 결과가 없음), `withdrawn`(쓸 때 원인이 더는 서 있지 않음: 링크나 초대가 끝났거나 계정이 떠났거나 보낸 사람이 더는 보낼 수 없거나 주소가 바뀜. 비밀번호가 바뀌거나 주소가 바뀌어 계정의 링크가 끝나면 그 트랜잭션이 재설정과 주소 변경 링크의 메일을 거둔다: 보내는 중인 것도, 링크를 만들기 전에 그것을 알아 만들지 않는다. 이렇게 거둔 것은 지표에 세지 않는다). 결과는 로그(종류, 결과, 시도, 응답 코드만)와 `fvoci_mail_outcomes_total{kind,outcome}`(`kind`: `password_reset`·`email_verification`·`email_change`·`email_changed`·`email_reverted`·`invitation`·`due_reminder`·`privacy_notice`)에 센다. 기다리는 메일의 수와 가장 오래 기다린 메일이 보낼 때를 넘긴 초는 긁을 때 읽는 `fvoci_mail_outbox_waiting{lane}`과 `fvoci_mail_outbox_oldest_due_seconds{lane}`(`lane`: `recovery`·`invitation`·`notice`)이고, 읽지 못하면 `fvoci_mail_outbox_read_failures_total`에 센다. 공급자의 응답 글, 메일의 주소·토큰은 로그에도 지표에도 남기지 않는다.

가입 확인·주소 변경의 링크는 시도할 때마다 새로 만들어 앞의 것을 끝내고, 손님 초대 링크도 시도마다 새로 만든다(확인된 미전달 시도의 새 링크는 거두고, 시간 초과·연결 끊김처럼 전달이 불확실한 시도의 링크는 거두지 않고 보낼함에 봉인해 다음 시도에서 그대로 다시 쓴다). 재설정 링크는 시도할 때마다 새 일회용 링크를 만들며, 어느 하나를 쓰면 계정의 재설정 링크가 모두 함께 끝난다. 구성원 초대 링크와 주소를 되돌리는 링크(그리고 전달 불확실 뒤 재시도하는 손님 초대 자식 링크)는 만들어 둔 것을 보내야 하므로, 보낼함에는 AES-256-GCM으로 봉인해 둔다(`FVOCI_SECRET_KEY`에서 `mail-outbox/v1`로 끌어낸 키, 메일의 식별자를 덧붙인 자료로). 메일이 켜진 서버는 시작할 때 `FVOCI_SECRET_KEY`가 필수이며, 없으면 시작하지 않는다(무작위 키 대체 없음). 키를 바꾸면 그 전에 봉인된 메시지는 열지 못해 포기한다(`given_up`, 까닭 `unreadable`). 보낼함에 평문 토큰은 없다.

같은 메일이 두 번 갈 수 있는 때는 셋이다: 길이 받았지만 그 답을 잃어(시간 초과, 끊긴 연결) 다시 시도할 때, 길의 답과 결과를 적는 사이에 서버가 멈추었거나 잠금을 잃어 다음 서버가 시작하며 빌림을 풀고 다시 보낼 때, 결과를 적는 것이 세 번(0.5초, 1초 뒤) 잇따라 실패해 한 시간의 빌림이 끝난 뒤 다시 보낼 때다. 어느 종류든 두 번 받아도 해가 없다: 가입 확인과 주소 변경은 시도마다 새로 만든 링크가 앞의 것을 끝내고, 재설정은 새 일회용 링크를 만들되 하나를 쓰면 나머지도 모두 끝나며, 손님 초대는 답을 못 받은 시도의 링크를 거두고 새로 만들고, 구성원 초대와 되돌리기는 두 메일이 같은 링크이며, 알림과 통지는 같은 말을 두 번 한다. 정상 종료는 받은 요청을 끝내고 보내는 중인 메일을 10초 기다린다. 차례를 기다리던 메일은 시도를 세지 않고 놓는다: 보낼함에 남아 다음 서버가 보낸다. 잠금을 잃은 서버도 그것을 알면 비우기를 멈추고 차례를 기다리던 메일을 놓는다. 다시 시도와 놓기는 맡을 때의 빌림이 그대로일 때만 적으므로, 다음 서버가 풀고 다시 맡은 메일을 건드리지 않는다.

보낼함은 매시간 다듬는다: 결과가 `mail_outbox_retention_days`보다 오래된 줄은 받는 주소와 함께 지우고, 결과 없이 그만큼 기다린 줄(보내는 중인 것은 빼고)은 `given_up`으로 적어 다시 그만큼 둔다. 계정을 지우면 그 계정에 딸린 줄도 지운다. 받는 주소는 결과가 날 때까지와 그 뒤 보존 기간 동안만 남는다(기본 7일, 많아야 90일). 메일이 꺼져 있으면 운영자가 위 관리 소켓으로 링크를 발급한다.

## 키: 본문 검색

카드, 위키 페이지, 일기의 항목, 강좌의 단원의 제목과 본문, 그리고 그것이 보여 주는 파일의 이름과 뽑아 낸 글은 서버의 DB에서 찾는다. 따로 띄우는 검색 서버는 없고, 검색은 다른 읽기처럼 조직의 벽(`org_wall`) 안에서 돈다. 글은 Rust 형태소 분석기(`crates/analyzer`)가 읽은 낱말로 색인한다: 한국어는 형태소로("환불 규정"이 "환불규정을"을, "배포하다"가 "배포합니다"를, "보고서작성"이 "보고서를 작성했습니다"를 찾는다), 다른 글자는 낱말로(`getUserName`은 `user name`으로도, `v1.2.3`은 `1.2.3`으로도) 찾는다. 질문의 낱말이 모두 그 블록의 제목과 본문에 있거나, 모두 그것이 보여 주는 파일 하나에 있어야 한다(둘에 나뉘어 있으면 찾지 않는다). 순서는 `ts_rank`로, 제목이 본문보다, 파일이 그 둘보다 낮게 무게를 받고, 같으면 최근에 고친 것이 먼저다. 분석이 찾은 것이 요청한 수보다 적고 질문이 세 글자 이상이면 글자로도 찾는다(`pg_trgm`): 제목과 본문 속의 낱말 일부("port"가 "report"를), 파일 이름의 일부와 오타("quartely"가 "quarterly-report.pdf"를). 조각은 본문의 첫 일치 둘레 160자쯤이고 그 안의 모든 일치를 표시한다.

색인은 두 곳에 있다. `search_blocks`는 블록마다 한 행(제목, 본문의 앞 64 KiB, 분석한 `tsvector`, 분석기의 판)이고, 블록을 쓰는 트랜잭션이 함께 쓴다: 트랜잭션 하나가 스스로 분석하는 것은 32 KiB까지이고, 그보다 긴 것(휴지통에서 돌아오는 보드의 카드들, 가져오기)은 판 0으로(벡터는 있던 것 그대로) 쓰여 서버의 색인 작업(`index_search`, 2초마다, 서버 잠금을 쥔 서버에서)이 몇 초 안에 분석한다. 블록이 휴지통으로 가거나 지워지면 그 행도 같은 트랜잭션에서 간다. 파일의 벡터는 `files` 행에 있고, 이름이나 글이 바뀌면 트리거가 판을 0으로 돌려 색인 작업이 분석한다. 색인 작업은 낡은 행이 있는 조직을 차례로 돌며(지난 실행이 끝난 조직의 다음부터) 한 번에 한 조직의 한 묶음(64행, 256 KiB까지)을 잠금 없이 읽어 트랜잭션 밖에서 분석하고, 행마다 짧은 트랜잭션에서 `FOR NO KEY UPDATE SKIP LOCKED`로 잡아 읽은 그대로일 때만 쓴다: 한 조직이 밀려도 다른 조직의 행은 같은 실행에서 분석되고, 파일을 가리키는 카드의 `FOR KEY SHARE`는 기다리지 않는다. 쓰기가 실패한 행은 30초, 실패할 때마다 두 배로 한 시간까지 건너뛰고 그 뒤의 행으로 간다. 분석기의 판(`ANALYZER_VERSION`)이 오르면 옛 판의 행도 같은 작업이 다시 분석한다. 검색은 `SECURITY DEFINER` 함수 둘(`workspace_search_fts`, `workspace_search_trgm`)이 한다: 벽 아래에서는 `@@`와 `ILIKE`가 GIN 색인 조건이 되지 못하므로(누설 방지 함수가 아니다) 함수가 `fvoci.org`에서 조직을 읽어(없으면 아무것도 답하지 않는다) 그 조직의 색인만 읽는다. 함수는 순위를 매기기 전에 줄인다: 맞고 읽는 사람의 컨테이너·종류·템플릿 제외를 지난 행을 블록의 글에서 400개, 파일에서 400개까지만 색인에서 꺼내고, 그것만 질문의 낱말 32개까지로 `ts_rank`한다(`ts_rank_cd`는 쓰지 않는다). 질문은 친 글의 앞 4,096자를 먼저 자르고 정규화한 뒤 1,024자까지 읽는다. 글자로 찾기(`workspace_search_trgm`)는 글자나 숫자가 셋 이어진 질문만 한다: `...`·`???`처럼 그런 것이 없는 질문에는 트라이그램이 없어 색인 전체를 읽게 되므로, 서버와 함수 모두 아무것도 찾지 않는다.

DB가 찾은 것마다 지금 그 사람이 읽는 것인지 다시 확인하고, 그 수는 걸러진 것이 있었는지를 말하지 않는다(역할을 가진 컨테이너가 10,000개를 넘는 사람은 워크스페이스 전체에서 찾아 걸러 낸다). 3초 안에 끝나지 않으면 DB가 그 문장을 멈추고(`statement_timeout`) 503(`search_unavailable`)이다. 한 번에 도는 DB 검색은 서버 전체에서 넷까지다. `getClientConfig`의 `searchEnabled`는 늘 `true`다. 한 사람은 1초에 다섯 번까지 찾을 수 있고(쉬었다가는 한 번에 그 두 배까지) 넘으면 429와 `Retry-After`다: 이것은 설정 키가 아니다. 공개 사이트(`/s/{slug}`)의 검색은 접속 주소(IPv6는 /64)마다 같은 수이고, 서버 전체에서 한 번에 둘까지 돈다(구성원의 검색과는 따로). 지표: `fvoci_search_requests_total`, `fvoci_search_request_duration_seconds`, `fvoci_search_empty_results_total`, 그리고 작업 `index_search`의 `fvoci_job_*`.

글의 뜻으로도 찾는다(의미 검색). 공유 조직의 카드·페이지·항목·단원(`search_blocks`), 파일의 이름과 글, 논문 서재의 페이지를 512토큰 이하의 조각(한 출처에 32조각까지)으로 나눠 1,024차원 벡터(`halfvec(1024)`, L2 정규화)로 만들어 `block_vectors`·`file_vectors`·`page_vectors`에 둔다. 벡터마다 그것을 만든 모델(공급자와 모델 이름)을 적고, 검색은 조직의 지금 모델의 벡터만 읽는다: 모델이 바뀌면 옛 벡터는 한 번에 1,000행씩 지워지고 글은 처음부터 다시 줄을 선다. 개인 공간과 일기의 글은 줄에 서지 않고 읽히지도 않는다: 쓰기의 트리거와 작업이 글을 읽는 문장이 함께 그것을 뺀다. 글을 고치면 같은 트랜잭션이 그 출처의 벡터를 지우고 다시 줄을 세운다. 줄(`embedding_jobs`)은 서버의 작업(`embed_text`, 서버 잠금을 쥔 서버에서 2초마다, 한 번에 하나)이 가장 오래전에 돌본 조직부터 조직마다 출처 8개씩 읽어(`FOR UPDATE SKIP LOCKED`) 조각 8개씩 보내고, 읽은 그대로일 때만 쓴다. 글 때문에 실패한 출처는 30초, 실패할 때마다 두 배로 한 시간까지 뒤에 다시 하고 8번째에 그만둔다(실패한 까닭이 그 행에 남는다). 공급자가 실패하면(상태, 연결, 시간, 거부된 주소) 그 출처들은 시도로 세지 않고 돌려 놓고 그 조직을 같은 식으로 쉬게 한다.

어디로 보내는지는 조직의 요금제가 푼 능력만 보고 정한다: 개인 공간은 어디로도 보내지 않는다. 플랫폼의 서비스는 `can_use_hosted_embeddings`가 있고 아래의 두 차선이 다 있을 때, 조직이 고른 공급자(OpenAI, Gemini, Voyage)와 그 키(BYOK, `FVOCI_SECRET_KEY`로 AES-256-GCM 봉인)는 `can_use_byok_embeddings`가 있을 때, 조직의 엔드포인트(`custom`, OpenAI와 같은 모양)와 "플랫폼으로 보내지 않음"은 `can_enforce_private_embeddings`가 있을 때 쓴다. 조직의 공급자는 운영자의 주소가 아니므로 늘 이그레스 가드를 지난다: `https`만, 이름에 점이 있거나 공인 주소인 호스트, 해석한 주소가 모두 공인 주소일 때 그 주소로만 연결하고, 리디렉션을 따르지 않고, 연결 3초·요청 30초, 답은 벡터 하나에 48 KiB까지 읽는다. 플랫폼의 서비스는 운영자가 둔 것이라 시작할 때 주소의 모양만 확인한다(`https://호스트[:포트]`, 경로·질의·자격 없이, `http`는 루프백 IP만). 서버가 `/v1/embeddings`를 붙여 OpenAI와 같은 모양으로 묻고, 키는 `Authorization: Bearer`로 보낸다. 질문 차선은 검색이 기다리는 질문을, 색인 차선은 작업의 묶음을 받는다. 차선 하나만 있으면 플랫폼의 모델은 쓰지 않는다. 서버를 세우는 법은 `deploy/oci-embed/README.md`가 말한다. 지표: 작업 `embed_text`의 `fvoci_job_*`. 조직의 관리자는 조직 화면의 "의미 검색"(`/org/{orgId}/embeddings`)에서 공급자·모델·엔드포인트·키·"플랫폼으로 보내지 않음"을 고른다: 요금제가 주지 않는 것은 403 `plan_limit`, 가드가 거절할 엔드포인트의 모양은 저장하기 전에 400이다. 키는 답·로그·오류에 나오지 않고 그것을 준 공급자와 엔드포인트에서만 남으며, 바꾼 설정은 작업의 다음 실행이 먼저 다시 푼다. "시험"은 지금 글이 가는 곳에 회원의 것이 아닌 낱말 하나를 검색의 질문처럼(1초, 차단기) 보내고 결과를 한 낱말로 답한다.

검색은 낱말로 찾은 목록과 질문에 가장 가까운 벡터의 목록을 RRF(k=60)로 합친다: 워크스페이스 검색, 논문 서재 검색, MCP의 `paper_search`가 그렇다. 벡터의 목록도 낱말의 목록과 같은 사람이 읽을 수 있는 것만 담고, 같은 3초 안에 데이터베이스 검색의 같은 차례(한 번에 넷)로 찾되 벡터는 그 가운데 둘까지만 쥔다: 둘 다 쓰이고 있으면 벡터는 묻지 않고(`busy`) 나머지 둘은 늘 낱말의 몫이다. 질문은 질문 차선으로 1초 안에, 서버 전체에서 한 번에 여덟까지 보낸다. 한 곳이 잇달아 세 번 실패하면 30초 동안 그곳에 보내지 않는다. 벡터를 얻지 못해도 검색은 실패하지 않고 낱말로만 찾은 것을 200으로 답한다. 무엇 때문인지는 워크스페이스 검색의 머리글 `search-vectors`와 논문 검색의 `vectors`가 말한다. 값은 `on`, `vectors_off`(모델이 없음, 개인 공간), `indexing`(모델이 바뀌는 중), `busy`, `breaker_open`, `timeout`, `rate_limited`, `provider_failed` 가운데 하나다. 번호(`#12`)로 찾는 검색은 묻지 않는다. 지표: `fvoci_search_vectors_total{used}`.

| 키 | 환경 변수 | 형 | 기본값 | 뜻 |
|---|---|---|---|---|
| `embed_url` | `FVOCI_EMBED_URL` | 문자열 | `""` | 플랫폼의 임베딩 서비스. 아래의 차선이 비었을 때 그 차선의 주소다. 비우면 플랫폼의 서비스가 없다 |
| `embed_query_url` | `FVOCI_EMBED_QUERY_URL` | 문자열 | `""` | 질문 차선(검색이 기다리는 질문, 1초 안에). 비우면 `embed_url` |
| `embed_index_url` | `FVOCI_EMBED_INDEX_URL` | 문자열 | `""` | 색인 차선(작업의 묶음, 한 번에 하나, 60초 안에). 비우면 `embed_url` |
| `embed_api_key` | `FVOCI_EMBED_API_KEY` | 문자열 | `""` | 두 차선에 보내는 Bearer 토큰. 공백 없는 ASCII 512자까지. 로그와 오류에 나오지 않는다 |
| `embed_model` | `FVOCI_EMBED_MODEL` | 문자열 | `"BAAI/bge-m3"` | 플랫폼의 서비스가 쓰는 모델의 이름. 벡터마다 적히고, 바꾸면 그 서비스를 쓰는 조직의 벡터를 처음부터 다시 만든다 |

## 키: 조직의 로그인 공급자

조직마다 OIDC 공급자를 하나 둘 수 있다(`PUT /api/v1/org/{orgId}/oidc`, 그 조직의 관리자). 서버가 공급자에게 보내는 요청(discovery, 토큰, 키)은 `https`의 주소에만 가고, 리다이렉트를 따라가지 않고, 프록시를 쓰지 않으며, 응답은 1 MiB와 10초(연결 5초)까지다. 이름을 풀어 나온 주소가 모두 공인 주소일 때만 붙고, 풀어 본 그 주소로 붙는다. 공급자의 client secret은 `FVOCI_SECRET_KEY`(아래 "그 밖의 환경 변수")로 봉인해 저장한다.

| 키 | 환경 변수 | 타입 | 기본값 | 뜻과 범위 |
|---|---|---|---|---|
| `oidc_allow_private_addresses` | `FVOCI_OIDC_ALLOW_PRIVATE_ADDRESSES` | 참·거짓 | `false` | 참이면 공인 주소가 아닌 곳(루프백, 사설망, 링크 로컬 등)의 공급자에도 붙는다. 같은 망 안의 공급자를 쓰는 직접 설치를 위한 것이다. 거짓이면 그런 주소로 풀리는 공급자는 저장도 로그인도 거절된다. `https`가 아닌 주소는 이것과 관계없이 거절된다 |
| `oidc_extra_ca_file` | `FVOCI_OIDC_EXTRA_CA_FILE` | 문자열 | `""` | OIDC 클라이언트가 시스템 루트에 더해 신뢰할 인증서의 PEM 파일 경로. 빈 값은 추가 없음. 읽을 수 없거나 유효한 인증서가 없으면 시작을 거절한다 |
| `oidc_former_provider_days` | `FVOCI_OIDC_FORMER_PROVIDER_DAYS` | 정수(0 이상 1000000 이하) | `30` | 조직이 공급자를 다른 issuer로 옮긴 뒤 옛 공급자를 '연결용'으로 남겨 두는 날. 그동안 옛 공급자로는 로그인되지 않고, 새 공급자로 처음 들어온 사람이 옛 공급자에 한 번 로그인해 자기 계정을 이어 받는 데만 쓰인다. 조직 관리자가 일찍 끝낼 수 있고, 지나면 지워진다. 0이면 남기지 않는다 |

조직 관리자는 조직 화면의 통합 로그인(SSO) 절에서 공급자와 자동 가입을 설정하고 콜백 주소를 복사한다. 강제는 지금 저장된 그대로의 공급자로 로그인한 세션에서만 켠다. issuer, client ID, client secret, 로그인 허용 가운데 하나라도 바꾸면 그 전에 만든 세션은 증명이 되지 못하므로 다시 로그인해야 하고, 바꾸는 저장과 강제를 한 번에 하지 못한다(저장된 secret을 그대로 다시 보내는 것은 바꾸는 것이 아니다). 강제 중에는 공급자를 끄거나 지우지 못한다. 강제 중에 issuer, client ID, client secret을 바꿔 저장하면 바로 바뀌지 않고 대기 설정이 되며, 그동안 모두 지금 설정으로 로그인한다. 관리자가 화면의 ‘새 설정으로 로그인해 보기’로 대기 설정의 로그인을 자기 계정으로 끝까지 마치면 그때 대기 설정이 지금 설정이 되고 그 세션이 새 설정의 증명이 된다. 다른 계정으로 끝나거나 그사이 관리자가 아니게 되면 아무것도 바뀌지 않고, 계정을 만들지도 않는다. 다른 issuer로 옮기는 대기 설정이면 새 공급자의 관리자 신원이 아직 어느 계정에도 연결돼 있지 않은 것이 보통인데, 그 신원은 로그인해 보기를 시작한 세션이 지금 공급자(지금 revision)로 만든 것이고, 브라우저가 그 세션을 그대로 갖고 돌아왔으며, 돌아온 때가 그 세션을 만든 지 5분 안일 때에만 그 관리자 자신의 계정에 연결되며, 연결과 적용은 한 트랜잭션이고 감사 기록에 남는다. 세션만 가진 사람은 지금 공급자의 로그인을 다시 통과하지 못하므로 아무것도 연결하지 못한다. 세션이 오래됐으면 화면이 ‘지금 공급자로 다시 로그인’ 단추를 먼저 내놓고, 로그인하면 같은 화면으로 돌아온다. 이미 관리자 계정에 연결된 신원이면 세션의 나이와 관계없이 적용되고, 같은 issuer의 대기 설정은 신원을 연결하지 않는다. 실패하면 아무것도 바뀌지 않는다. 대기 설정은 버릴 수 있고 secret은 돌려주지 않는다. 강제하지 않는 동안에는 바로 바뀌며, 로그인에 쓰이는 값이 바뀌면 대기 설정은 버려진다. 강제를 끈 뒤에 남은 대기 설정은 로그인해 보기로 적용하거나 버릴 수 있다. 대기 저장, 적용, 버림은 조직의 감사 기록에 남는다. 공급자 장애로 로그인할 수 없으면 로컬 관리 소켓의 POST /api/v1/admin/orgs/{orgId}/sso/release로 강제를 해제한다. 공급자 설정과 삭제, 강제 전환은 조직의 감사 기록에 남으며 관리 소켓의 해제는 계정 없이 ‘서버 운영자’로 남는다. 서버 관리자 변경이 인스턴스 자체 조직의 역할을 바꾸면 그 조직에만 같은 행위자로 남는다. 관리 소켓으로 비밀번호를 정하면(그리고 비밀번호 재설정 링크를 만들면) 그 사람이 구성원인 조직마다 한 줄씩 ‘서버 운영자’가 이 구성원에게 한 일로 남고, 비밀번호나 링크는 남기지 않는다. 전체 파일 정리처럼 전역인 관리 소켓 명령은 조직의 기록에 넣지 않으며, 관리 소켓 명령은 모두 비밀 값 없이 명령·대상 사용자 ID(해당할 때)·결과·운영자 표시를 서버의 구조화된 로그에 남긴다.

issuer가 바뀌면(바로 바꾸든, 대기 설정을 적용하든) 옛 공급자는 `oidc_former_provider_days` 동안 ‘연결용’으로 남는다. 옛 공급자로는 로그인되지 않는다: 그 issuer로 만든 세션은 옮기는 순간 끝나고, 옛 공급자의 로그인은 세션을 만들지 않는다. 그동안 새 공급자로 로그인했는데 그 신원이 어느 계정에도 연결돼 있지 않은 사람은 계정이 바로 만들어지지 않고, 로그인 화면에서 ‘이미 계정이 있음(예전 로그인으로 잇기)’과 ‘새로 시작’ 가운데 고른다. 서버는 그 로그인을 그 브라우저의 쿠키로만 찾을 수 있게 10분 동안 잡아 두고(쿠키의 비밀 값은 해시로만 저장), 한 번만 쓴다. 잇기는 옛 공급자로 한 번 로그인하는 것이고, 옛 공급자가 확인해 준 신원이 이 조직에 자리가 있는 계정(구성원, 또는 쓰이는 워크스페이스의 손님)에 연결돼 있으면 새 신원을 그 계정에 연결하고 새 공급자로 만든 세션으로 들어온다. 두 신원을 모두 로그인으로 증명하므로 이메일은 보지 않는다. 잡아 둔 것이 없거나 끝났거나 다른 브라우저의 것이거나, 연결용 기간이 끝났거나, 옛 신원의 계정이 없거나 이 조직에 자리가 없거나, 새 신원이 그사이 다른 계정에 연결됐으면 아무것도 바뀌지 않고 모두 같은 답(`oidc_carry_over_refused`)을 받는다. 새로 시작은 첫 로그인의 규칙 그대로다(자동 가입이 꺼져 있으면 초대가 있어야 한다). 조직 관리자는 SSO 절에서 연결용 기간이 끝나는 때를 보고 일찍 끝낼 수 있으며, 기간이 지나면 서버가 지운다. 연결용으로 남김, 일찍 끝냄, 기간이 끝남(행위자 ‘서버’), 관리자가 연결한 신원, 구성원이나 손님이 이은 신원은 issuer와 함께 조직의 감사 기록에 남는다. 연결하거나 이은 신원의 기록에는 그 신원이 누구인지도 남는다: 새 공급자가 준 이메일(확인하지 않은 값), 없으면 subject. 조직의 기록은 조직 관리자만 읽으며, 계정을 완전히 지우면 기록은 남되 그 사람의 신원(이메일·subject) 칸은 지워진다. 다시 옮기면 그 전 공급자가 연결용이 되고, 먼저 남아 있던 것은 끝난다.

공급자로 만든 세션은 그 공급자의 조직과 issuer, 그리고 공급자가 준 subject를 적어 둔다. 공급자를 지우거나 다른 issuer로 바꾸면 그 조직에서 그 issuer로 만든 세션이 모두 끝나고, 계정에서 신원을 끊으면 그 신원(issuer와 subject)으로 만든 그 사람의 세션이 끝난다(끊는 요청을 보낸 세션도 그렇게 만든 것이면 함께). 같은 issuer의 다른 신원으로 만든 세션은 남는다. client ID만 바꾸면 사람의 신원이 바뀌지 않으므로 세션을 끝내지 않는다. 끝난 세션의 WebSocket 연결은 곧바로 닫히고 카드 본문의 방에서도 나간다. 마이그레이션 0028은 공급자가 남은 옛 세션에 issuer를 채우고, 공급자가 없어진 옛 OIDC 세션은 끝낸다. 0029 전에 만든 세션은 subject를 모르므로 그 issuer의 어느 신원을 끊어도 끝난다.

## 키: 메일의 반송과 수신 거부

메일이 떠난 뒤 공급자가 알리는 반송(bounce)과 수신 거부 신고(complaint)를 받아, 메일을 보내지 않을 주소의 목록(억제 목록)에 둔다. 보낼함을 비우는 서버는 메일을 보내는 길에 넘기기 바로 전(재설정 토큰이나 자식 손님 링크를 만든 뒤)에 받는 사람을 목록에서 찾고, 목록에 있으면 그 메일은 `suppressed`로 끝나고 다시 시도하지 않는다. 초대 메일의 자식 링크는 거둔다. 다른 받는 사람의 메일은 막지 않는다. 목록을 지나치는 메일 종류는 없다(재설정, 가입 확인, 주소 변경, 초대, 마감 알림 모두): 반송된 주소에는 어차피 닿지 않고, 신고한 사람에게 계속 보내면 보내는 쪽의 평판이 떨어진다. 목록을 읽지 못하거나(데이터베이스 장애) 5초 안에(연결을 얻는 데까지 쳐서) 답을 받지 못하면 그 메일은 보낸다: 찾는 동안 보낼 자리 하나를 쥐고 있어서다. 그런 메일은 경고 로그 한 줄과 `fvoci_mail_suppression_unread_total{cause}`(`error`·`timeout`)에 센다. 보내지 않은 메일은 정보 로그(종류, 시도, 이유만)와 `fvoci_mail_suppressed_total{reason}`(`hard_bounce`·`complaint`·`manual`·`soft_bounce_threshold`)과 `fvoci_mail_outcomes_total{outcome="suppressed"}`에 센다. 그 메일도 보낼 차례(`mail_per_second`) 하나는 쓴다.

주소는 목록에 `FVOCI_SECRET_KEY`에서 이끈 키로 만든 HMAC-SHA256 다이제스트(앞뒤 공백을 빼고 소문자로 바꾼 주소의 것)로만 남는다. 데이터베이스를 읽어도 주소는 나오지 않고, 운영자 화면과 감사 기록도 다이제스트(`hmac-sha256:<hex>`)만 보인다. 그래서 `FVOCI_SECRET_KEY`가 없으면 목록도 없다: 아래의 토픽이나 비밀이 있는데 키가 없으면 시작하지 않고, 운영자의 찾기·추가는 409(`secret_key_required`)다. 키를 바꾸면 목록의 다이제스트가 어떤 주소와도 맞지 않게 되어 목록이 사실상 비고, 남은 행은 운영자가 해제하거나 그대로 둔다.

영구 반송(SES의 `Permanent`, 중계의 `hard_bounce`)과 신고는 바로 목록에 둔다. SES의 `not-spam` 신고는 신고가 아니므로 무시한다. 일시 반송(SES의 `Transient`·`Undetermined`, 중계의 `soft_bounce`)은 주소마다 세어, 첫 반송부터 `mail_soft_bounce_window_days` 안에 `mail_soft_bounce_threshold`번이 되면 목록에 둔다(`soft_bounce_threshold`). 창이 지나면 처음부터 다시 센다. 같은 사건은 공급자의 식별자로 한 번만 받는다(SES는 반송·신고의 `feedbackId`, 없으면 SNS의 `MessageId`. 중계는 `provider`와 `id`): 다시 와도 204이고 아무것도 바꾸지 않는다. 받은 사건의 식별자는 30일, 일시 반송의 수는 창이 끝날 때까지 두고, 세션을 정리하는 작업(시작할 때와 한 시간마다)이 지운다. 운영자는 `/admin`의 메일 억제 탭에서 목록을 넘겨 보고, 주소를 찾고, 손으로 목록에 두거나(`manual`) 해제한다. 찾기·추가·해제에는 비밀번호 재확인과 사유가 있어야 하고 `operator_audit_log`에 다이제스트와 함께 남는다(`GET`·`POST /api/v1/operator/mail-suppressions`, `…/lookup`, `…/{suppressionId}/lift`).

사건을 받는 곳은 둘이다. 세션이나 쿠키 없이 서명으로 확인하므로 요청 위조 검사에서 빠진다. 본문은 256 KiB까지다. 받지 않는 것(서명이 없거나 틀림, 오래됨, 설정하지 않은 토픽, 꼴이 틀림, 받는 곳을 설정하지 않음)은 이유를 말하지 않는 같은 403이다. 한 주소(IPv6는 /64)는 1분에 요청 600개, 그 가운데 거절 20개까지이고 넘으면 그 1분이 끝날 때까지 429(`Retry-After`)다. SNS로 온 것 가운데 설정한 토픽을 말하지 않는 것(`TopicArn`을 읽을 수 없는 것도. 토픽을 먼저 읽는다)과, 중계로 온 것 가운데 비밀로 서명되지 않은 것(서명·타임스탬프가 없거나 틀리거나 5분을 넘은 것)은 403이되 그 주소의 수에 넣지 않는다: SNS는 모든 AWS 계정의 토픽을 같은 주소들에서 보내고, Cloudflare Worker처럼 나가는 주소를 남과 함께 쓰는 중계도 있어서, 남이 그 주소로 보낸 것이 이 서버의 사건까지 막으면 안 되기 때문이다. 수에 드는 것은 이 서버의 것이라고 말하는 것(설정한 토픽을 말하는 메시지는 나머지의 꼴이 틀려도, 비밀로 서명된 사건)뿐이고, 거절은 그 요청을 받아들인 1분에 센다(인증서를 받느라 1분을 넘긴 거절이 다음 1분을 닫지 않는다). 서명이 맞아도 SES의 알림이 아니거나(JSON이 아님, 종류가 없음) 반송·신고라면서 그 꼴이 아니면(받는 사람이 없거나 너무 많음) 403이고 수에 든다. 반송·신고가 아닌 알림(배달 따위)과 `not-spam` 신고는 받고 무시한다(204). SNS가 지금 서명 인증서를 내주지 못한 메시지(답이 없음, 시간 초과, 5xx·408·429), SNS가 구독 확인을 받지 않은 확인 요청, 확인했지만 받지 못한 사건(데이터베이스 장애)은 503이라 보낸 쪽이 다시 보낸다. SNS가 그런 인증서가 없다고 답한 URL(그 밖의 상태, PEM의 X.509 인증서가 아님, 16 KiB를 넘음)의 메시지는 서명을 확인하지 못한 것이니 403이고, 그 URL은 5분 동안 다시 묻지 않는다. 그래서 SNS의 호스트가 제 진짜 인증서에 지나가는 4xx(403 따위)로 한 번 답하면 한 통이 아니라 5분 동안 그 URL을 말하는 진짜 메시지가 모두 403이다: `fvoci_mail_events_total{endpoint="sns",result="refused"}`가 갑자기 늘면 로그의 `a fetch from SNS failed: its status`에서 상태를 보고, 그동안 SES가 보고한 반송·신고가 빠졌을 수 있음을 안다. 로그에는 주소를 남기지 않는다. `fvoci_mail_events_total{endpoint,result}`(`endpoint`: `sns`·`signed`, `result`: `taken`·`duplicate`·`ignored`·`refused`·`limited`·`failed`)가 요청을 센다.

- `POST /api/v1/mail-events/sns`: Amazon SES의 알림을 Amazon SNS로 받는다. SES의 확인된 신원(또는 구성 세트의 이벤트 대상)이 반송과 신고를 SNS 토픽에 게시하게 하고, 그 토픽을 HTTPS로 이 주소에 구독한다. `mail_events_sns_topic_arns`의 토픽만 받는다. SNS의 서명을 확인한다(`SignatureVersion` 1은 SHA1withRSA, 2는 SHA256withRSA). 서명 인증서는 URL의 스킴·호스트·경로를 먼저 확인해 그 토픽 리전의 SNS 호스트(`https://sns.<리전>.amazonaws.com/SimpleNotificationService-<이름>.pem`, 중국 리전은 `amazonaws.com.cn`)에서만 받는다. 공개 주소로만(사설·루프백 주소를 거절하는 리졸버로, 호스트가 IP 주소인 URL은 연결하기 전에 거절), 프록시와 리다이렉트 없이, 16 KiB까지 받고, URL마다 16개까지 기억한다. 머리글 `x-amz-sns-message-type`은 SNS가 늘 보내므로, 없거나 메시지의 `Type`과 다르면 받지 않는다. `Timestamp`가 하루보다 오래되었거나 5분보다 앞서면 받지 않는다. 설정한 토픽의 `SubscriptionConfirmation`은 `SubscribeURL`이 그 토픽 호스트의 `/?Action=ConfirmSubscription&TopicArn=<토픽>&Token=<토큰>`일 때만 그 주소를 열어 구독을 확인한다. `UnsubscribeConfirmation`은 경고 로그만 남긴다. SES의 메일 시뮬레이터(`bounce@simulator.amazonses.com`, `complaint@simulator.amazonses.com`)로 보내 끝까지 시험할 수 있다(`crates/server/tests/api/mail_smoke.rs`의 `mail_smoke_ses_events…`, `FVOCI_MAIL_SMOKE_SES_EVENTS_PORT`).
- `POST /api/v1/mail-events/signed`: 이 서버가 서명을 직접 확인할 수 없는 공급자(OCI Email Delivery, Cloudflare Email Service)나 그 밖의 길의 사건을, 운영자가 둔 중계가 `mail_events_secret`으로 서명해 보낸다. 본문은 JSON `{"id": "<공급자의 사건 식별자>", "provider": "oci" | "cloudflare" | "relay", "type": "hard_bounce" | "soft_bounce" | "complaint", "recipients": ["<주소>"]}`이다(받는 사람 1–100, `id`는 제어 문자 없는 1–200자, 다른 멤버가 있으면 받지 않는다). 머리글 `Fvoci-Mail-Event-Timestamp`는 유닉스 시각(초), `Fvoci-Mail-Event-Signature`는 `sha256=`과, `<타임스탬프>.<본문>`을 비밀로 만든 HMAC-SHA256의 소문자 16진수다. 타임스탬프가 서버의 시계와 5분 넘게 다르면 받지 않고, 서명은 일정 시간에 비교한다. 중계는 204면 끝내고, 429(`Retry-After`만큼 기다려)와 503이면 같은 사건을 다시 보내며(같은 `id`는 한 번만 받는다), 403이면 다시 보내도 같으니 버리고 로그를 남긴다.
  - OCI Email Delivery는 반송과 신고를 서명된 웹훅으로 보내지 않고 OCI Logging의 `emaildelivery.emaildomain.outboundrelayed` 로그로 남긴다. 이 로그는 이메일 도메인마다 켜야 생긴다: 콘솔에서 이메일 도메인의 상세 페이지 → Logs → Outbound Relayed를 Enable log로 켜고, 켜기 전의 사건은 남지 않는다(`data.action`이 `bounce`·`complaint`, 반송의 `data.errorType`이 `hard`·`soft`, 받는 사람은 `data.recipient`). Connector Hub로 그 로그를 OCI Functions의 함수(또는 Notifications 토픽의 Function 구독)에 넘기고, 함수가 기록마다 `provider: "oci"`, 로그 기록의 `id`(없으면 `data.messageId`와 `data.action`을 이은 것)를 `id`로, `errorType`이 `hard`면 `hard_bounce`, `soft`면 `soft_bounce`, 신고면 `complaint`로 바꿔 서명해 보낸다. 그 밖의 `action`(`relay`, `unsubscribe`)은 보내지 않는다.
  - Cloudflare Email Service는 보내기 사건을 Event Subscriptions로 Cloudflare Queue에만 게시한다(서명된 웹훅은 없다). 구독에서 Email Sending의 `message.bounced`와 `message.complained`를 고르면 큐에 오는 본문의 `type`은 `cf.email.sending.message.bounced`(영구 반송, 또는 다시 보내기를 다 쓴 일시 반송)와 `cf.email.sending.message.complained`다. 그 큐를 읽는 Worker가 `cf.email.sending.message.bounced`(`payload.bounce.type`이 `hard`면 `hard_bounce`, 아니면 `soft_bounce`)와 `cf.email.sending.message.complained`(`complaint`)를 `provider: "cloudflare"`, `id: payload.eventId`, `recipients: [payload.recipient]`로 바꿔 서명해 보낸다. Cloudflare도 자기 억제 목록을 따로 두고, 보내기 API가 2xx로 받고 `permanent_bounces`에 둔 받는 사람은 이미 메일의 영구 실패다(위 "키: 메일 보내기").

앞단의 CDN·WAF는 두 경로의 `POST`를 캐시하지 않고, 머리글(`x-amz-sns-*`, `Fvoci-Mail-Event-*`)과 본문을 바꾸지 않고 넘겨야 한다(`docs/fvoci-cdn.md`). `docker/compose.yaml`은 이 표의 환경 변수를 넘기고, 비밀(`FVOCI_MAIL_EVENTS_SECRET`)은 `.env`에서 Docker secret으로 받는다.

| 키 | 환경 변수 | 타입 | 기본값 | 뜻과 범위 |
|---|---|---|---|---|
| `mail_events_sns_topic_arns` | `FVOCI_MAIL_EVENTS_SNS_TOPIC_ARNS` | 문자열 목록(환경 변수는 쉼표로 가른다) | `[]` | SES가 반송과 신고를 게시하는 SNS 토픽의 ARN(`arn:aws:sns:<리전>:<12자리 계정>:<이름>`, 파티션은 `aws`·`aws-cn`·`aws-us-gov`). 비우면 SNS의 메시지를 받지 않는다. ARN이 아니면 키를 말하며 시작하지 않는다. 있으면 `FVOCI_SECRET_KEY`가 있어야 한다 |
| `mail_events_secret` | `FVOCI_MAIL_EVENTS_SECRET` | 문자열 | `""` | 중계가 사건을 서명하는 비밀(공백 없는 ASCII 32자 이상, `openssl rand -hex 32`). 비우면 서명된 사건을 받지 않는다. 짧거나 글자가 틀리면 값과 길이를 말하지 않는 오류로 시작하지 않는다. 문자열이 아닌 값도 값을 되풀이하지 않고 시작하지 않는다. 로그, 오류, `Debug`에 나오지 않는다. 있으면 `FVOCI_SECRET_KEY`가 있어야 한다. Docker에서는 `FVOCI_MAIL_EVENTS_SECRET_FILE`(secret)로 준다 |
| `mail_soft_bounce_threshold` | `FVOCI_MAIL_SOFT_BOUNCE_THRESHOLD` | 정수 | `3` | 창 안의 일시 반송이 몇 번이면 주소를 목록에 두는가. `0`이면 일시 반송으로는 두지 않는다(세기만 한다) |
| `mail_soft_bounce_window_days` | `FVOCI_MAIL_SOFT_BOUNCE_WINDOW_DAYS` | 정수(1–90) | `7` | 일시 반송을 세는 창의 길이(일). 첫 반송부터 잰다. 범위 밖이면 시작하지 않는다 |

## 키: AI 도우미

카드와 위키 페이지의 AI 도우미(요약, 다듬기, 할 일 목록)는 Anthropic Messages API를 쓴다. 조직이 켜기 전에는 아무것도 보내지 않는다: 조직 관리자가 조직 화면의 AI 절(`PUT /api/v1/org/{orgId}/ai`)에서 켜고, 조직의 API 키를 저장하거나(BYOK, `FVOCI_SECRET_KEY`로 AES-256-GCM 봉인, 없으면 409 `secret-key-required`) 운영자의 키(`anthropic_api_key`)를 쓴다. 조직의 키가 있으면 그것이 먼저다. 둘 다 없으면 503(`ai_not_configured`), 꺼져 있으면 403(`ai_disabled`)이다. 개인 공간에는 조직 관리자가 없으므로 도우미가 없다. 보내는 것은 그 사람이 읽을 수 있는 카드·페이지의 제목과 본문의 평문(6만 자까지)과 그 사람이 적은 요청뿐이고, 개인 일기(그 보드, 항목)는 어떤 식별자로 물어도 404이며 아무것도 보내지 않는다. 답은 제안일 뿐 블록을 바꾸지 않는다. 요청은 리다이렉트를 따르지 않고 프록시 환경 변수를 쓰지 않는다. 답 전체는 10분, 답 사이의 침묵은 1분, 연결은 10초, 키 시험은 15초까지다. 답은 server-sent events로 흐르고, 모델이 생각하는 동안에도 끊기지 않는다(공급자의 ping도 넘긴다). 앞단 프록시는 네 가지를 따로 맞춘다. (a) 응답 머리글을 기다리는 시간: 서버는 공급자가 답을 시작한 뒤에야 `200`과 머리글을 보내므로, 공급자에게 요청을 보낸 때부터 침묵의 한도 1분(코드의 `IDLE_TIMEOUT`, 연결 10초도 그 안이다)까지 기다릴 수 있고 `: ping`도 머리글 뒤에야 시작한다. 그래서 업스트림의 응답 머리글을 1분보다 넉넉히, 70초보다 오래 기다리게 둔다. (b) 흐르는 동안 읽기의 유휴 시간 제한: 머리글 뒤로는 조각이 없으면 15초마다 `: ping` 주석이 가므로 15초보다 길면 된다. nginx의 `proxy_read_timeout`은 (a)와 (b)를 함께 정하므로 (a)에 맞춰 `90s`처럼 둔다. (c) 응답의 버퍼링을 끈다: nginx는 `proxy_buffering off`(서버도 `X-Accel-Buffering: no`를 보낸다), 다른 프록시도 이 응답을 모아 두지 않게 한다. 모아 두면 조각과 `: ping`이 끝에 한꺼번에 가고, 그동안 그 뒤의 프록시나 브라우저가 연결을 끊을 수 있다. (d) 연결 전체의 상한: 답 전체는 10분까지이므로, 프록시가 요청 하나에 전체 시간 제한을 건다면 10분보다 길게 둔다. 짧으면 긴 답이 서버의 `error` 이벤트 없이 끊긴다. 키는 응답·로그·오류·`Debug`에 나오지 않는다(조직의 키는 끝 네 글자의 표시 `…abcd`만 답한다).

| 키 | 환경 변수 | 형 | 기본값 | 뜻 |
|---|---|---|---|---|
| `ai_provider` | `FVOCI_AI_PROVIDER` | 문자열 | `"anthropic"` | 운영자의 기본 AI 제공자 형식(`"anthropic"` 또는 `"openai_compatible"`). 자체 키를 저장하지 않은 조직이 이 기본값을 쓴다 |
| `ai_api_url` | `FVOCI_AI_API_URL` | 문자열 | `""` | `ai_provider`가 `"openai_compatible"`일 때 쓰는 기본 주소(`https://` 또는 `http://`, 경로 포함 가능, 자격·질의·조각 없이). 사설 주소(자체 호스팅 vLLM·llama-server 등)를 허용하되 `opencode.ai` 호스트는 거부한다 |
| `ai_api_key` | `FVOCI_AI_API_KEY` | 문자열 | `""` | `ai_provider`가 `"openai_compatible"`일 때 운영자의 API 키. 비우면 조직의 키만 쓴다. 공백 없는 ASCII 512자까지 |
| `ai_default_model` | `FVOCI_AI_DEFAULT_MODEL` | 문자열 | `""` | `ai_provider`가 `"openai_compatible"`일 때 기본 모델 ID |
| `opencode_api_url` | `FVOCI_OPENCODE_API_URL` | 문자열 | `"https://opencode.ai"` | `OpenCode` API의 호스트 주소(`https://호스트[:포트]`, 경로·질의·자격 없이; `http`는 루프백 IP만 허용). 인스턴스 조직과 서면 승인을 받은 조직의 `opencode` 제공자에서만 쓴다 |
| `anthropic_api_key` | `FVOCI_ANTHROPIC_API_KEY` | 문자열 | `""` | 운영자의 Anthropic API 키. 키를 저장하지 않은 조직이 켜면 이것을 쓴다. 비우면 조직의 키만 쓴다. 공백 없는 ASCII 512자까지. Docker에서는 `FVOCI_ANTHROPIC_API_KEY_FILE`(secret)로 준다 |
| `anthropic_api_url` | `FVOCI_ANTHROPIC_API_URL` | 문자열 | `"https://api.anthropic.com"` | API의 주소(`https://호스트[:포트]`, 경로·질의·자격 없이). `http`는 루프백 IP로 쓴 주소(`127.0.0.1`, `[::1]`)만 받는다 |
| `anthropic_default_model` | `FVOCI_ANTHROPIC_DEFAULT_MODEL` | 문자열 | `""` | 조직이 모델을 고르지 않았을 때 쓰는 모델. 비우면 `claude-opus-5-5` |
| `ai_requests_per_user_hour` | `FVOCI_AI_REQUESTS_PER_USER_HOUR` | 정수 | `30` | 한 사람이 한 시간에 할 수 있는 도우미 요청(키 시험 포함, 모든 조직을 합쳐). 넘으면 429와 `Retry-After`. `0`이면 한도가 없다 |
| `ai_requests_per_org_hour` | `FVOCI_AI_REQUESTS_PER_ORG_HOUR` | 정수 | `200` | 한 조직의 구성원이 함께 한 시간에 할 수 있는 도우미 요청. `0`이면 한도가 없다 |

## 키: 여행 지도·지리 프록시 (Google Maps Platform)

여행(`Trip`) 컨테이너의 장소 검색(Places API New), 경로 계산(Routes API), 정적 지도(Maps Static API)는 브라우저의 엄격한 CSP(`script-src 'self'`, `connect-src 'self'`, `img-src 'self' blob:`)를 유지한 채 서버가 대행(프록시)한다. 조직 관리자가 `PUT /api/v1/org/{orgId}/geo-settings`로 조직 키(BYOK, `FVOCI_SECRET_KEY` AES-256-GCM 봉인)를 저장하거나 운영자 키(`google_maps_api_key`)를 쓰며, 조직 키가 있으면 운영자 키보다 우선한다. 개인 공간(`OrgKind::Personal`)의 여행은 기본으로 외부 전송이 꺼져 있고(`allow_external_geo = false`), 본인이 명시적으로 켤 때만 프록시를 부른다. 경로 계산은 키가 없거나 외부 전송이 꺼져 있어도 순수 Rust Haversine 추정으로 자동 폴백한다.

| 키 | 환경 변수 | 형 | 기본값 | 뜻 |
|---|---|---|---|---|
| `google_maps_api_key` | `FVOCI_GOOGLE_MAPS_API_KEY` | 문자열 | `""` | 운영자의 Google Maps Platform API 키. 조직 BYOK 키가 없을 때 사용한다. 비우면 조직 키만 사용한다. 공백 없는 ASCII 512자까지이며 로그·오류·`Debug`에 남기지 않는다 |
| `google_places_api_url` | `FVOCI_GOOGLE_PLACES_API_URL` | 문자열 | `"https://places.googleapis.com"` | Google Places API (New) 기준 주소(`https://호스트[:포트]`, `http`는 루프백 IP만 허용) |
| `google_routes_api_url` | `FVOCI_GOOGLE_ROUTES_API_URL` | 문자열 | `"https://routes.googleapis.com"` | Google Routes API 기준 주소(`https://호스트[:포트]`, `http`는 루프백 IP만 허용) |
| `google_static_maps_api_url` | `FVOCI_GOOGLE_STATIC_MAPS_API_URL` | 문자열 | `"https://maps.googleapis.com"` | Google Maps Static API 기준 주소(`https://호스트[:포트]`, `http`는 루프백 IP만 허용) |
| `geo_requests_per_user_hour` | `FVOCI_GEO_REQUESTS_PER_USER_HOUR` | 정수 | `60` | 운영자 키 사용 시 한 사람이 한 시간에 할 수 있는 지리 프록시 요청 수. 넘으면 429와 `Retry-After`. `0`이면 한도가 없다 |
| `geo_requests_per_org_hour` | `FVOCI_GEO_REQUESTS_PER_ORG_HOUR` | 정수 | `300` | 운영자 키 사용 시 한 조직이 함께 한 시간에 할 수 있는 지리 프록시 요청 수. `0`이면 한도가 없다 |

## 키: 회계 데이터 서비스 (운영자 전용 비밀 모듈)

회계 데이터 모듈은 서버 운영자가 조직마다 켜는 비밀 모듈이다(`PUT /api/v1/operator/orgs/{orgId}/secret-modules`, 단계 인증과 사유, `operator_audit_log`). 요금제의 기능이 아니며 어느 등급도 켜지 않는다. 꺼진 조직에는 `/api/v1/w/{workspaceId}/accounting-data/*`가 없는 경로와 같은 404이고, 작업 공간·조직 목록에도 아무 표시가 없다. 데이터는 이 서버가 아니라 운영자가 따로 돌리는 읽기 전용 서비스에 있고, 서버는 그 서비스의 일반 HTTP 클라이언트일 뿐이다: 데이터셋·변수·표의 규칙은 이 저장소에 없다. 서버는 요청의 추출 명세만 보내고(작업 공간·보드·위키·개인 공간·일기의 내용, 사용자·조직의 식별자는 보내지 않는다), 리다이렉트를 따르지 않으며 프록시 환경 변수를 쓰지 않고, 연결 시마다 DNS 해석 결과를 검사해 링크 로컬·IMDS·미지정·멀티캐스트·브로드캐스트 주소를 막는다. 동시 요청은 전역·조직·사용자별 상한으로 제한하고(초과 시 429 `Retry-After`), 시간 제한은 상태·사전·계보 5초, 미리 보기 15초, 내보내기 30초이며 JSON 응답은 최대 4 MiB, 내보내기는 50 MiB까지다. 서비스가 답하지 않거나 이상한 답을 주면 503이며 서비스의 주소·토큰·오류 본문은 응답과 로그에 나오지 않는다.

| 키 | 환경 변수 | 형 | 기본값 | 뜻 |
|---|---|---|---|---|
| `accounting_data_url` | `FVOCI_ACCOUNTING_DATA_URL` | 문자열 | `""` | 회계 데이터 서비스의 주소(`https://호스트[:포트]`, 로컬 루프백 `127.0.0.1`·`[::1]`·`localhost`에 한해 `http://` 허용; 경로·질의·자격 및 링크 로컬/미지정/멀티캐스트/브로드캐스트 주소 금지). 시작할 때 한 번 읽고 검사하며 요청이 바꾸지 못한다. 비우면 모듈의 상태가 `configured: false`다 |
| `accounting_data_token` | `FVOCI_ACCOUNTING_DATA_TOKEN` | 문자열 | `""` | 서비스에 `Authorization: Bearer`로 보내는 토큰. 주소와 함께만 쓴다(한쪽만 있으면 시작 오류). 공백 없는 출력 가능 ASCII 32–4096자(서비스가 요구하는 길이)이며 로그·오류·`Debug`에 남기지 않는다 |

## 키: 조직의 요금제

| 키 | 환경 변수 | 타입 | 기본값 | 뜻과 범위 |
|---|---|---|---|---|
| `entitlements` | `FVOCI_ENTITLEMENTS` | 문자열 | `"off"` | 조직을 요금제(`org_entitlements`의 등급과 재정의)로 묶는가. `off`면 어느 조직도 요금제로 거절하지 않는다: 모든 수가 무제한이고 모든 `can_*`이 참이며 이 표 밖의 서버 한도(`max_file_bytes`, `max_org_storage_bytes` 등)만 건다. `on`이면 조직마다 제 요금제가 서버 한도 안에서 건다. 그 밖의 값은 시작 오류다 |
| `edu_domains_allow` | `FVOCI_EDU_DOMAINS_ALLOW` | 문자열 목록 | `[]` | EDU 셀프 인증에서 학술 도메인으로 추가 허용할 DNS 접미사 목록(환경 변수에서는 쉼표 구분). 서버 시작 시 IDNA ASCII·소문자·끝점 제거 후 온전한 DNS 레이블 단위로만 일치한다. 올바르지 않은 도메인 이름은 시작 오류다 |
| `edu_domains_deny` | `FVOCI_EDU_DOMAINS_DENY` | 문자열 목록 | `[]` | 기본 학술 도메인 규칙이나 `edu_domains_allow`에 맞더라도 EDU 셀프 인증에서 거절할 DNS 접미사 목록(환경 변수에서는 쉼표 구분). 온전한 레이블 단위로 일치하며 항상 허용보다 우선한다 |
| `edu_orgs_per_user` | `FVOCI_EDU_ORGS_PER_USER` | 정수(1–100) | `2` | 인증된 사용자 한 명 또는 학술 이메일 주소 하나가 동시에 유지할 수 있는 활성 EDU 조직의 최대 수. 0이거나 100 초과면 시작 오류다 |
| `form_badge_url` | `FVOCI_FORM_BADGE_URL` | 문자열 | `"https://fvoci.com"` | 공개 입력 양식(`/forms/{token}`) 하단의 "Powered by fvoci" 링크 대상. 사용자 정보(`@`)·질의 문자열(`?`)·조각(`#`)·공백이 없는 `https://` URL이어야 하며, 어긋나면 시작 오류다 |

요금제는 데이터다. 6개 등급(`free`, `edu`, `edu_pro`, `team`, `team_pro`, `enterprise`)의 정액(flat) 값과 좌석당(per-seat) 증분·손익분기 좌석 수는 `entitlement_tiers`에 있고(기준 SQL이 채운다), 조직마다 `org_entitlements`의 행 하나가 등급·과금 방식(`billing_mode`: `flat` | `per_seat`)·계약 좌석 수(`licensed_seats`)·재정의를 든다. 조직이 쓸 수 있는 것은 서버 한도와 요금제 가운데 작은 쪽이다. 등급이 서버 한도를 넘어 올리지는 않는다.

`per_seat(N)`은 `edu_pro`(1–6석, 7석 이상 정액 자동 전환)·`team`(1–4석, 5석 이상 정액 자동 전환)·`team_pro`(1–5석, 6석 이상 정액 자동 전환)에만 적용되며, 좌석 수에 따라 멤버(`N`)·저장 용량(`min(N × 좌석당, 정액)`)·월간 메일/양식(`min(N × 좌석당, 정액)`)만 비례 조정된다. 등급의 모든 기능 플래그(`can_*`)는 1석 유료 조직에서도 축소되지 않는다.

| 기능 | FREE | EDU | EDU_PRO (정액 / 좌석당) | TEAM (정액 / 좌석당) | TEAM_PRO (정액 / 좌석당) | ENTERPRISE |
|---|---|---|---|---|---|---|
| 멤버(`max_members`) | 3 | 5 | 무제한 / `N`(1–6) | 무제한 / `N`(1–4) | 무제한 / `N`(1–5) | 무제한 |
| 저장 용량(`max_storage_bytes`) | 2 GiB | 10 GiB | 300 GiB / 40 GiB×N | 500 GiB / 50 GiB×N | 1 TiB / 120 GiB×N | 3 TiB(재정의 가능) |
| 파일 하나(`max_file_bytes`) | 50 MiB | 250 MiB | 5 GiB | 5 GiB | 5 GiB | 5 GiB |
| 양식 카드/월(`form_submissions_per_month`) | 200 | 1,000 | 10,000 / 1,500×N | 20,000 / 2,500×N | 50,000 / 6,000×N | 무제한 |
| 워크스페이스 메일/월(`workspace_mail_per_month`) | 300 | 1,000 | 10,000 / 1,500×N | 20,000 / 2,500×N | 50,000 / 6,000×N | 무제한 |
| 휴지통 보존 일수(`trash_retention_days`) | 7일 | 14일 | 180일 | 90일 | 365일 | 무기한(`NULL`) |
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

- **켜고 끄기.** `on`으로 바꿔도 지우거나 숨기는 것은 없다. 한도를 넘은 조직의 것(멤버, 파일, 토큰, 자동화 규칙, 웹훅)은 그대로 남고, 늘어나는 것만 거절한다. 휴지통과 미참조 파일도 전환 직후 소급 삭제하지 않는다: `instance.entitlements_mode`가 `off`와 `on` 사이를 오갈 때 `instance.entitlements_mode_changed_at`을 기록하고, 전환 시각부터 새로 적용되는 보존 기간(`off → on`은 각 조직·개인 공간의 해석된 `trash_retention_days`, `on → off`는 서버 설정 `trash_retention_days`)만큼 온전한 유예 기간을 보장한다(최초 관측 시 `entitlements_mode`가 `NULL`인 새 데이터베이스에는 인위적 유예를 두지 않는다). 다시 `off`로 바꾸면 거절이 그친다. 달마다 세는 수는 `off`에서 세지 않는다: `org_usage`를 건드리지 않아 그 행의 잠금이 조직의 양식과 메일을 줄 세우지 않는다. `on`으로 바꾼 달은 그때부터 센다.
- **시작하는 요금제.** 새 공유 조직은 FREE 정액에서 시작한다. 사용자의 개인 공간은 `on`에서 FREE의 저장 용량·파일 하나의 크기·휴지통 보존 일수를 따르고 `can_use_hosted_embeddings`·`can_require_sso`·`can_use_org_webhooks`·`can_manage_enterprise_policies`는 꺼지며 멤버·양식·메일 한도는 적용되지 않는다. 운영자가 `/admin`의 "요금제" 탭(`operatorSetOrgEntitlements`)에서 등급·과금 방식·계약 좌석 수·재정의를 바꾼다. 이유는 필수이고 `operator_audit_log`에 남는다. "알파 얼리 어답터"는 `edu_pro`·`team`·`team_pro`에 설정할 수 있다. 결제는 없다. ENTERPRISE의 수는 기본값이고 재정의가 올린다.
- **거절.** 요금제가 막으면 403이고 `reason`이 `plan_limit`, `capability`가 그 기능이다(멤버: 초대 생성·초대 메일 발송·초대 수락·직접 멤버 추가·OIDC 자동 가입. 파일 하나: 올리기. 저장 용량: 올리기·가져오기. 토큰: 만들기. 보드 자동화: 규칙 생성·켜기. 웹훅: 만들기·테스트. SSO: 켜기·도메인 인증. 양식 배지 숨김: 조직 설정 변경. 감사 로그 내보내기: 내보내기 요청. HWP Studio 편집: `.hwp`·`.hwpx` 편집 잠금·새 판 저장·복원, 읽기 전용 미리보기와 내려받기는 허용. HWP RAG: 논문 라이브러리의 `.hwp`·`.hwpx` 본문 색인, 이름이 아니라 내용으로 판별해 막힌 파일은 `skipReason`이 `plan_limit`인 채 건너뛰고 요금제가 바뀌거나 서버가 `entitlements = off`로 다시 시작하면 다시 색인한다. `.docx`는 모든 요금제에서 색인한다). 서버 한도에 걸린 것은 예전처럼 413이다. 가져오기도 파일 하나를 서버 한도와 요금제 가운데 작은 쪽으로 막지만, 넘으면 요금제 때문이라도 413으로 답한다: Trello·Notion·fvoci 묶음은 `archive_entry_too_large`, 위키 페이지는 `file_too_large`.
- **SSO와 멀티 IdP.** `sso_required`와 SSO 도메인 인증에는 `can_require_sso`(`TEAM_PRO`·`ENTERPRISE`)가 필요하다. 켠 뒤에 요금제가 그 기능을 잃어도 강제는 그대로 남고, 끄기만 할 수 있다(켜 둔 조직을 잠그지 않는다). `can_require_sso` 등급(`TEAM_PRO`·`ENTERPRISE`)은 `sso_required`가 켜진 상태에서도 단일 IdP의 제자리 교체(대기 공급자 시험과 `oidc_former_provider_days` 계정 이관 포함)를 SSO 강제를 끄지 않고 수행할 수 있다. `can_manage_enterprise_policies`(`ENTERPRISE`)는 향후 엔터프라이즈 전용 멀티 IdP 및 보안 정책 게이트에 예약되어 있다.
- **휴지통 보존 일수.** `entitlements = off`일 때는 서버 설정 `trash_retention_days`(기본 30일)로 휴지통(보드·블록·워크스페이스)과 미참조 파일을 정리한다. `entitlements = on`일 때는 조직마다 해석된 `trash_retention_days`를 실제 정리 작업에 적용한다: 공유 조직은 `COALESCE(org_entitlements.trash_retention_days, entitlement_tiers.trash_retention_days)`를 따르며 `ENTERPRISE`의 `NULL`은 무기한 보관으로 자동 삭제하지 않는다(운영자 재정의가 있는 경우 제외). 개인 공간은 FREE 등급의 `trash_retention_days`(7일)를 따른다. 요금제 강등이나 운영자 재정의로 조직의 해석된 보존 일수가 짧아지면 `org_entitlements.retention_lowered_at`에 그 시각을 기록해(무기한 `NULL`로 바뀌면 비운다) 이미 휴지통에 있던 항목이 즉시 소급 영구 삭제되지 않고 새 보존 일수만큼 유예 기간을 갖는다; `on ↔ off` 모드 전환에도 동일하게 `instance.entitlements_mode_changed_at` 기준 유예 기간이 적용된다. 미참조 파일 정리(`collect_unreferenced_files_due`)도 휴지통과 같은 조직별 보존 일수·유예 기간을 따르므로 편집기 실행 취소·되붙여넣기 복구 가능성이 휴지통 복원과 일치한다.
- **EDU 셀프 인증.** 계정의 이메일이 이미 인증된(`email_verified_at` 존재) FREE 공유 조직의 관리자가 학술 이메일 주소를 입력하면(`requestEduVerification`), 서버가 `StatutoryOrSecurity` 분류(월간 워크스페이스 메일 한도 면제)의 1회용 인증 링크를 보낸다. 확인(`completeEduVerification`) 시 조직이 EDU 정액으로 전환되며, EDU는 `edu_pro`·`team`·`team_pro`·`enterprise`를 덮어쓰지 않는다. 도메인은 IDNA ASCII·소문자·끝점 제거 후 온전한 DNS 레이블 단위로 `*.edu` 또는 2글자 국가 코드 아래 `*.ac.<cc>`·`*.edu.<cc>`와 `edu_domains_allow`/`edu_domains_deny`로 판정한다. 원문 학술 주소는 EDU 표에 저장하지 않고 `FVOCI_SECRET_KEY`에서 목적 `edu-verification-address/v1`로 유도한 키의 HMAC-SHA256 다이제스트와 시각만 저장하며, 발송이 끝난 `mail_outbox.recipient`도 비운다. 한 사용자와 한 학술 주소는 각각 활성 EDU 조직을 최대 `edu_orgs_per_user`개까지만 유지할 수 있다.
- **공개 양식 배지.** 공개 양식(`/forms/{token}`) 페이지의 응답 머리글은 `Referrer-Policy: no-referrer`를 유지하며, 배지 링크는 `form_badge_url`(질의 문자열·추적기 없음)에 `rel="noopener"`와 `referrerpolicy="no-referrer"`를 붙인다. 공개 양식 JSON에는 서버가 계산한 `showBadge`만 실리고 요금제 등급은 싣지 않는다. `can_hide_form_badge`가 허용된 조직만 조직 설정에서 배지를 숨길 수 있다.
- **조직 감사 로그와 내보내기.** 조직 감사 로그(`audit_log`)는 현재 모든 요금제에서 자동으로 지우지 않고 그대로 보존한다. `can_export_audit_log`가 허용된 조직의 관리자는 `GET /api/v1/org/{orgId}/audit/export`로 감사 로그 전체를 제한된 메모리의 커서 스트리밍 JSON Lines(`.jsonl`)로 내려받을 수 있으며, 내보내기 자체도 `org_audit_exported`로 감사 로그에 남는다.
- **달마다 세는 수.** 양식의 카드와 워크스페이스의 메일은 `org_usage`의 (조직, UTC의 달) 행에 센 것과 같은 트랜잭션에서 센다. 달이 바뀌면 새 행이라 초기화 작업은 없다. 관리자는 `getOrgUsage`로 쓴 양과 등급 표, 다음 초기화 시각을 본다.
  - 양식: 상한에 이르면 쓰고 있는 조직 관리자에게 그 달에 한 번 알린다(앱 알림, 그리고 서버가 메일을 보내고 관리자에게 제 주소가 있으면 메일 `form_quota`. 그 달이 지난 알림 메일은 보내지 않는다). 상한의 10%(내림)까지 더 받고, 그 뒤로는 429 `form_quota`로 거절한다. 응답자에게 요금제는 말하지 않는다. 주소마다의 속도 제한은 따로다.
  - 메일: 워크스페이스의 일(`invitation`, `due_reminder`)만 센다. 상한을 넘은 메일은 보내지 않고 `over_quota`로 끝낸다. 법이 정한 것과 계정의 안전(비밀번호 재설정, 주소 확인·변경, EDU 학술 인증, 개인정보 이용 내역 통지, `form_quota`)은 세지도 막지도 않는다. 수신 거부, 속도, 주소마다의 한도는 모든 메일에 걸린다.
- **비식별 일별 제품 통계(`product_daily_stats`).** 서버의 주기 작업이 데이터베이스 상태에서 `(day, metric, bucket, count)` 네 열만 가진 전역 표에 공유 조직만의 하루 단위 집계(요금제별 조직 수, 저장 용량·양식·메일 사용률 구간별 조직 수, 당일 양식·MCP 활성 조직 수, EDU 전환 수)를 멱등하게 계산해 저장한다(`ON CONFLICT ... DO UPDATE`). 어제와 오늘을 함께 다시 계산해 UTC 자정 직전 활동을 놓치지 않으며, 재계산 창(`today - 2`)보다 오래된 `org_daily_activity` 행은 정리한다. 클라이언트 비콘·쿠키·이벤트 스트림을 쓰지 않으며 식별자·주소·이메일·IP·자유 텍스트를 담는 열이 없다. 개인 공간(`personal`)과 일기(`diaries`, `diary_days`)는 집계와 활동 기록에서 모두 제외된다. 조직 수가 5 미만인 셀은 1차 억제(`count = NULL`, k ≥ 5)하고, 다중 구간 지표에서는 뺄셈으로 억제된 셀을 역산할 수 없도록 숨겨진 합이 1–4일 때 가장 작은 공개 셀도 함께 2차 억제한다. 행은 영구 보관되며 운영자는 `/admin`(`GET /api/v1/operator/stats`)에서 최근 일별 집계를 본다. 위 사실에 따른 법적 분류와 고지는 운영자가 결정한다.

## 키: 조직의 웹훅

조직 관리자는 API `/api/v1/org/{orgId}/webhooks`로 엔드포인트를 조직마다 10개까지 등록한다(개인 공간의 조직에는 404). 엔드포인트는 조직 전체나 워크스페이스 하나의 일을 듣고, 고른 이벤트(`card.created`, `card.updated`, `card.deleted`, `comment.added`, `form.submitted`, `member.joined`, `member.left`; 구성원 이벤트는 조직 전체의 엔드포인트만)만 받는다. `card.updated`는 카드의 제목, 값(보기가 묶는 열을 옮긴 것도), 본문, 위 카드가 바뀐 것이고, 보기에서 순서만 옮긴 것은 아니다. 개인 공간과 일기는 엔드포인트를 가질 수 없고 이벤트도 만들지 않는다. 이벤트는 바꾼 쓰기와 같은 트랜잭션에 적히고(되돌린 쓰기는 이벤트도 없다), 서버 잠금을 쥔 서버가 꺼내(`FOR UPDATE SKIP LOCKED`) JSON을 `POST`한다. 서버는 한 번에 16건까지 보내고 한 건이 끝날 때마다 다음을 꺼내되, 한 엔드포인트로는 2건, 한 조직의 엔드포인트들로는 4건까지만 함께 보내고, 가장 오래전에 보낸 조직부터 차례를 준다: 길게 밀린 엔드포인트는 다른 조직의 이벤트를 늦추지 않고, 시간 안에 느리게 답하는 엔드포인트가 쥐는 자리는 그 조직의 4건까지다. 같은 조직 안에서는 느린 엔드포인트 둘이 2건씩 쥐면 조직의 4건이 다 차므로, 서버에 자리가 남아도 그 조직의 다른 엔드포인트는 그 보내기가 끝나기를 기다린다. 느린 엔드포인트를 가진 조직이 넷이면 16건이 모두 그들의 것이 되어, 다른 조직의 이벤트도 그 보내기 가운데 하나가 끝나기를(늦어도 `webhook_timeout_seconds`) 기다린다. 본문은 식별자만 담는다: 조직 관리자가 API로 읽을 수 있는 것 너머(카드 제목, 값, 본문, 댓글 글)는 싣지 않으므로, 받는 쪽은 그 식별자로 API를 읽는다. 머리글 `fvoci-event-id`는 이벤트의 식별자이고 다시 보내도 같다: 받는 쪽은 본문의 바이트가 아니라 이것으로 중복을 거른다(행위자의 계정이 그 사이 지워지면 다음 시도의 `actorId`는 `null`이다). `fvoci-signature: t=<유닉스 초>,v1=<16진수>`의 `v1`은 서명 비밀(`whsec_`로 시작하며 만들거나 바꿀 때 한 번만 보인다)을 키로 `t + "." + 본문`의 HMAC-SHA256이다. 비밀을 바꾸면 그 뒤 하루 동안은 바뀌기 전 비밀로 만든 `v1`이 뒤에 하나 더 붙으므로(`t=…,v1=<새 비밀>,v1=<옛 비밀>`), 받는 쪽은 `v1` 가운데 하나가 맞으면 받고, 그 하루 안에 새 비밀로 옮긴다. 하루 안에 다시 바꾸면 옆에서 서명하는 것은 이번에 바뀐 비밀이고 그 앞의 비밀은 곧바로 서명하지 않는다: 비밀을 바꾸는 것은 새어 나갔을지 모르는 비밀을 끝내려는 것이므로, 두 번 바뀐 비밀을 하루 더 살려 두지 않는다. 비밀은 `secret_key`로 봉인해 두므로 `secret_key`가 없는 서버는 엔드포인트를 만들지 못한다(409 `secret_key_required`). 2xx가 아닌 답, 시간 초과, 연결 실패, 넘겨주기(3xx, 따라가지 않는다)는 실패이고 지수 백오프(30초에서 두 배씩, 6시간까지, 지터)로 다시 시도한다. 한 엔드포인트에 연달아 실패한 시도가 `webhook_disable_after_failures`에 이르면 서버가 엔드포인트를 끄고 조직 관리자에게 알림(`webhook_disabled`)을 보낸다. 꺼진 엔드포인트의 아직 못 보낸 이벤트는 보낼 때 없이 기다리고, 관리자가 다시 켜면 곧바로 보내며 실패 횟수는 0부터다. 테스트 이벤트는 엔드포인트마다 아직 못 보낸 것이 하나뿐이다: 그동안 다시 요청하면 그것을 곧바로 보낼 차례로 두고 같은 이벤트로 답한다. 다시 보내기를 요청해 아직 끝나지 않은 배달이 조직에 100건이면 다음 요청은 429 `webhook_redeliveries_pending`이다. 보내는 중인 배달을 다시 요청하면 그 보내기가 끝난 뒤에 처음 시도부터 다시 보낸다. 서버가 보내는 도중에 멈추면 그 이벤트는 잠시 뒤 같은 식별자로 다시 보내진다. 시도는 보내기 전에 세지만, 리스가 끝나 다시 꺼낸 이벤트는 `webhook_max_attempts`를 보지 않고 보낸다: 보내는 도중에 서버가 멈출 때마다 그 이벤트는 상한보다 한 번씩 더 보내질 수 있다(적어도 한 번 보낸다는 약속이 먼저다). 서버가 멈추라는 신호를 받거나 서버 잠금을 잃으면 하던 보내기를 그 자리에서 버리고, 그 이벤트들은 같은 방식으로 다시 보내진다. 주소나 비밀을 바꾸거나 엔드포인트를 끄면, 이미 보내는 중이던 것만 바뀌기 전대로 나간다. 보드를 통째로 복사하거나 템플릿·가져오기로 만든 보드의 카드는 `card.created`를 보내지 않는다(따로 복사한 카드와 반복 카드의 다음 카드는 보낸다). 주소는 `https`여야 하고(스킴의 대소문자는 가리지 않는다), 사용자 이름이나 암호를 담을 수 없으며, 포트는 가리지 않는다: 공인 주소의 호스트가 연 포트는 받는 쪽이 고른 것이다. 등록할 때와 보낼 때 모두 이름이 푸는 주소마다 공인 주소인지 보며(루프백, 사설망, 링크 로컬, 클라우드 메타데이터, IPv4가 섞인 IPv6), 확인한 주소에만 연결한다. 로그에는 주소의 호스트만 남고 경로와 쿼리는 남지 않는다.

| 키 | 환경 변수 | 타입 | 기본값 | 뜻과 범위 |
|---|---|---|---|---|
| `webhook_allow_private_addresses` | `FVOCI_WEBHOOK_ALLOW_PRIVATE_ADDRESSES` | 참·거짓 | `false` | 참이면 공인 주소가 아닌 곳(루프백, 사설망, 링크 로컬)과 평문 `http`의 엔드포인트도 등록하고 보낸다. 같은 망 안으로 보내는 직접 설치를 위한 것이다 |
| `webhook_timeout_seconds` | `FVOCI_WEBHOOK_TIMEOUT_SECONDS` | 정수 | `10` | 한 번 보내기(연결과 답)가 걸릴 수 있는 시간. 1–60초 |
| `webhook_max_attempts` | `FVOCI_WEBHOOK_MAX_ATTEMPTS` | 정수 | `12` | 한 이벤트를 몇 번까지 보내 보는가. 1–30. 다 실패하면 그 배달은 실패로 남고, 관리자가 배달 기록에서 다시 보낼 수 있다 |
| `webhook_disable_after_failures` | `FVOCI_WEBHOOK_DISABLE_AFTER_FAILURES` | 정수 | `50` | 한 엔드포인트에 연달아 실패한 시도가 이만큼이면 서버가 끈다. 1 이상 |
| `webhook_retention_days` | `FVOCI_WEBHOOK_RETENTION_DAYS` | 정수 | `14` | 끝난 배달(보냈거나 실패한 것)을 끝난 때부터, 꺼진 엔드포인트의 아직 못 보낸 배달을 적힌 때부터 배달 기록에 남기는 날 수. 1–365. 지나면 정리 작업이 지운다 |

## 키: 리더

워크스페이스의 리더(`/api/v1/w/{workspaceId}/reader/…`)는 구성원이 준 웹 페이지와 RSS·Atom 피드를 서버가 가져온다(개인 공간에는 리더가 없다). 웹훅과 같은 보호를 거친다: 준 주소와 넘겨주기(3번까지)마다 `https`, 사용자 이름·암호 없음, 공인 주소만을 보고, 이름이 푸는 주소도 확인한 것에만 연결한다. 평문 `http` 주소는 `https`로 가져온다. 한 번 가져오기는 넘겨주기와 본문을 합쳐 10초, 본문은 5 MiB까지이고, 쿠키·자격 증명·리퍼러를 보내지 않는다. 사용자마다 1분에 30번(한 번에 10번까지) 가져온다.

| 키 | 환경 변수 | 타입 | 기본값 | 뜻과 범위 |
|---|---|---|---|---|
| `reader_allow_private_addresses` | `FVOCI_READER_ALLOW_PRIVATE_ADDRESSES` | 참·거짓 | `false` | 참이면 공인 주소가 아닌 곳(루프백, 사설망, 링크 로컬)과 평문 `http`의 페이지·피드도 가져온다. 같은 망 안의 것을 읽는 직접 설치를 위한 것이다 |

## 키: 벡터 지도 베이스맵 (PMTiles)

여행 경로 지도(`TripRouteMap`)와 보드 지도 보기·카드 위치 지도는 외부 타일·글꼴·스타일 서버(OpenStreetMap, Mapbox, Google, Protomaps 등)에 브라우저가 직접 연결하지 않도록 **동일 출처(same-origin)** 자체 호스팅 벡터 베이스맵(`planet.pmtiles` + PBF 글꼴 글리프 + 라이트/다크 스프라이트)을 사용한다. 베이스맵 저장소는 조직의 파일 저장소(`file_storage_path`·`file_storage_s3`)와 물리적·논리적으로 완전히 분리되어 있으며 조직 저장 용량(`org_usage`·`max_storage_bytes`)이나 파일 정리(`loose_objects`·GC) 대상에 들지 않는다.

- 로컬 개발·오프라인 CI·폐쇄망 설치: `map_base_path`를 기본값 `"/api/geo"`로 두고 `map_tiles_storage`를 `"local"`(`map_tiles_path`에 베이스맵 디렉터리)이나 `"s3"`(별도 `fvoci-maps` 버킷)로 설정한다. 서버의 `/api/geo/planet.pmtiles`는 반드시 단일 범위 `Range: bytes=start-end`(최대 `4 MiB` = `4,194,304`바이트)만 `206 Partial Content`로 스트리밍(`O(1)` 메모리)하며, 범위 없는 전체 다운로드나 `4 MiB` 초과 범위는 `416 Range Not Satisfiable`로 거절한다.
- 운영 환경(Cloudflare 엣지 + 전용 `fvoci-maps` R2 버킷): Cloudflare Worker/규칙이 동일 출처 `/tiles/*`를 전용 `fvoci-maps` R2 버킷(`planet.pmtiles`, `fonts/{fontstack}/{range}.pbf`, `sprites/{light,dark}[@2x].{json,png}`)에서 직접 엣지 캐시·바이트 범위 응답하도록 두고, 서버에는 `FVOCI_MAP_BASE_PATH=/tiles`와 `FVOCI_MAP_TILES_STORAGE=none`을 설정한다. 브라우저는 `${window.location.origin}/tiles/...`로만 요청하므로 OCI 오리진 트래픽과 제3자 IP 노출이 모두 0이다.

| 키 | 환경 변수 | 타입 | 기본값 | 뜻과 범위 |
|---|---|---|---|---|
| `map_base_path` | `FVOCI_MAP_BASE_PATH` | 문자열 | `"/api/geo"` | 브라우저에 노출하는 동일 출처 벡터 베이스맵 경로 접두사(`GET /api/v1/client-config`, `GET /api/v1/ping`의 `mapBasePath`). `""`(비활성화) 또는 `/`로 시작하는 단일 출처 경로(`/api/geo`, `/tiles` 등)여야 하며 스킴·호스트·`//`·`..`·질의·조각은 시작 오류다. `"/api/geo"`가 아닌 값(예: `"/tiles"` 또는 `""`)을 쓰면서 `map_tiles_storage`를 `"none"` 이외로 두면 시작 오류다 |
| `map_tiles_storage` | `FVOCI_MAP_TILES_STORAGE` | 문자열 | `"none"` | 서버가 `/api/geo/*`를 읽는 읽기 전용 저장소 종류. `"none"`(서버 미제공, 엣지 `/tiles` 사용 또는 SVG 폴백), `"local"`(로컬 디렉터리), `"s3"`(전용 S3/R2 버킷) 가운데 하나. 다른 값이나 `map_base_path != "/api/geo"`와의 조합은 시작 오류다 |
| `map_tiles_path` | `FVOCI_MAP_TILES_PATH` | 문자열 | `""` | `map_tiles_storage`가 `"local"`일 때 필수. `planet.pmtiles`·`fonts/`·`sprites/`가 들어 있는 디렉터리 경로. 심볼릭 링크를 푼 절대 경로 기준으로 조직 파일 저장소(`file_storage_path`)나 임시 정리 디렉터리(`tmp_path`·`.tmp`의 `uploads`/`exports`)와 겹치면(`file_storage`가 `"s3"`일 때도 포함) 시작 오류다 |
| `map_tiles_s3_bucket` | `FVOCI_MAP_TILES_S3_BUCKET` | 문자열 | `"fvoci-maps"` | `map_tiles_storage`가 `"s3"`일 때 읽는 전용 S3/R2 버킷 이름. 전용 버킷(`fvoci-maps` 등) 사용을 권장하며, 같은 엔드포인트의 `file_storage_s3.bucket`을 공유할 때는 `map_tiles_s3_key_prefix`와 `file_storage_s3.key_prefix`가 서로 겹치지 않아야 한다(겹치면 시작 오류다) |
| `map_tiles_s3_key_prefix` | `FVOCI_MAP_TILES_S3_KEY_PREFIX` | 문자열 | `""` | `map_tiles_storage`가 `"s3"`일 때 베이스맵 버킷 안 객체 키 접두사(예: `"v4"`). 비어 있으면 버킷 루트에서 `planet.pmtiles`·`fonts/`·`sprites/`를 읽는다. 빈 조각(`//`)·`.`·`..`·역슬래시는 시작 오류다 |
| `map_tiles_s3_endpoint` | `FVOCI_MAP_TILES_S3_ENDPOINT` | 문자열 | `""` | `map_tiles_storage`가 `"s3"`일 때 S3/R2 엔드포인트(`호스트[:포트]`). 비어 있으면 `file_storage_s3.endpoint`를 이어받는다 |
| `map_tiles_s3_region` | `FVOCI_MAP_TILES_S3_REGION` | 문자열 | `""` | `map_tiles_storage`가 `"s3"`일 때 S3/R2 리전(R2는 `"auto"`). 비어 있으면 `file_storage_s3.region`을 이어받는다 |
| `map_tiles_s3_https` | `FVOCI_MAP_TILES_S3_HTTPS` | 참·거짓 | `true` | `map_tiles_s3_endpoint`가 설정됐을 때 HTTPS 사용 여부(`false`는 로컬 테스트용 평문 HTTP). `map_tiles_s3_endpoint`가 비어 있으면 `file_storage_s3.https`를 이어받는다 |
| `map_tiles_s3_access_key_id` | `FVOCI_MAP_TILES_S3_ACCESS_KEY_ID` | 문자열 | `""` | `map_tiles_storage`가 `"s3"`일 때 베이스맵 전용 최소 권한 읽기 자격의 액세스 키 ID. `map_tiles_s3_secret_access_key`와 둘 다 비어 있으면 `file_storage_s3` 자격을 이어받고, 하나만 채우면 시작 오류다 |
| `map_tiles_s3_secret_access_key` | `FVOCI_MAP_TILES_S3_SECRET_ACCESS_KEY` | 문자열 | `""` | `map_tiles_storage`가 `"s3"`일 때 베이스맵 전용 최소 권한 읽기 자격의 비밀 키(`Debug` 출력에서 제외). `map_tiles_s3_access_key_id`와 둘 다 비어 있으면 `file_storage_s3` 자격을 이어받는다 |
| `map_tiles_pmtiles_key` | `FVOCI_MAP_TILES_PMTILES_KEY` | 문자열 | `"planet.pmtiles"` | `/api/geo/planet.pmtiles` 요청이 베이스맵 저장소에서 읽는 실제 객체 키(예: `"planet-2026.pmtiles"`). 경로 이탈(`..`, 역슬래시, 빈 조각)은 시작 오류다 |
| `map_tiles_public` | `FVOCI_MAP_TILES_PUBLIC` | 참·거짓 | `false` | `false`(기본)이면 `/api/geo/*`는 로그인 세션(`org_wall`) 또는 보드·여행 공유 링크(`?share=<id>&readToken=<token>`, 일기 제외)만 허용하고 `Cache-Control: private, max-age=3600`으로 답한다. `true`이면 공개 OSM/Protomaps 베이스맵으로 익명 읽기와 `Cache-Control: public, max-age=86400`을 허용한다 |

## 로그

서버는 표준 출력에 쓴다: 요청마다 한 줄(방법, 경로(질의 문자열과 경로 속의 토큰은 빼고), 상태, 걸린 시간, 클라이언트, 요청 식별자, 알게 된 조직 식별자)과 그 밖의 일(메일의 결과, 작업의 실패 따위). 요청의 줄에는 헤더·쿠키를 쓰지 않고, 메일의 줄에는 주소·토큰을 쓰지 않는다. 요청이 남긴 뒷일의 줄은 그 요청의 식별자를 단다. 메일은 보낼함에 넣을 때 한 줄(`mail queued`, 메일의 식별자 `mail_id`와 종류)을 남기고, 요청이 넣었으면 그 줄이 요청의 식별자를 단다. 보내는 것은 요청과 따로 보낼함을 비우는 일이므로 그 줄들은 요청이 아니라 `mail_id`를 달고, 둘을 `mail_id`로 잇는다. TLS를 맺는 줄(디버그)도 클라이언트를 아래처럼 보인다. 클라이언트는 `log_client_address`대로 보인다: `full`(기본, 주소 그대로), `hmac`(`secret_key`에서 `log-client-address/v1`로 끌어낸 키로 주소의 HMAC-SHA256을 내어 앞 12바이트를 `hmac:` 뒤에 16진수로), `off`(`-`). `hmac`의 값은 같은 클라이언트에 늘 같아 한 클라이언트의 요청을 이어 볼 수 있고, 키 없이는 주소로 되돌릴 수 없다. 키를 가진 사람은 IPv4 주소 2³²개를 모두 해 보아 찾을 수 있으므로 키(`FVOCI_SECRET_KEY`)는 로그와 따로 둔다. 바뀌는 것은 로그뿐이다: 로그인 제한처럼 주소로 세는 한도는 주소 그대로 센다.

`docker/compose.yaml`의 컨테이너 로그는 Docker가 호스트의 파일에 둔다(드라이버 `local`, 압축). 파일 하나가 `FVOCI_LOG_MAX_SIZE`(기본 `20m`)에 이르면 새 파일로 넘어가고 `FVOCI_LOG_MAX_FILE`(기본 5)개까지 두므로, 컨테이너마다 많아야 그 곱(기본 100 MB)이다. `offsite`를 뺀 모든 서비스(`fvoci`, `migrate`, `roles`, `postgres`, 프로필로 켜는 `search`, `s3`, `mailpit`, `cloudflared`, `prometheus`)가 저마다 그만큼이다. `offsite`는 내려받는 것이 호스트에 남지 않게 로그를 두지 않는다(`driver: none`). 크기로 넘기므로 로그가 남는 기간은 요청의 수에 달렸다: 기간으로 지키려면 다른 곳에 옮기고 그곳에서 기간이 지난 것을 지운다. 90일이면, crontab에 하루 한 번 `docker compose -f docker/compose.yaml logs --no-color --no-log-prefix --since 24h fvoci | gzip > /var/log/fvoci/$(date +\%F).jsonl.gz`로 옮기고 `find /var/log/fvoci -name '*.jsonl.gz' -mtime +90 -delete`로 지운다(1년이면 `+365`). crontab의 줄에서는 `%`를 `\%`로 쓴다: cron은 `\` 없는 `%`부터를 명령의 표준 입력으로 넘겨 명령이 잘린다. 셸 스크립트에 넣고 cron이 그 스크립트를 부르게 하면 `%` 그대로 쓴다. 날마다 옮기는 것은 두 경우에 로그를 빠뜨린다. 하루의 로그가 다음에 옮기기 전에 `FVOCI_LOG_MAX_SIZE` × `FVOCI_LOG_MAX_FILE`을 넘으면 앞의 것이 지워져 있고, 컨테이너를 다시 만들면(배포의 `docker compose up` 따위) `docker compose logs`는 지금의 컨테이너 것만 읽는다. 그래서 다시 만들기 전에 그때까지의 것을 옮기고, 하루의 로그가 그 곱을 넘을 수 있으면 날마다 옮기는 대신 로그를 끊임없이 보낸다(드라이버 `syslog`·`fluentd`나 수집기). 객체 저장소로 옮기면 그 버킷에 만든 지 90일(또는 365일)에 지우는 수명 주기 규칙을 건다.

요청의 로그는 데이터베이스의 운영자 감사 기록(`operator_audit_log`)과 관리자 권한 기록(`admin_privilege_log`)과 따로다. 그 둘은 서버가 지우지 않는 표이고 컨테이너의 로그를 지워도 남으며, 로그는 그 표에 들어가지 않는다. 보존 기간도 따로 정한다.

개인정보 처리방침(`privacy_url`)에는 접속 기록(요청의 로그)에 남는 항목(위의 것, 클라이언트의 주소는 `log_client_address`대로)과 그 보존 기간(위의 예라면 90일이나 1년), 메일 보낼함에 받는 주소를 두는 기간(메일의 결과가 날 때까지와 그 뒤 `mail_outbox_retention_days`, 기본 7일)을 적는다.

## 명령줄 인자

| 인자 | 기본값 | 뜻 |
|---|---|---|
| `--config <경로>` | `./config.json` | 설정 파일 |
| `--port <포트>` | — | `port`를 바꾼다. 0이면 무시한다 |
| `--database-kind <종류>` | — | `database_kind`를 바꾼다. 비면 무시한다 |
| `--database-connection <문자열>` | — | `database_connection`을 바꾼다. 비면 무시한다. 로그에 값을 남기지 않는다 |
| `--print-openapi` | — | 계약(OpenAPI 문서)을 표준 출력에 쓰고 끝난다. 설정을 읽지 않는다 |
| `--migrate` | — | 데이터베이스의 스키마를 이 서버의 것으로 올리고(`database_connection`의 역할로, 서버 잠금을 쥔 채) 끝난다. 아무것도 띄우지 않고, 역할이 벽을 지나는지(슈퍼유저) 보지 않는다. 서버가 표의 주인이 아닌 역할로 붙을 때 표의 주인(DB의 관리자)으로 먼저 돌린다(위 "키: 데이터베이스") |
| `--migrate --check` | — | `--migrate`가 무엇을 할지(그대로 둠, 밀린 이주를 올림) 로그에 말하고 아무것도 바꾸지 않고 끝난다. 거절될 데이터베이스면 실패로 끝난다. 서버 잠금을 잡지 않으므로 서버가 도는 동안에도 돌린다. `docker/update.sh`가 멈추기 전에 쓴다 |
| `--check-ready` | — | 설정이 말하는 이 기기의 서버(포트, `serve_https`, `FVOCI_BASE_PATH`)에 `GET /api/v1/ready`를 물어(3초까지) 200이면 성공으로, 아니면 실패로 끝난다. 아무것도 열거나 띄우지 않는다. 컨테이너의 상태 검사가 쓴다 |
| `--help`, `--version` | — | 도움말과 판 |

## 그 밖의 환경 변수

| 변수 | 뜻 |
|---|---|
| `FVOCI_BASE_PATH` | 웹앱과 API를 놓을 경로. 비거나 `/boards` 같은 절대 경로여야 한다 |
| `FVOCI_LOG_LEVEL` | 로그의 수준과 거르개(`tracing`의 `EnvFilter` 문법, 예: `info`, `fvoci_server=debug`). 기본은 `info` |
| `FVOCI_LOG_FORMAT` | `json`이면 로그를 줄마다 JSON으로 쓴다. 그 밖에는(없거나 비었으면도) 사람이 읽는 꼴이다. `docker/compose.yaml`은 `fvoci`와 `migrate`에 `json`을 준다(`.env`에서 바꾼다) |
| `FVOCI_SECRET_KEY` | 서버가 DB에 봉인해 두는 값(조직 공급자의 client secret, 조직의 AI API 키, 보낼함의 봉인된 메일 링크)의 키이고, 메일 억제 목록의 주소 다이제스트와 EDU 학술 이메일 다이제스트(`edu-verification-address/v1`)의 키도 여기서 이끈다(위 "키: 메일의 반송과 수신 거부", "키: 조직의 요금제"). 32바이트를 표준 base64로 쓴 것이다(`openssl rand -base64 32`). AES-256-GCM의 키로 쓴다. 환경 변수로만 받는다: 설정 파일에 `secret_key`가 있으면 시작하지 않는다. 꼴이 틀리면 값을 되풀이하지 않는 오류로 시작하지 않는다. 로그와 `Debug` 출력에 나오지 않는다. 메일 보내기가 켜져 있으면 필수이며, 없으면 시작하지 않는다(위 "키: 메일 보내기"). 메일이 꺼진 상태에서 없으면 공급자와 조직의 AI 키를 저장할 수 없다(409, `secret-key-required`). 바꾸면 저장된 secret과 키·미발송 봉인 메일이 열리지 않으므로 다시 저장한다(열리지 않는 조직의 AI 키는 운영자의 키로 대신하지 않고 503 `ai_key_unreadable`) |
| `FVOCI_BUILD_HASH`, `FVOCI_BUILD_DATE` | 서버를 빌드할 때만 읽는다: 빌드한 커밋과 그 시각. `ping`의 `commit`·`buildDate`가 이것이고, 주지 않으면 빈 글이다. 이미지는 같은 이름의 빌드 인자로 받고 `cargo xtask docker`가 넘긴다(고치지 않은 것이 있는 작업 트리면 커밋 뒤에 `-dirty`) |
| `AWS_*` | `file_storage_s3.access_key_id`가 비었을 때 S3 클라이언트가 읽는 자격과 설정(위 "S3의 예") |

## 예시 파일

`docker/fvoci/config.json`이 컨테이너 이미지에 들어가는 설정이다. 테스트 `the_example_configuration_files_are_read`가 이 파일을 읽고 검사해 오류가 없는지 본다.

## OCR 차선(`fvoci-ocr-lane`)

스캔한 한국어·일본어·중국어 논문 페이지의 글을 읽는 별도의 프로그램이다(`crates/ocr-lane`, 이미지는 `docker/ocr-lane/Dockerfile`). 서버의 설정이 아니고, 서버는 아직 이 차선을 부르지 않는다. 명령줄 인자(`fvoci-ocr-lane --help`)와 아래의 환경 변수로 받는다.

| 변수 | 기본값 | 뜻 |
|---|---|---|
| `OCR_LANE_API_KEY_FILE` | — | Bearer 키가 든 파일. 필수다. 끝의 줄바꿈 하나를 빼고 16바이트 이상의 보이는 ASCII여야 하며, 키는 SHA-256 다이제스트로만 들고 상수 시간에 견준다. 값은 로그에 나오지 않는다 |
| `OCR_LANE_BIND` | `0.0.0.0:8090` | 듣는 주소. `--check-ready`는 이 주소에, 모든 주소에서 들으면 같은 주소 체계의 루프백에 `GET /health`를 묻고 3초 안에 상태 줄을 끝까지 읽는다 |
| `OCR_LANE_MODELS_DIR` | `/opt/fvoci/models` | `pp-doclayoutv3.onnx`, `det.onnx`, `rec-ko.onnx`, `rec-cjk.onnx`가 있는 디렉터리. 이미지는 URL과 SHA-256으로 고정해 받는다. 듣기 전에 모델마다 차선이 넣는 입력(이름 전부, float32, 축)과 읽는 첫 출력(float32, 축)을 선언하는지 보고, 아니면 모델 경로와 그 입력·출력을 밝히며 멈춘다 |
| `OCR_LANE_ORT_LIB_PATH` | `/opt/fvoci/lib/libonnxruntime.so` | ONNX Runtime 1.31.1 공유 라이브러리 |
| `OCR_LANE_THREADS` | `3` | 세션마다 쓰는 연산 스레드 |
| `OCR_LANE_MAX_BODY_BYTES` | `20971520` | 본문의 상한. 선언한 길이나 읽은 양이 넘으면, 어떻게 나뉘어 와도 같은 JSON의 413 |
| `OCR_LANE_MAX_PIXELS` | `25000000` | 디코딩하기 전에 머리에서 읽은 화소 수의 상한. 넘으면 422 |
| `OCR_LANE_MAX_SIDE` | `12000` | 한 변의 상한. 넘으면 422 |
| `OCR_LANE_MAX_QUEUE` | `4` | 도는 한 페이지 뒤에서 기다릴 수 있는 페이지. 자리는 받아들일 때 잡으므로 본문을 올리는 중인 요청도 하나씩 차지한다(도는 페이지가 없어도 올리는 요청이 `4 + 1`이면 다음은 429). 한도를 넘겨 504를 받은 페이지는 그 인식이 실제로 끝날 때까지 자리를 쥔다. 다 차면 본문을 읽기 전에 429와 `Retry-After`. `2305843009213693950`(64비트) 이하여야 하고, 넘으면 모델을 읽기 전에 멈춘다 |
| `OCR_LANE_PAGE_TIMEOUT_SECS` | `60` | 페이지 하나의 한도. 받아들인 때부터 본문 읽기와 기다림과 인식을 합쳐 잰다. 본문이 그 안에 다 오지 않으면 408이고 자리를 돌려준다. 인식이 넘으면 504이고, 인식은 다음 단계나 다음 묶음 앞에서 멈춘다. 요청이 끊겨도 그렇게 멈춘다. 한도 뒤에 끝난 페이지도 504다. `3600` 이하여야 하고, 넘으면 모델을 읽기 전에 멈춘다 |
| `OCR_LANE_RETRY_AFTER_SECS` | `10` | 429에 붙이는 `Retry-After`의 초 |
| `RUST_LOG` | `info` | 로그의 거르개(`EnvFilter` 문법). 읽을 수 없으면 `info`로 기록하고 그 까닭을 경고로 남긴다. 로그는 줄마다 JSON이다 |

이미지의 실행 계약(`docker/ocr-lane/Dockerfile`의 머리)은 바깥으로 나가는 연결이 없다고 본다. `--read-only`, `--cap-drop=ALL`, `no-new-privileges`는 기본 브리지의 송신을 막지 않으므로, 바깥 경로가 없는 네트워크(`docker network create --internal`)에 두고 이 차선을 부르는 서버만 닿게 한다. 저장소에는 아직 이 차선을 띄우는 배포 파일이 없다.
