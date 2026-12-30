# `fvoci-server`를 CDN과 Traefik 뒤에 두기: CloudFront와 Cloudflare

`fvoci-server`에는 CDN 전용 코드가 없습니다.
서버는 표준 HTTP 헤더(`Cache-Control`, `ETag`, `Last-Modified`, `Vary`, `Content-Encoding`)만 보냅니다.
따라서 리버스 프록시(Traefik v3, HTTPS `:443` 단일 포트)와 CDN이 오리진 헤더를 그대로 따르도록 구성하면 됩니다.
이 문서는 서버의 응답 규칙과 이에 맞춘 Traefik v3, Amazon CloudFront, Cloudflare 설정을 안내합니다.

CloudFront와 Cloudflare의 수치와 정책 이름은 2026-11-10에 각 벤더 공식 문서에서 확인했으며 출처를 함께 적었습니다.
공식 문서에서 확인하지 못한 값은 미확인으로 표기했습니다.
이 구성 전체를 실제 CDN에서 종단 간 시험한 것은 아니며 검증 범위는 마지막 장에 정리했습니다.

## 1. 경로별 요약

| 경로 | 서버 응답 | CDN 캐시 | CDN이 오리진으로 전달해야 하는 것 |
| --- | --- | --- | --- |
| `/static/*`, 이름에 콘텐츠 해시가 있는 파일 | `Cache-Control: public, max-age=31536000, immutable` | 캐시합니다. TTL은 오리진 헤더를 따릅니다. | 메서드 `GET`, `HEAD`. 헤더 `Accept-Encoding`. 쿼리 문자열과 쿠키는 필요 없습니다. |
| `/static/*`, 그 밖의 파일 | `Cache-Control: no-cache`, `ETag`, `Last-Modified` | 저장하더라도 매번 오리진에 재검증합니다. | 위와 같으며 조건부 요청 헤더(`If-None-Match`, `If-Modified-Since`)를 함께 전달합니다. |
| `/api/v1/*` | `Cache-Control: no-store` | 캐시하지 않습니다. | 메서드 `GET`, `HEAD`, `OPTIONS`, `PUT`, `POST`, `PATCH`, `DELETE`. 뷰어 헤더 전부(최소 `Cookie`, `Origin`, `X-Requested-With`, `Content-Type`, 비브라우저 클라이언트용 `Authorization`). 쿼리 문자열 전부(공유 링크 `readToken` 포함). 쿠키 `__Host-fvoci_session`(HTTP 환경은 `fvoci_session`). 응답의 `Set-Cookie`와 `Retry-After`를 그대로 반환합니다. |
| `/api/v1/w/{workspace}/containers/{container}/files/{file}`, `/api/v1/shared/{container}/files/{file}` | `Cache-Control: private, no-cache`, `X-Content-Type-Options: nosniff`, `Content-Security-Policy: sandbox; frame-ancestors 'none'`, `Range` 지원 | 캐시하지 않습니다. | 위와 같으며 `Range`와 `If-Range`를 함께 전달합니다. |
| `/dav/**` (WebDAV 및 TUS v1.0.0 재개 업로드) | TUS 엔드포인트는 `Cache-Control: no-store`, WebDAV `GET`·`PROPFIND`는 `Cache-Control` 없이 `ETag`·`Last-Modified`만 응답 | **반드시 우회(Bypass cache)** | 메서드 `GET`, `HEAD`, `OPTIONS`, `PUT`, `POST`, `PATCH`, `DELETE`, `PROPFIND`, `MKCOL`, `COPY`, `MOVE`, `LOCK`, `UNLOCK`. 헤더 `Authorization`(HTTP Basic `fvoci_dav_…`), `Depth`, `Destination`, `Overwrite`, `Lock-Token`, `If`, `Tus-Resumable`, `Upload-Length`, `Upload-Offset`, `Upload-Metadata`. CloudFront `AllowedMethods`는 WebDAV 확장 메서드를 지원하지 않으며, CloudFront 전용 NSG로 잠긴 `:443` 포트에는 WebDAV 클라이언트가 직접 닿을 수 없습니다. WebDAV 사용 환경에서는 Cloudflare Proxy(`/dav/` 캐시 우회) 또는 클라이언트에 직접 개방된 별도 오리진 호스트명의 Traefik `:443` 경로로 라우팅하십시오. |
| `/api/geo/*` | `Accept-Ranges: bytes`, `ETag`, `X-Content-Type-Options: nosniff`, `Cache-Control: private, max-age=3600`(`map_tiles_public=true`이면 `public, max-age=86400`). `.pmtiles`는 `<= 4 MiB` 범위만 `206 Partial Content` | `map_tiles_public=true`일 때만 오리진 헤더에 따라 캐시합니다. 기본값(`private`)은 캐시하지 않습니다. | 메서드 `GET`, `HEAD`. 헤더 `Range`, `If-None-Match`, `If-Match`, 쿠키와 쿼리(`share`, `readToken`). |
| `https://maps.fvoci.com/*` (운영자 통제 전용 R2 사용자 지정 도메인 직접 서빙, **권장**) | Cloudflare R2 사용자 지정 도메인이 Worker 없이 `planet.pmtiles`·`fonts/`·`sprites/`를 `206 Partial Content`로 직접 응답(`FVOCI_MAP_BASE_PATH="https://maps.fvoci.com"` 또는 버전 경로 `https://maps.fvoci.com/v4`, `FVOCI_MAP_TILES_STORAGE="none"`). 개인 공간 여행 뷰포트 보호를 위해 반드시 운영자 통제 자사 호스트만 사용하십시오. 서버가 `index.html` CSP `connect-src`에 해당 단일 출처만 자동 허용하며 브라우저는 `credentials: 'omit'`으로 요청합니다 | Cloudflare Free/Pro 512 MB 단일 객체 캐시 한도 기준: 글꼴(`fonts/`)과 스프라이트(`sprites/`)는 엣지에 캐시되며, 512 MB를 넘는 `planet.pmtiles`는 R2에서 직접 범위 응답합니다(R2 송신 비용 `$0`, Free/Pro 미캐시 범위 읽기는 R2 Class B 연산 적용). CloudFront `/tiles/*` 송신과 Cloudflare Tunnel을 거치지 않습니다 | 오리진 전달 없음(브라우저가 R2 CORS — 앱 출처만 허용, `GET`/`HEAD`, `Range`·`If-None-Match`, `ExposeHeaders: ["ETag", "Content-Length", "Content-Range", "Accept-Ranges"]` — 로 쿠키 없이 직접 요청). |
| `/tiles/*` (Cloudflare Worker → 전용 `fvoci-maps` R2 버킷, 선택) | `fvoci-server` 오리진 대신 Cloudflare Worker/엣지가 동일 출처 `/tiles/*`를 전용 `fvoci-maps` R2 버킷에서 직접 `206 Partial Content` 응답(`FVOCI_MAP_BASE_PATH=/tiles`, `FVOCI_MAP_TILES_STORAGE=none`) | 엣지 바이트 범위 캐시(`Cache-Control: public, max-age=86400`). OCI 오리진을 거치지 않습니다. | 오리진 전달 없음(동일 출처에서 R2 직접 서빙, `connect-src 'self'`). |
| `/ws` | WebSocket(`101 Switching Protocols`) | 캐시하지 않습니다. | 메서드 `GET`. 헤더 `Upgrade`, `Connection`, `Sec-WebSocket-*`, `Origin`, `Cookie`. 서버는 핸드셰이크에서 세션 쿠키와 `Origin`을 확인하고, `server_url`이나 `allowed_origins`가 아니면 403으로 거절합니다. |
| 그 밖의 모든 경로 | 웹 앱 `index.html`, 상태 200, `Cache-Control: no-cache`. `/problems` 이하 오류 설명은 `text/plain`, `Cache-Control: public, max-age=3600` | 캐시하지 않거나 매번 재검증합니다. `/problems`는 캐시할 수 있습니다. | 메서드 `GET`, `HEAD`. 그 밖의 전달 항목은 필요 없습니다. |

경로별 공통 주의 사항은 다음과 같습니다:

- **HTTP 압축(`zstd`, `br`, `gzip` 3종 표준)**: `apps/web` 빌드(`fvoci:precompress`)는 정적 파일 옆에 `.zst`(zstd 19), `.br`(Brotli 11), `.gz`(Gzip 9) 세 가지 사전 압축 파일을 함께 생성합니다. `fvoci-server`는 `/static/*`와 `/api/v1/*` JSON 응답 모두에서 `Accept-Encoding` 동률 시 `zstd` → `br` → `gzip` 순서로 선택합니다. 응답에는 `Content-Encoding`과 `Vary: Accept-Encoding` 헤더를 붙입니다. 따라서 CDN 캐시 키에 `Accept-Encoding`을 반영하십시오.
- 상태를 바꾸는 API 요청(`GET`, `HEAD`, `OPTIONS` 제외)에는 `X-Requested-With: XMLHttpRequest` 헤더가 필요합니다. 이 헤더가 없으면 서버는 403(`csrf`)으로 답합니다. `Origin` 헤더가 있으면 `server_url` 또는 `allowed_origins`와 일치해야 하며, 일치하지 않으면 403(`foreign_origin`)으로 답합니다. `Authorization: Bearer` 요청은 `X-Requested-With` 없이도 허용합니다.
- 세션은 로그인 응답의 `Set-Cookie`로 전달하며 응답 본문에는 토큰을 싣지 않습니다. 쿠키 속성은 `HttpOnly`, `SameSite=Lax`, `Path=/`이며, `server_url`이 `https`이면 이름 `__Host-fvoci_session`과 `Secure` 속성을 붙입니다(`http`이면 `fvoci_session`). 브라우저가 아닌 클라이언트는 같은 토큰을 `Authorization: Bearer <token>` 헤더로 보낼 수 있습니다.
- `__Host-` 쿠키는 `Secure`, `Path=/`, `Domain` 미지정 조건을 모두 만족해야 브라우저가 저장합니다. CDN이나 프록시에서 `Set-Cookie`에 `Domain`을 추가하거나 `Path`를 바꾸지 마십시오.
- 메일 이벤트 수신 경로(`POST /api/v1/mail-events/sns`, `POST /api/v1/mail-events/signed`)는 쿠키나 CSRF 검사 대신 서명으로 검증합니다. CDN은 본문(최대 256 KiB)과 서명 헤더(`x-amz-sns-message-type`, `Fvoci-Mail-Event-Timestamp`, `Fvoci-Mail-Event-Signature`)를 변경하지 말고 그대로 넘겨야 합니다. 또한 봇 챌린지(Cloudflare JS challenge, AWS WAF CAPTCHA/Bot Control)와 국가 차단 규칙에서 이 두 경로를 제외하십시오. Cloudflare의 Bot Fight Mode는 경로별 예외를 지원하지 않으므로 끄거나 Skip 규칙을 지원하는 Super Bot Fight Mode를 사용하십시오.
- 첨부 파일 경로는 `.png`, `.pdf` 같은 확장자로 끝날 수 있습니다. 확장자 기준으로 캐시하는 CDN에서는 `/api/*`와 `/dav/*`를 명시적으로 캐시에서 제외하십시오.
- 경로 접두사(`FVOCI_BASE_PATH`) 아래에서 서비스하면 이 문서의 모든 경로 패턴 앞에 접두사를 붙이십시오(예: `/boards/static/*`, `/boards/api/*`, `/boards/ws`).

## 2. 서버 설정

| 설정 | 프록시 뒤에서의 의미 |
| --- | --- |
| `server_url` | 공개 URL(예: `https://boards.example.com`)을 적습니다. 오리진 주소가 아니라 CDN에 연결한 도메인을 입력하십시오. 서버는 이 값을 `index.html`에 채워 보냅니다. |
| `FVOCI_BASE_PATH` (환경 변수) | 경로 접두사 아래에서 서비스할 때 설정합니다. |
| `port`, `listen_loopback_only` | 수신 포트와 루프백 전용 여부입니다. 같은 호스트의 Traefik이나 터널 뒤에 둘 때는 `listen_loopback_only`를 `true`로 설정하십시오. |
| `serve_https` | TLS는 보통 CDN과 앞단 Traefik v3(`:443`)에서 종료합니다. 오리진을 사설망 내부 HTTP(`127.0.0.1:8080` 또는 `edge` 네트워크 `fvoci:8000`)로 두거나 `serve_https`를 켜서 HTTPS로 운영합니다. `serve_https`가 `true`일 때 `./cert/cert.pem`이나 `./cert/key.pem`이 없으면 서버는 평문으로 떨어지지 않고 시작을 거절합니다. |
| `trusted_proxies` | 서버 앞단 프록시의 주소와 CIDR 대역(예: `10.0.0.0/8`) 목록입니다. 등록된 주소에서 온 요청만 `X-Forwarded-For`를 신뢰하며, 오른쪽에서부터 신뢰 프록시가 아닌 첫 주소를 클라이언트로 읽습니다. |
| `allowed_origins` | `server_url` 외에 쓰기 요청과 WebSocket 핸드셰이크를 허용할 출처(`https://host[:port]`) 목록입니다. |
| `session_idle_days`, `session_max_days` | 기본값은 각각 14일과 90일입니다. 쿠키 `Max-Age`는 유휴 만료 기간(`session_idle_days`)과 같습니다. |
| `websocket_ping_seconds` | 기본값 30초(허용 범위 1–59초)입니다. 서버가 이 간격으로 WebSocket ping 프레임을 보냅니다. |
| `max_file_bytes` | 서버의 파일 크기 상한(기본 100 MiB)입니다. 웹 앱은 파일을 10 MiB 조각(TUS `PATCH`)으로 나누어 보냅니다. 한 요청으로 보내는 본문은 조각보다 클 수 있습니다. JSON 요청의 상한은 `max_request_bytes`(기본 12 MiB)로 정합니다. 스프레드시트 가져오기는 16 MiB, 여행 `.xlsx` 가져오기는 32 MiB, 다른 도구의 이전 파일 검사는 64 MiB까지 받습니다. 이 세 한도는 `max_file_bytes`를 낮춰도 그대로입니다. 문서 가져오기는 32 MiB와 유효 파일 한도(`max_file_bytes`와 조직 요금제의 파일 한도 가운데 작은 값) 중 작은 값까지 받습니다. 그래서 `max_file_bytes`를 32 MiB보다 낮추면 문서 가져오기 한도도 함께 낮아집니다. WebDAV `PUT`과 파일 업로드 API(`POST /api/v1/w/{workspaceId}/containers/{containerId}/files`)는 파일 전체를 한 요청으로 받습니다. multipart 요청의 본문에는 파일 외에 경계와 머리글이 더 붙습니다. CDN과 중간 프록시의 요청 본문 한도는 64 MiB, `max_file_bytes`, `max_request_bytes` 가운데 가장 큰 값보다 1 MiB 이상 크게 두십시오. |

서버는 (계정, 주소) 쌍의 연속 실패, 계정 전체의 연속 실패, 주소당 분당 시도 수, 비밀번호 해시 대기열로 로그인 시도를 제한합니다.
한도를 넘으면 429와 `Retry-After`로 응답합니다.
CDN 뒤에서 `trusted_proxies`를 비워 두면 모든 요청이 CDN 주소 하나로 모여 주소별 제한이 전체 사용자에게 한꺼번에 걸립니다.
`server_url`이 `https`이고 `serve_https`가 `false`인데 `trusted_proxies`가 비어 있으면 서버는 시작 시 경고를 출력합니다.
서버는 `X-Forwarded-For`의 `주소:포트` 형식도 읽으며, RFC 7239 `Forwarded` 헤더는 읽지 않습니다.

클라이언트가 `X-Forwarded-For`를 직접 보내면 CloudFront([출처](https://docs.aws.amazon.com/AmazonCloudFront/latest/DeveloperGuide/RequestAndResponseBehaviorCustomOrigin.html))와 Cloudflare([출처](https://developers.cloudflare.com/fundamentals/reference/http-headers/)) 모두 뷰어 주소를 값의 끝에 덧붙입니다.
따라서 왼쪽 끝 값은 위조일 수 있으므로 서버는 오른쪽 끝에서부터 `trusted_proxies` 대역을 건너뛴 첫 주소를 실제 클라이언트로 씁니다.
CDN 주소 대역이 바뀌면 `trusted_proxies` 목록과 Traefik `forwardedHeaders.trustedIPs`도 함께 갱신하십시오.
또한 WAF 우회를 막기 위해 오리진에는 CDN만 접근하도록 방화벽을 제한하십시오.

## 3. Amazon CloudFront

### 3.1 동작(Cache Behavior)

CloudFront는 동작 목록의 위에서부터 경로 패턴을 비교해 처음 일치하는 동작을 적용합니다.
기본 동작 `*`는 항상 마지막에 평가합니다.
경로 패턴은 대소문자를 구분하며 쿼리 문자열은 비교하지 않습니다([출처](https://docs.aws.amazon.com/AmazonCloudFront/latest/DeveloperGuide/DownloadDistValuesCacheBehavior.html), 2026-11-10 확인).

| 순서 | Path pattern | Cache policy | Origin request policy | Allowed HTTP methods |
| --- | --- | --- | --- | --- |
| 1 | `/api/*` | `CachingDisabled` | `AllViewer` 또는 `AllViewerExceptHostHeader` | GET, HEAD, OPTIONS, PUT, POST, PATCH, DELETE |
| 2 | `/ws` | `CachingDisabled` | `AllViewer` 또는 `AllViewerExceptHostHeader` | GET, HEAD |
| 3 | `/static/*` | 사용자 정의 정책(권장) 또는 `UseOriginCacheControlHeaders` | 없음 | GET, HEAD |
| 4 | `*` (기본 동작) | 3번과 같은 정책 또는 `CachingDisabled` | 없음 | GET, HEAD |

CloudFront의 Allowed HTTP methods 선택지는 `GET, HEAD`, `GET, HEAD, OPTIONS`, 전체 메서드(`GET, HEAD, OPTIONS, PUT, POST, PATCH, DELETE`) 세 가지뿐입니다.
WebDAV 확장 메서드(`PROPFIND`, `MKCOL`, `LOCK`, `UNLOCK`, `COPY`, `MOVE`)는 CloudFront `AllowedMethods`에 없습니다.
`CLOUDFRONT_ORIGIN_FACING` 전용 NSG로 잠근 `:443` 포트에는 외부 WebDAV 클라이언트가 직접 연결할 수도 없습니다.
같은 포트를 가리키는 호스트명을 추가해도 이 제한은 그대로입니다.
`/dav/**` WebDAV 동기화가 필요하면 다음 중 하나를 구성하십시오.

- **Cloudflare Proxy**: `/dav/`의 캐시를 우회하고, Cloudflare의 연결을 허용하는 수신 경로를 여십시오.
- **별도 오리진 호스트명**: `CLOUDFRONT_ORIGIN_FACING` 전용 NSG로 잠그지 않은 별도 리스너나 VNIC에서 Traefik `:443`을 여십시오. 이 리스너의 라우터는 `/dav/` 경로로 한정하십시오. CloudFront 오리진 리스너는 계속 CloudFront 대역으로 제한하십시오.

CloudFront는 `GET`, `HEAD`(선택 시 `OPTIONS`) 응답만 캐시합니다.
`/api/*`와 `/ws`의 Viewer protocol policy는 `HTTPS only`로 설정하십시오.

### 3.2 관리형 정책

정책 이름과 ID는 AWS 공식 문서([managed cache policies](https://docs.aws.amazon.com/AmazonCloudFront/latest/DeveloperGuide/using-managed-cache-policies.html), [managed origin request policies](https://docs.aws.amazon.com/AmazonCloudFront/latest/DeveloperGuide/using-managed-origin-request-policies.html), 2026-11-10 확인)를 기준으로 합니다.

| 정책 | ID | 내용 |
| --- | --- | --- |
| `CachingDisabled` | `4135ea2d-6df8-44a3-9df3-4b5a84be39ad` | Minimum, Default, Maximum TTL이 모두 0초입니다. 캐시 키에 헤더, 쿠키, 쿼리 문자열을 넣지 않습니다. |
| `UseOriginCacheControlHeaders` | `83da9c7e-98b4-4e11-a168-04f0df8e2c65` | Minimum TTL 0초, Default TTL 0초, Maximum TTL 31,536,000초입니다. 캐시 키에 `Host`, `Origin`, `X-HTTP-Method`, `X-HTTP-Method-Override`, `X-Method-Override`, 모든 쿠키, 정규화된 `Accept-Encoding`을 포함합니다. |
| `CachingOptimized` | `658327ea-f89d-4fab-a63d-7e88639e58f6` | Minimum TTL 1초, Default TTL 86,400초, Maximum TTL 31,536,000초입니다. 캐시 키에 정규화된 `Accept-Encoding`만 포함합니다. |
| `AllViewer` | `216adef6-5c7f-47e4-b989-5492eafa07d3` | 뷰어 요청의 헤더, 쿠키, 쿼리 문자열을 모두 오리진에 전달합니다. |
| `AllViewerExceptHostHeader` | `b689b0a8-53d0-40ab-baf2-68738e2966ac` | `Host`를 제외한 모든 값을 전달하고, `Host`는 오리진 도메인 이름으로 채웁니다. |

`/static/*`에는 오리진 헤더를 따르고 `Accept-Encoding`을 정규화하는 정책이 필요합니다:

- **사용자 정의 cache policy(권장)**: Minimum TTL `0`, Default TTL `0`, Maximum TTL `31536000`으로 설정하십시오. 헤더·쿠키·쿼리 문자열을 비우고 Gzip과 Brotli를 켜십시오. Minimum TTL이 0이면 CloudFront가 오리진의 `no-cache`, `no-store`, `private` 지시문을 따릅니다([출처](https://docs.aws.amazon.com/AmazonCloudFront/latest/DeveloperGuide/Expiration.html)).
- **`UseOriginCacheControlHeaders`**: 모든 쿠키가 캐시 키에 들어가므로 사용자마다 캐시가 갈라져 적중률이 떨어집니다.
- **`CachingOptimized`**: Minimum TTL이 1초이므로 `no-cache` 파일도 최소 1초 동안 캐시합니다.

`fvoci-server`와 Traefik v3는 `zstd`, `br`, `gzip` 세 인코딩을 모두 지원하지만, CloudFront의 관리형 cache policy 압축 토글은 엣지에서 `Accept-Encoding`을 Gzip과 Brotli로 정규화합니다.
오리진 응답에 `Content-Encoding`이 있으면 CloudFront는 다시 압축하지 않고 오리진의 사전 압축 응답(`.br`·`.gz`, 또는 직접 요청 시 `.zst`)을 그대로 캐시해 보냅니다([출처](https://docs.aws.amazon.com/AmazonCloudFront/latest/DeveloperGuide/ServingCompressedFiles.html), 2026-11-10 확인).

기본 동작 `*`에는 `index.html`이 `no-cache`이므로 Minimum TTL이 0인 정책이나 `CachingDisabled`를 연결하십시오.
403이나 404를 `/index.html`로 바꾸는 Custom error response는 설정하지 마십시오.
서버가 이미 SPA 경로에 `index.html`을 200으로 응답하며, Custom error response를 켜면 API 오류 응답까지 HTML로 바뀝니다.

`/api/*`와 `/ws`에는 `CachingDisabled`와 함께 모든 뷰어 값을 전달하는 정책을 붙이십시오:

- CloudFront는 기본적으로 `GET`, `HEAD` 요청에서 `Authorization` 헤더를 제거합니다. `AllViewer`나 `AllViewerExceptHostHeader`와 `CachingDisabled`를 함께 쓰면 `Authorization`이 오리진에 안전하게 전달됩니다([출처](https://docs.aws.amazon.com/AmazonCloudFront/latest/DeveloperGuide/add-origin-custom-headers.html)).
- 직접 운영하는 서버나 로드 밸런서가 오리진이고 인증서가 공개 도메인(`Host`)과 일치하면 `AllViewer`를 쓰십시오([출처](https://docs.aws.amazon.com/AmazonCloudFront/latest/DeveloperGuide/DownloadDistValuesOrigin.html)).
- 오리진 앞단이 오리진 자체 도메인 이름의 `Host`로 라우팅하면 `AllViewerExceptHostHeader`를 쓰십시오.
- 파일 다운로드의 `Range` 헤더는 CloudFront가 오리진에 전달합니다([출처](https://docs.aws.amazon.com/AmazonCloudFront/latest/DeveloperGuide/RangeGETs.html)).

### 3.3 WebSocket

출처는 [WebSocket 문서](https://docs.aws.amazon.com/AmazonCloudFront/latest/DeveloperGuide/distribution-working-with.websockets.html)와 [Quotas](https://docs.aws.amazon.com/AmazonCloudFront/latest/DeveloperGuide/cloudfront-limits.html)(2026-11-10 확인)입니다.

- CloudFront는 모든 배포에서 WebSocket을 지원하며 HTTP/1.1로 동작합니다.
- `/ws` 동작에 `AllViewer`를 붙이거나 최소한 `Sec-WebSocket-Key`, `Sec-WebSocket-Version`, `Origin`, `Cookie` 헤더를 전달하십시오.
- 유휴 타임아웃은 10분입니다. 서버의 `websocket_ping_seconds`(기본 30초)가 오리진에서 바이트를 주기적으로 보내므로 연결이 유휴 상태로 끊기지 않습니다.

### 3.4 타임아웃과 요청 본문 크기

| 항목 | 값 | 출처 (2026-11-10 확인) |
| --- | --- | --- |
| Response timeout (origin read timeout) | 기본 30초. 설정 범위 1~120초(초과는 할당량 상향 요청) | [Origin settings](https://docs.aws.amazon.com/AmazonCloudFront/latest/DeveloperGuide/DownloadDistValuesOrigin.html), [Quotas](https://docs.aws.amazon.com/AmazonCloudFront/latest/DeveloperGuide/cloudfront-limits.html) |
| Response completion timeout | 미설정 시 상한 없음. 설정 시 response timeout 이상 | [Origin settings](https://docs.aws.amazon.com/AmazonCloudFront/latest/DeveloperGuide/DownloadDistValuesOrigin.html) |
| Keep-alive timeout | 기본 5초. 설정 범위 1~300초 | 위 두 문서 |
| HTTP 요청 본문 최대 크기 | 64 GB | [Quotas](https://docs.aws.amazon.com/AmazonCloudFront/latest/DeveloperGuide/cloudfront-limits.html) |
| 요청 길이(경로·쿼리·헤더 포함, 본문 제외) | 32,768바이트(URL 8,192바이트) | [Quotas](https://docs.aws.amazon.com/AmazonCloudFront/latest/DeveloperGuide/cloudfront-limits.html) |

Response timeout은 CloudFront가 요청을 오리진에 넘긴 뒤 첫 응답이나 다음 패킷을 기다리는 최대 시간입니다.
`POST`, `PUT`, `PATCH`, `DELETE`, `OPTIONS` 요청이 이 시간을 넘기면 CloudFront는 재시도하지 않고 504로 끊습니다.
아카이브 가져오기(`POST /api/v1/w/{workspaceId}/archive/import`)나 큰 업로드 완료처럼 30초를 넘길 수 있는 요청을 처리하려면 response timeout을 늘리십시오.
업로드 본문을 전송하는 시간이 response timeout에 포함되는지는 공식 문서에서 확인하지 못했습니다(미확인). 큰 파일로 직접 시험하십시오.

### 3.5 AWS WAF rate-based rule 예시

아래 규칙은 같은 IP에서 5분 동안 로그인·가입 경로로 보내는 `POST` 요청이 20회를 넘으면 차단하는 예시입니다.
배포 환경에 맞게 한도·창·동작을 조정하고, `FVOCI_BASE_PATH`를 쓰면 `SearchString` 앞에 접두사를 붙이십시오.
적용 전 콘솔의 Rule JSON editor에서 구문을 검증하십시오.

```json
{
  "Name": "fvoci-login-rate",
  "Priority": 0,
  "Action": { "Block": {} },
  "VisibilityConfig": { "SampledRequestsEnabled": true, "CloudWatchMetricsEnabled": true, "MetricName": "fvoci-login-rate" },
  "Statement": { "RateBasedStatement": {
    "Limit": 20,
    "EvaluationWindowSec": 300,
    "AggregateKeyType": "IP",
    "ScopeDownStatement": { "AndStatement": { "Statements": [
      { "ByteMatchStatement": { "FieldToMatch": { "Method": {} }, "PositionalConstraint": "EXACTLY",
          "SearchString": "POST", "TextTransformations": [ { "Type": "NONE", "Priority": 0 } ] } },
      { "OrStatement": { "Statements": [
        { "ByteMatchStatement": { "FieldToMatch": { "UriPath": {} }, "PositionalConstraint": "EXACTLY",
            "SearchString": "/api/v1/login", "TextTransformations": [ { "Type": "NONE", "Priority": 0 } ] } },
        { "ByteMatchStatement": { "FieldToMatch": { "UriPath": {} }, "PositionalConstraint": "EXACTLY",
            "SearchString": "/api/v1/register", "TextTransformations": [ { "Type": "NONE", "Priority": 0 } ] } }
      ] } }
    ] } }
  } }
}
```

- `Limit` 최솟값은 10이며 `EvaluationWindowSec`는 60, 120, 300, 600 중 하나를 선택합니다([출처](https://docs.aws.amazon.com/waf/latest/developerguide/waf-rule-statement-type-rate-based-high-level-settings.html)).
- 초과 감지와 차단 적용 사이에는 보통 30초 미만(드물게 수 분)의 지연이 생깁니다([출처](https://docs.aws.amazon.com/waf/latest/developerguide/waf-rule-statement-type-rate-based-caveats.html)).
- `AWSManagedRulesCommonRuleSet`의 `SizeRestrictions_BODY` 규칙은 8 KB(8,192바이트) 초과 요청 본문을 차단합니다([출처](https://docs.aws.amazon.com/waf/latest/developerguide/aws-managed-rule-groups-baseline.html)). 제외 방법은 3.6절 5번에 적었습니다.

### 3.6 상용 조합: OCI ARM A1 오리진, Traefik v3(`:443`), CloudFront, R2

상용 경로는 뷰어 → CloudFront(TLS, AWS WAF) → OCI ARM A1 Traefik v3(`:443` 단일 포트) → `fvoci` → Cloudflare R2 순서입니다. Traefik은 `docker/compose.yaml --profile proxy`로 실행하거나, 호스트 공용 Traefik에 `docker/traefik/host-dynamic/fvoci.yaml`을 연결합니다. `fvoci`의 주소는 `127.0.0.1:8080` 또는 `edge` 네트워크의 `fvoci:8000`입니다.
`fvoci`가 파일 권한을 검사한 뒤 R2에서 읽어 반환하므로 R2 버킷은 공개하지 않습니다.
OCI·R2·CloudFront 주소 범위와 한도는 2026-11-29 공식 문서에서 확인했습니다.

배포 전 아래 다섯 단계를 차례대로 구성하십시오:

1. **CloudFront Response timeout을 `120`초로, 앞단 Traefik v3의 `readTimeout`을 `0s`(`idleTimeout: "180s"`)로 설정하십시오.** CloudFront `120`초는 할당량 상향 없이 지정할 수 있는 최댓값입니다. Traefik v3의 `respondingTimeouts.readTimeout`은 요청을 본문까지 읽는 시간을 제한합니다([출처](https://doc.traefik.io/traefik/reference/install-configuration/entrypoints/)). 기본값(`60s`)이나 고정 초(예: `630s`)를 두면 그보다 오래 걸리는 파일 업로드와 대용량 WebDAV `PUT`이 중간에 끊깁니다. `docker/traefik/traefik.yaml`과 `docker/compose.yaml --profile proxy`처럼 `readTimeout: "0s"`, `idleTimeout: "180s"`를 두고 `/api/v1/*`에는 `buffering` 미들웨어를 붙이지 마십시오. 경로별 시간·속도 제한은 `fvoci-server`가 맡습니다.

   파일 다운로드, 아카이브 내보내기, AI SSE처럼 응답이 오래 걸리는 요청은 `readTimeout`의 영향을 받지 않습니다. 이런 요청은 Traefik의 `writeTimeout`(기본값 `0s`, 제한 없음)과 CloudFront Response timeout이 제한합니다. `writeTimeout`은 기본값으로 두십시오. Response timeout은 다음 패킷을 기다리는 시간이므로, 서버가 15초마다 `: ping`을 보내는 AI SSE는 이 한도에 걸리지 않습니다.

   압축에는 `fvoci-compress`(`encodings: [zstd, br, gzip]`)를 적용하십시오. `includedContentTypes`는 텍스트·JSON·SVG만 포함하므로 `text/event-stream`과 바이너리는 자동으로 제외합니다. `/dav/`(WebDAV `GET`)와 `/api/geo/`(PMTiles)는 우선순위가 높은 별도 라우터(`fvoci-passthrough`)로 압축을 우회시키십시오. 이 설정은 `206 Partial Content` Range 응답의 `Content-Length`를 보존하고 Office·HWPX 재압축을 막습니다(`docker/traefik/dynamic/fvoci.yaml` 참고).
2. **Traefik `forwardedHeaders.trustedIPs`와 `FVOCI_TRUSTED_PROXIES`를 함께 맞추십시오.** AWS [`ip-ranges.json`](https://docs.aws.amazon.com/vpc/latest/userguide/aws-ip-ranges.html)의 `CLOUDFRONT_ORIGIN_FACING` 대역(2026-11-29 기준 IPv4 52개, IPv6 37개)을 Traefik `entryPoints.websecure.forwardedHeaders.trustedIPs`(`FVOCI_PROXY_TRUSTED_IPS`)에 등록하십시오. `FVOCI_TRUSTED_PROXIES`에는 `CLOUDFRONT_ORIGIN_FACING`과 `docker/compose.yaml`의 `edge` 네트워크 대역(또는 호스트 Traefik 루프백 주소)을 함께 적으십시오. AWS SNS 주제 `arn:aws:sns:us-east-1:806199016981:AmazonIpSpaceChanged`를 구독해 대역 변경 시 `FVOCI_PROXY_TRUSTED_IPS`, `FVOCI_TRUSTED_PROXIES`, 3번 방화벽 규칙을 함께 갱신하십시오([출처](https://docs.aws.amazon.com/vpc/latest/userguide/subscribe-notifications.html)).

   ```sh
   curl -s https://ip-ranges.amazonaws.com/ip-ranges.json | jq -r '
     [(.prefixes[] | select(.service == "CLOUDFRONT_ORIGIN_FACING") | .ip_prefix),
      (.ipv6_prefixes[] | select(.service == "CLOUDFRONT_ORIGIN_FACING") | .ipv6_prefix)] | join(",")'
   ```

3. **OCI NSG 또는 Security List로 오리진 직접 접근을 차단하고, 인증서 발급에 ACME DNS-01과 정확한 헤더 비밀값을 적용하십시오.** 인스턴스 VNIC 수신 규칙에는 2번의 `CLOUDFRONT_ORIGIN_FACING` 대역 TCP `443`만 여십시오. SSH는 관리 주소나 OCI Bastion에서만 허용하고 `0.0.0.0/0`의 80·443 포트는 열지 마십시오. NSG 한도(수신+송신 120개)를 넘지 않으려면 CloudFront Origin protocol policy를 `HTTPS only`로 두십시오([출처](https://docs.oracle.com/en-us/iaas/Content/Network/Concepts/securityrules.htm)).
   - **TLS 인증서 발급 방식 구분**: 공인 `:443` 호스트(직접 연결 Traefik 또는 Cloudflare DNS-only)에서는 기본 ACME TLS-ALPN-01(`tlsChallenge: {}`)이 포트 80 없이 `:443`만으로 발급·갱신됩니다. 반면 `:443`을 `CLOUDFRONT_ORIGIN_FACING`으로만 잠근 NSG 뒤에서는 Let's Encrypt 검증 서버가 `:443`에 닿지 못합니다. 이때는 갱신이 실패하고 CloudFront가 502를 반환합니다. 이 구성에서는 반드시 **ACME DNS-01**(`dnsChallenge`)으로 전환하십시오. Traefik은 정적 설정을 파일과 플래그 중 한 곳에서만 읽고, 파일이 있으면 플래그를 모두 무시합니다. 아래 둘 중 실제로 쓰는 쪽 하나만 고치십시오.

     **Compose 프로필 `proxy`(플래그)**: `docker/compose.yaml`은 플래그만 넘기고 `docker/traefik/traefik.yaml`을 마운트하지 않으므로, 그 파일을 고쳐도 바뀌는 것이 없습니다. 저장소 밖의 `override.yaml`에 아래를 넣고 `docker compose -f docker/compose.yaml -f override.yaml --profile proxy up -d proxy`로 띄우십시오. `override.yaml`의 `command`는 기본 `command`를 통째로 덮어쓰므로 전체를 적습니다. 기본값과 다른 점은 `tlschallenge=true`를 빼고 `dnschallenge` 두 줄을 넣은 것뿐입니다.

     ```yaml
     services:
       proxy:
         command:
           - --global.checknewversion=false
           - --global.sendanonymoususage=false
           - --log.level=ERROR
           - --entrypoints.websecure.address=:443
           - --entrypoints.websecure.transport.respondingtimeouts.readtimeout=0s
           - --entrypoints.websecure.transport.respondingtimeouts.idletimeout=180s
           - --entrypoints.websecure.http.sanitizepath=false
           - --entrypoints.websecure.http.tls.certresolver=letsencrypt
           - --entrypoints.websecure.forwardedheaders.trustedips=${FVOCI_PROXY_TRUSTED_IPS:-}
           - --entrypoints.ping.address=127.0.0.1:8082
           - --ping=true
           - --ping.entrypoint=ping
           - --certificatesresolvers.letsencrypt.acme.email=${FVOCI_ACME_EMAIL:-ops@example.com}
           - --certificatesresolvers.letsencrypt.acme.storage=/acme/acme.json
           - --certificatesresolvers.letsencrypt.acme.dnschallenge.provider=cloudflare   # 또는 route53
           - --certificatesresolvers.letsencrypt.acme.dnschallenge.resolvers=1.1.1.1:53,8.8.8.8:53
           - --certificatesresolvers.letsencrypt.acme.keytype=EC384
           - --certificatesresolvers.letsencrypt.acme.profile=tlsserver
           - --certificatesresolvers.letsencrypt.acme.certificatesduration=1080
           - --providers.file.directory=/etc/traefik/dynamic
           - --providers.file.watch=true
         environment:
           CF_DNS_API_TOKEN: ${CF_DNS_API_TOKEN:?}
     ```

     DNS 공급자 자격은 `docker/.env`에 적어 환경 변수로 넘깁니다. Cloudflare는 해당 영역의 `Zone:Read`와 `DNS:Edit` 권한만 준 API 토큰을 `CF_DNS_API_TOKEN`에 적습니다([출처](https://go-acme.github.io/lego/dns/cloudflare/)). Route 53은 `provider`를 `route53`으로 바꾸고 `CF_DNS_API_TOKEN` 줄 대신 `AWS_ACCESS_KEY_ID`, `AWS_SECRET_ACCESS_KEY`, `AWS_REGION`을 적습니다([출처](https://go-acme.github.io/lego/dns/route53/)). 이 서비스는 `read_only`와 `cap_drop: [ALL]`로 실행합니다. 따라서 Compose의 환경 변수 secret을 붙일 수 없고, 다른 사용자가 소유한 `0600` 파일도 읽지 못합니다.

     **파일 기반 Traefik(정적 YAML)**: `docker/traefik/traefik.yaml`의 사본에서 `certificatesResolvers`를 아래로 바꾸고 `/etc/traefik/traefik.yaml`에 읽기 전용으로 마운트하십시오. 플래그와 함께 `FVOCI_ACME_EMAIL`, `FVOCI_PROXY_TRUSTED_IPS`도 쓰이지 않으므로 `email`과 `forwardedHeaders.trustedIPs`를 이 파일에 직접 적으십시오. DNS 공급자 자격은 위와 같은 환경 변수로 넘기거나, Traefik이 읽을 수 있는 파일의 경로를 `CF_DNS_API_TOKEN_FILE`로 넘깁니다.

     ```yaml
     certificatesResolvers:
       letsencrypt:
         acme:
           email: "ops@example.com"
           storage: /acme/acme.json
           keyType: EC384
           profile: tlsserver
           certificatesDuration: 1080   # 시간 단위(45일)
           dnsChallenge:
             provider: cloudflare   # 또는 route53
             resolvers:
               - "1.1.1.1:53"
               - "8.8.8.8:53"
     ```

   - **정확한 사용자 정의 헤더 비밀값 검증**: 타 계정 배포의 WAF 우회를 막으려면 CloudFront 사용자 정의 헤더(예: `X-Origin-Verify`)에 32바이트 이상 비밀값을 넣으십시오. Traefik 라우터 규칙(`fvoci`와 `fvoci-passthrough` 모두)에서는 헤더 존재 여부가 아니라 **정확한 비밀값 일치**(`Header("X-Origin-Verify", "<exact-secret>")`)를 검사하게 하십시오(`docker/traefik/dynamic/fvoci.yaml` 참고, [출처](https://docs.aws.amazon.com/AmazonCloudFront/latest/DeveloperGuide/restrict-access-to-load-balancer.html)).
4. **R2 버킷을 비공개로 두고 오프사이트 백업과 7일 멀티파트 중단 규칙을 확인하십시오.** `fvoci`는 `FVOCI_FILE_STORAGE=s3`, `FVOCI_FILE_STORAGE_S3_ENDPOINT=<ACCOUNT_ID>.r2.cloudflarestorage.com`, `FVOCI_FILE_STORAGE_S3_HTTPS=true`, `FVOCI_FILE_STORAGE_S3_REGION=auto`와 단일 버킷 전용 R2 API 토큰으로 접속합니다. R2는 S3 버저닝을 지원하지 않으며([출처](https://developers.cloudflare.com/r2/api/s3/api/)) 접두어 전체 bucket lock은 `.fvoci-ready` 점검과 영구 삭제 정리를 막습니다([출처](https://developers.cloudflare.com/r2/buckets/bucket-locks/)). 아래 두 가지를 확인하십시오:
   - **오프사이트 사본**: 시점 복구용 객체 사본은 `docker/backup.sh --offsite`(`docker/offsite.sh files`)로 버전 관리가 켜진 다른 저장소(예: 다른 리전의 OCI Object Storage)에 남기십시오. 오프사이트 버킷에서 `files/` 아래 현재 객체는 만료하거나 덮어쓰지 않고, 이전 판(`previous-object-versions`)과 `backups/`만 DB 백업보다 오래(35일 이상) 보관하도록 수명 주기 규칙을 두십시오([출처](https://docs.oracle.com/en-us/iaas/Content/Object/Tasks/usinglifecyclepolicies.htm)).
   - **멀티파트 중단 규칙**: 서버는 시작 24시간이 지난 주인 없는 멀티파트 업로드를 중단합니다. 그 뒤의 안전망으로 R2 버킷의 7일 미완료 멀티파트 업로드 중단 규칙이 켜져 있어야 합니다. 읽기 전용 명령 한 번으로 확인하십시오(`wrangler r2 bucket lifecycle list "$BUCKET"`, 2026-12-08 확인). 규칙을 확인할 때 수명 주기 갱신(update/set) 명령을 실행하지 마십시오. 갱신 명령은 버킷의 기존 수명 주기 규칙 전체를 덮어씁니다.
5. **AWS WAF의 `SizeRestrictions_BODY`에서 `/api/` 경로를 제외하십시오.** 파일 업로드 조각(TUS `PATCH`, 10 MiB)뿐 아니라 카드·위키 본문 저장 요청(`max_request_bytes`, 기본 12 MiB)도 8 KB를 자주 넘습니다. Core rule set의 `SizeRestrictions_BODY` 동작을 `Count`로 재정의한 뒤, 그보다 큰 `Priority`에 아래 label 차단 규칙을 추가해 `/api/` 밖의 요청만 차단하십시오([출처](https://repost.aws/knowledge-center/waf-http-request-body-inspection)).

   ```json
   {
     "Name": "fvoci-body-size-outside-api",
     "Priority": 10,
     "Action": { "Block": {} },
     "VisibilityConfig": { "SampledRequestsEnabled": true, "CloudWatchMetricsEnabled": true, "MetricName": "fvoci-body-size-outside-api" },
     "Statement": { "AndStatement": { "Statements": [
       { "LabelMatchStatement": { "Scope": "LABEL", "Key": "awswaf:managed:aws:core-rule-set:SizeRestrictions_Body" } },
       { "NotStatement": { "Statement": { "ByteMatchStatement": { "FieldToMatch": { "UriPath": {} },
           "PositionalConstraint": "STARTS_WITH", "SearchString": "/api/",
           "TextTransformations": [ { "Type": "NONE", "Priority": 0 } ] } } } }
     ] } }
   }
   ```

   `/api/` 전체를 제외하는 위 규칙을 권장합니다. 업로드와 가져오기 경로만 제외하면 본문이 8 KB를 넘는 다른 요청이 403으로 막힙니다. 카드·위키 본문 저장, Zotero 라이브러리 동기화(`POST /api/v1/library/sync`, 최대 4 MiB), MCP 요청(`POST /api/v1/mcp`)이 여기에 해당합니다.
   그래도 범위를 좁혀야 하면 아래 세 정규식을 정규식 패턴 집합 하나에 넣으십시오. 그다음 `NotStatement` 내부를 그 집합을 참조하는 `RegexPatternSetReferenceStatement`로 바꾸십시오. AWS WAF의 정규식은 하나에 200자까지이므로 셋으로 나누었습니다([출처](https://docs.aws.amazon.com/waf/latest/developerguide/limits.html)).

   ```text
   ^/api/v1/w/[^/]+/(?:containers/[^/]+/files|uploads(?:/[^/]+)?|signed-uploads/[^/]+/commit|appearances/[^/]+/[^/]+/cover|catalogs/[^/]+/entries/[^/]+/cover)$
   ^/api/v1/w/[^/]+/(?:boards/(?:[^/]+/)?import-(?:spreadsheet|canvas)|boards/preview-spreadsheet|trips/(?:[^/]+/)?import-xlsx|wikis/[^/]+/pages/import|catalogs/import-places)$
   ^/api/v1/w/[^/]+/(?:reader/import-(?:opml|bookmarks)|library/import/bibliography|learning/fsrs/import/tsv|migrations/(?:inspect|commit))$
   ```

   - 첫째 줄은 파일 업로드와 커버 이미지입니다. 웹 앱은 `PATCH /uploads/{uploadId}`로 본문을 보내지만, 다른 TUS 클라이언트는 `POST /uploads`에 첫 바이트를 담을 수 있습니다.
   - `signed-uploads/{uploadId}/commit`은 서명 직접 업로드의 완료 요청입니다. 부분마다 ETag를 담으므로 파일이 약 2 GiB를 넘으면 본문이 8,192바이트를 넘습니다.
   - 둘째 줄과 셋째 줄은 가져오기입니다.

## 4. Cloudflare

### 4.1 Cache Rules

Cloudflare의 기본 캐시 동작은 다음과 같습니다([Default Cache Behavior](https://developers.cloudflare.com/cache/concepts/default-cache-behavior/), [Origin Cache Control](https://developers.cloudflare.com/cache/concepts/cache-control/), 2026-11-10 확인):

- 캐시 대상은 MIME 형식이 아니라 파일 확장자(`JS`, `CSS`, `PNG`, `SVG`, `WOFF2`, `PDF`, `ZIP` 등)로 결정합니다. HTML과 JSON은 기본으로 캐시하지 않으므로 `index.html`과 API JSON 응답은 규칙 없이도 캐시하지 않습니다.
- 응답의 `Cache-Control`이 `private`, `no-store`, `no-cache`, `max-age=0`이면 캐시하지 않습니다.
- Origin Cache Control은 Free, Pro, Business 플랜에서 기본 활성화 상태이며 오리진의 `Cache-Control` 지시문을 따릅니다.

첨부 파일 경로가 캐시 대상 확장자로 끝날 수 있으므로 아래 Cache Rules를 명시적으로 추가하십시오([Cache Rules settings](https://developers.cloudflare.com/cache/how-to/cache-rules/settings/), 2026-11-10 확인):

| 규칙 | 식(expression) | 설정 |
| --- | --- | --- |
| API·WebDAV·WebSocket 우회 | `starts_with(http.request.uri.path, "/api/") or starts_with(http.request.uri.path, "/dav/") or http.request.uri.path eq "/ws"` | Cache eligibility: **Bypass cache** (Cloudflare Cache Rules는 마지막에 일치한 규칙이 우선합니다. `map_tiles_public=true`로 `/api/geo/*`를 캐시하려면 `/api/geo/` Eligible 규칙을 이 우회 규칙 **뒤에** 두십시오.) |
| 정적 파일 | `starts_with(http.request.uri.path, "/static/")` | Cache eligibility: **Eligible for cache**. Edge TTL: **Use cache-control header if present, bypass cache if not**. Browser TTL: **Respect origin** |
| 벡터 지도 타일(운영자 통제 R2 사용자 지정 도메인 직접 서빙, **권장**) | `http.host eq "maps.fvoci.com"` | Worker 없이 운영자 소유 전용 R2 버킷 사용자 지정 도메인(`https://maps.fvoci.com`, 무중단 교체 시 버전 경로 `/v4` 권장)을 브라우저에 직접 연결합니다(`FVOCI_MAP_BASE_PATH="https://maps.fvoci.com"`, `FVOCI_MAP_TILES_STORAGE="none"`). 바이트 범위 요청이 개인 공간 여행 뷰포트를 드러내므로 제3자 타일 CDN을 지정하지 마십시오. 버킷 CORS에 앱 출처(`GET`/`HEAD`, `AllowedHeaders: ["Range", "If-None-Match", "If-Match"]`, **`ExposeHeaders: ["ETag", "Content-Length", "Content-Range", "Accept-Ranges"]`** — PMTiles 4.5.0의 ETag 교체 감지와 `416` 복구 필수)를 지정하고 무료 Cache Rules(**Eligible for cache**) 및 WAF 규칙으로 보호하십시오. Cloudflare Free/Pro 플랜은 512 MB 이하 객체만 엣지 캐시 대상이므로 글꼴·스프라이트는 엣지에서 캐시되고 512 MB 초과 `planet.pmtiles`는 R2에서 직접 서빙됩니다(송신 비용 `$0`, 미캐시 범위 읽기는 R2 Class B 연산 과금). 서버는 해당 단일 출처만 CSP `connect-src`에 자동 추가하고 웹은 `credentials: 'omit'`으로 요청하므로 CloudFront `/tiles/*` 송신과 Cloudflare Tunnel을 거치지 않습니다 |
| 벡터 지도 타일(`/tiles/*`, 동일 출처 Worker 서빙, 선택) | `starts_with(http.request.uri.path, "/tiles/")` | Cloudflare Worker/R2 바인딩으로 전용 **`fvoci-maps`** R2 버킷(`planet.pmtiles`, `fonts/`, `sprites/`)을 동일 출처로 서빙합니다. Cache eligibility: **Eligible for cache**, `Range` 바이트 캐시 유지. `FVOCI_MAP_BASE_PATH=/tiles`, `FVOCI_MAP_TILES_STORAGE=none` |

- Edge TTL과 Browser TTL에는 "Ignore cache-control header and use this TTL"이나 override를 쓰지 마십시오. `no-cache` 파일이 오래 남을 수 있습니다.
- 모든 경로를 캐시 대상으로 만드는 규칙을 추가할 때는 `/api/*`, `/dav/*`, `/ws` 우회 규칙이 계속 적용되는지 확인하십시오.
- **압축(Zstd, Brotli, Gzip)**: Cloudflare **Compression Rules**는 Zstandard(`zstd`), Brotli(`br`), Gzip(`gzip`) 세 방식을 모두 지원합니다. 오리진(`fvoci-server`·Traefik v3)이 `Content-Encoding`과 함께 압축 응답을 반환하면, 방문자가 해당 방식을 지원하고 응답을 바꾸는 기능이 꺼져 있을 때 Cloudflare는 오리진의 압축을 그대로 유지합니다([출처](https://developers.cloudflare.com/speed/optimization/content/compression/), 2026-11-10 확인).
- Cloudflare에는 CloudFront의 origin request policy에 해당하는 전달 설정이 없어 `Origin`, `X-Requested-With`, `Authorization`, 쿠키, 쿼리 문자열 전달을 위한 별도 규칙을 적지 않았습니다. 이 전달 동작은 벤더 문서에서 따로 확인하지 않았으므로(미확인) 5장의 4번 점검으로 확인하십시오. 요청 헤더를 지우는 Transform Rule을 쓰면 이 헤더들이 남는지 함께 확인하십시오.

### 4.2 WebSocket

출처는 Cloudflare [WebSockets](https://developers.cloudflare.com/network/websockets/) 문서(2026-11-10 확인)입니다.

- WebSocket은 모든 플랜에서 지원합니다. 대시보드 Network 페이지에서 **WebSockets** 토글이 켜져 있는지 확인하십시오(토글 기본값은 공식 문서에 명시되지 않음, 미확인).
- 양방향 데이터가 일정 시간 없으면 Cloudflare가 연결을 닫습니다. 유휴 시간 상한은 공개 문서에 적혀 있지 않아 확인하지 못했습니다(미확인). Enterprise는 담당 팀을 통해 값을 바꿀 수 있습니다. 서버의 `websocket_ping_seconds`(기본 30초)가 유지되도록 두십시오.
- Cloudflare 엣지 배포 시 가끔 생기는 WebSocket 재연결은 정상 동작입니다.

### 4.3 업로드 크기와 타임아웃

| 항목 | 값 | 출처 (2026-11-10 확인) |
| --- | --- | --- |
| 최대 업로드 크기(요청 본문) | Free 100 MB, Pro 100 MB, Business 200 MB, Enterprise 기본 500 MB(Network 페이지에서 최대 5 GB 조정). 초과 시 `413` | [Error 413](https://developers.cloudflare.com/support/troubleshooting/http-status-codes/4xx-client-error/error-413/), [Enterprise 기본값](https://developers.cloudflare.com/changelog/post/2026-09-04-enterprise-self-serve-upload-limits/) |
| Proxy Read Timeout | 125초. 초과 시 `524`. Enterprise만 최대 6,000초까지 조정 가능 | [Connection limits](https://developers.cloudflare.com/fundamentals/reference/connection-limits/), [Error 524](https://developers.cloudflare.com/support/troubleshooting/http-status-codes/cloudflare-5xx-errors/error-524/) |
| Proxy Write Timeout | 30초. 초과 시 `524`. 조정 불가 | 위 두 문서 |

웹 앱은 서버를 거치는 파일·아카이브 업로드를 10 MiB 조각(TUS `PATCH`)으로 나누어 보냅니다.
Cloudflare의 본문 한도는 요청마다 적용되므로 `max_file_bytes`와 `max_import_bytes`가 100 MB를 넘어도 업로드할 수 있습니다.
`file_storage_s3.public_url`을 설정한 서명 직접 업로드(S3/R2 10 MiB 멀티파트)는 브라우저가 버킷으로 직접 전송하므로 CDN 본문 한도를 거치지 않습니다.
WebDAV `PUT`과 파일 업로드 API는 파일 하나를 요청 하나로 받으므로 플랜의 본문 한도가 파일 전체에 적용됩니다.

업로드 완료나 아카이브 가져오기 처리가 125초를 넘기면 `524` 오류가 발생합니다.
`__Host-fvoci_session` 쿠키와 `Origin` 검사는 `server_url` 호스트에 묶이므로 특정 요청만 DNS-only 호스트로 분리할 수 없습니다.
125초 이상 처리가 필요하면 `server_url` 호스트 자체를 DNS-only(또는 앞단 Traefik `:443` 직접 연결)로 두거나 Enterprise에서 Proxy Read Timeout을 올리십시오.

### 4.4 Rate limiting rule 예시

아래 규칙은 배포 환경에 맞게 임계값과 동작을 조정해 쓰는 예시입니다.

| 항목 | 값 |
| --- | --- |
| When incoming requests match | `(http.request.uri.path in {"/api/v1/login" "/api/v1/register"} and http.request.method eq "POST")` |
| With the same characteristics | IP |
| When rate exceeds | Free: 5 requests / 10 seconds. Pro 이상 예: 10 requests / 1 minute |
| Then take action | Block |
| For duration | Free: 10 seconds. Pro 이상 예: 10 minutes |

플랜별 제약은 다음과 같습니다([Rate limiting rules](https://developers.cloudflare.com/waf/rate-limiting-rules/), 2026-11-10 확인):

| | Free | Pro | Business |
| --- | --- | --- | --- |
| 규칙 수 | 1 | 2 | 5 |
| 집계 기간 | 10초 | 최대 1분 | 최대 10분 |
| 차단 유지 시간 | 10초 | 최대 1시간 | 최대 1일 |
| 식에 쓸 수 있는 필드 | Path, Verified Bot | Host, URI, Path, Full URI, Query, Verified Bot | 앞의 항목 + Method, Source IP, User Agent |

- Free 플랜은 규칙이 하나뿐이며 10초 단위로만 집계하므로 느린 대입 공격은 서버의 로그인 제한으로 막습니다.
- 위 표로는 `http.request.method`를 Business 이상에서만 쓸 수 있으나, Cloudflare의 다른 [안내 문서](https://developers.cloudflare.com/use-cases/solutions/stop-account-takeover-attacks/)는 같은 식을 Free·Pro 플랜 절차에 적고 있습니다. 어느 쪽이 맞는지 확인하지 못했습니다(미확인). 대시보드가 식을 거절하면 `and http.request.method eq "POST"`를 빼십시오. 두 경로는 `POST`만 받습니다.
- Enterprise 한도는 계약에 따라 다르므로 표에서 뺐습니다.

## 5. 배포 확인

아래 명령에서 `BASE`는 공개 URL, `JAR`는 `curl` 쿠키 파일입니다.
보드, 파일, 버킷 이름은 실제 값으로 바꾸어 순서대로 실행하십시오.

```sh
BASE=https://boards.example.com
JAR=$(mktemp)

# 1. 해시가 있는 정적 파일(zstd, br, gzip 3종 압축 확인). 첫 명령은 두 번 실행합니다.
curl -sI -H 'Accept-Encoding: zstd, br, gzip' "$BASE/static/<해시가-있는-파일>.js"
curl -sI -H 'Accept-Encoding: br' "$BASE/static/<해시가-있는-파일>.js"
curl -sI -H 'Accept-Encoding: gzip' "$BASE/static/<해시가-있는-파일>.js"
#    기대값: 200, Cache-Control: public, max-age=31536000, immutable, Vary: Accept-Encoding
#    직접 Traefik/Cloudflare 엣지에서는 각각 Content-Encoding: zstd / br / gzip (CloudFront는 br / gzip)
#    두 번째 응답에 캐시 적중 헤더(CloudFront X-Cache, Cloudflare CF-Cache-Status) 확인
#    (헤더 이름과 값은 이번 벤더 문서 확인에서 미확인)

# 2. 해시가 없는 정적 파일
curl -sI "$BASE/static/<해시가-없는-파일>"
#    기대값: 200, Cache-Control: no-cache, ETag, Last-Modified

# 3. index.html (API도 정적 파일도 아닌 임의 경로)
curl -sI "$BASE/any/client/route"
#    기대값: 200, Content-Type: text/html, Cache-Control: no-cache, 캐시 적중 표시 없음

# 4. API 로그인 및 세션 쿠키 확인
#    기대값: 204, Set-Cookie(__Host-fvoci_session, Secure, HttpOnly, SameSite=Lax, Path=/)
curl -si -c "$JAR" -H 'X-Requested-With: XMLHttpRequest' -H 'Content-Type: application/json' \
  -d '{"username":"<name>","password":"<password>"}' "$BASE/api/v1/login"
curl -si -b "$JAR" "$BASE/api/v1/users/me"
#    기대값: 200, JSON, Cache-Control: no-store (401이면 Cookie 전달 누락)

# 5. X-Requested-With가 없는 쓰기 요청
curl -si -b "$JAR" -X POST "$BASE/api/v1/logout"
#    기대값: 403(csrf). 헤더를 달았는데도 403이면 헤더 제거(csrf) 또는 Origin 변조(foreign_origin)

# 6. 파일 Range 요청
curl -s -o /dev/null -D - -b "$JAR" \
  -H 'Range: bytes=0-99' "$BASE/api/v1/w/<workspace>/containers/<container>/files/<file>"
#    기대값: 206, Content-Range: bytes 0-99/<전체 크기>, Cache-Control: private, no-cache

# 7. WebSocket 핸드셰이크 (--max-time으로 연결 종료)
curl -si --http1.1 --max-time 5 -H 'Connection: Upgrade' -H 'Upgrade: websocket' \
  -H 'Sec-WebSocket-Version: 13' -H 'Sec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==' \
  -H "Origin: $BASE" -b "$JAR" "$BASE/ws"
#    기대값: HTTP/1.1 101 Switching Protocols (다른 Origin이면 403)
```

위 점검을 마친 뒤 아래 항목도 함께 확인하십시오:

- 웹 앱을 열어 둔 채 CDN 유휴 타임아웃보다 오래 기다린 뒤 다른 브라우저에서 보드를 수정해 실시간 반영을 확인하십시오.
- 한도에 가까운 파일을 UI에서 업로드해 실패 시 응답 헤더로 CDN 오류와 서버 오류를 구분하십시오.
- `POST /api/v1/login`을 임계값 이상 보내 rate limiting 동작을 확인하십시오. 서버 제한이 먼저 걸리면 `requestId`가 담긴 JSON 429와 `Retry-After`가 옵니다.
- 서버 요청 로그의 클라이언트 주소가 CDN 주소가 아니라 실제 클라이언트 주소인지 확인하십시오. CDN 주소로 보이면 `trusted_proxies`와 Traefik `forwardedHeaders.trustedIPs`를 수정하십시오.

CloudFront 뒤의 OCI 오리진(3.6절)과 Cloudflare R2를 쓰면 아래 점검도 실행하십시오.
`ORIGIN`은 CloudFront 오리진 도메인, `ORIGIN_IP`는 인스턴스 공인 IP, `ORIGIN_SECRET`은 `X-Origin-Verify` 비밀값, `BUCKET`은 R2 버킷 이름입니다.

```sh
# 8. 오리진 직접 접근 차단 확인 (CloudFront 밖 기기에서 실행, 기대값: 000 시간 초과)
curl -s -o /dev/null -w '%{http_code}\n' --max-time 10 -k "https://$ORIGIN_IP/api/v1/ping"
curl -s -o /dev/null -w '%{http_code}\n' --max-time 10 "http://$ORIGIN_IP/"

# 9. 사용자 정의 헤더 정확 일치 검증 (인스턴스 내부에서 실행: 헤더 누락·오값은 403/404, 정확한 비밀값만 200)
curl -s -o /dev/null -w '%{http_code}\n' --max-time 10 --resolve "$ORIGIN:443:127.0.0.1" "https://$ORIGIN/api/v1/ping"
curl -s -o /dev/null -w '%{http_code}\n' --max-time 10 --resolve "$ORIGIN:443:127.0.0.1" \
  -H 'X-Origin-Verify: wrong-value' "https://$ORIGIN/api/v1/ping"
curl -s -o /dev/null -w '%{http_code}\n' --max-time 10 --resolve "$ORIGIN:443:127.0.0.1" \
  -H "X-Origin-Verify: $ORIGIN_SECRET" "https://$ORIGIN/api/v1/ping"

# 10. 장시간 요청 타임아웃 확인: 큰 아카이브 가져오기가 30초(CloudFront 기본 Response timeout)에 504로 끊기지 않는지,
#     60초 넘게 걸리는 파일 업로드가 Traefik의 기본 readTimeout(60s)에 끊기지 않는지 확인

# 11. R2 버킷 비공개 확인 (대시보드에서 r2.dev 공개 주소와 사용자 지정 도메인이 모두 꺼져 있는지 확인하고,
#     S3 엔드포인트 및 설정된 공개 호스트명이 있다면 알려진 객체에 익명 요청 시 400·401·403인지 확인; 200이면 공개 상태)
curl -s -o /dev/null -w '%{http_code}\n' "https://<ACCOUNT_ID>.r2.cloudflarestorage.com/$BUCKET/"

# 12. R2 7일 미완료 멀티파트 업로드 중단 규칙 확인 (읽기 전용 명령 1회만 실행, update 명령 절대 금지)
wrangler r2 bucket lifecycle list "$BUCKET"
```

- 로그인 요청 로그 주소가 CloudFront 대역(`CLOUDFRONT_ORIGIN_FACING`)이나 `edge` 게이트웨이로 찍히면 `FVOCI_TRUSTED_PROXIES` 또는 Traefik `forwardedHeaders.trustedIPs` 설정을 고치십시오.
- 8 KB를 넘는 카드 본문을 `PATCH /api/v1/w/{workspaceId}/cards/{cardId}`로 저장했을 때 서버 JSON이 아닌 403이 오면 AWS WAF `SizeRestrictions_BODY` 예외 규칙을 확인하십시오.
- 서명 직접 업로드를 켜고 `max_file_bytes`를 3 GiB 이상으로 두었으면 3 GiB 파일 하나를 올려 보십시오. 마지막 완료 요청(`POST .../signed-uploads/{uploadId}/commit`)의 본문이 8,192바이트를 넘습니다. 이 요청만 403이면 같은 예외 규칙을 확인하십시오.
- `docker/backup.sh --offsite` 실행 뒤 `docker/offsite.sh fetch <이름>`으로 내려받아 다른 기기의 빈 설치에 `docker/restore.sh`로 복원하십시오. 누락 파일이 보고되면 `docker/offsite.sh restore-files` 실행 뒤 관리 소켓 `files/reconcile`로 대조하십시오.

## 6. 자주 생기는 문제

- **배포 뒤에도 이전 `index.html`이 나올 때**: `curl -sI`로 `Cache-Control: no-cache`와 캐시 적중 헤더(`X-Cache`, `CF-Cache-Status`, `Age`)를 확인하십시오. CloudFront 기본 동작의 Minimum TTL을 0으로 맞추거나 Cloudflare의 고정 Edge TTL 규칙을 제거한 뒤 한 번 무효화(invalidation/purge)하십시오. 해시가 있는 정적 파일은 이름이 바뀌므로 무효화할 필요가 없습니다.
- **WebSocket이 일정한 간격으로 끊길 때**: CloudFront에서 약 10분 간격이면 유휴 타임아웃입니다. 경로상 모든 로드 밸런서·프록시의 유휴 타임아웃보다 `websocket_ping_seconds`를 짧게 두십시오. 아예 열리지 않으면 `/ws`의 `Sec-WebSocket-*` 헤더 전달과 Cloudflare WebSockets 토글을 확인하십시오.
- **업로드가 413 또는 403으로 실패할 때**: Cloudflare의 413은 플랜 한도보다 큰 요청 하나(예: WebDAV `PUT`)가 주원인입니다. 서버 `max_file_bytes`와 중간 프록시 본문 한도도 확인하십시오. CloudFront + AWS WAF Core rule set 환경의 403은 `SizeRestrictions_BODY` 차단입니다. 큰 아카이브 가져오기의 504(CloudFront)나 524(Cloudflare)는 타임아웃 문제입니다.
- **로그인한 뒤 다시 로그인 화면으로 돌아갈 때**: 다음 항목을 순서대로 확인하십시오.
  1. `server_url`이 공개 URL과 일치하는지, `FVOCI_BASE_PATH`가 CDN 경로 패턴과 일치하는지 확인하십시오.
  2. 5장 4번 요청의 응답이 JSON인지 확인하십시오. HTML이면 `/api/*`가 기본 동작으로 가거나 Custom error response가 응답을 바꾸고 있습니다.
  3. CloudFront `/api/*` 동작에 origin request policy가 연결돼 있는지 확인하십시오. 빠지면 쿠키가 전달되지 않아 이후 조회가 401이 됩니다.
  4. 로그인 응답의 `Set-Cookie`에 `Domain`이 추가됐거나 `Path`가 `/`가 아닌지 확인하십시오. `server_url`이 `https`가 아니면 `__Host-`와 `Secure`가 붙지 않습니다.
  5. 로그인 요청 자체가 403이면 `Origin`이 `server_url`의 스킴·호스트·포트와 일치하는지 확인하십시오.
  6. 공유 링크만 실패하면 쿼리 문자열(`readToken`)이 오리진으로 전달되는지 확인하십시오.

## 7. 검증 범위

이 문서의 CDN 구성은 실제 CloudFront 배포나 Cloudflare zone을 종단 간 통과시켜 시험한 것은 아닙니다.
3.6절의 OCI 오리진·NSG·R2 구성도 실제 계정에서 시험하지 않았으며, `docker/offsite.sh`는 SeaweedFS 두 대 사이에서만 시험했습니다.
WAF와 rate limiting 규칙도 실제 계정에서 실행해 보지 않은 예시입니다.
서버 자동 테스트가 검증한 대상은 서버의 HTTP 헤더 동작뿐입니다.
벤더의 한도·기본값·정책은 바뀔 수 있으므로 적용 전에 각 출처 문서를 다시 확인하고 5장의 배포 확인 절차를 실제 환경에서 실행하십시오.
