//! What a client asks of a test server: its WebSocket connections, and the requests of the API
//! by their methods, with the few a test begins with.

use fvoci_model::{Container, ContainerMember, LoginRequest, User};
use reqwest::{Method, StatusCode};
use serde::Serialize;
use tokio_tungstenite::MaybeTlsStream;

use super::response::LED_TO;
use super::{ApiResponse, Carrier, Client, SESSION_COOKIE, TEST_WORKSPACE_ID, WebSocket};

impl Client {
    /// Opens a websocket connection as this client: the handshake carries the token as
    /// this client presents it, and an `Origin` header if it is a browser's.
    pub(crate) async fn connect_websocket(&self) -> WebSocket {
        let headers: Vec<(&str, String)> = match self.carrier {
            Carrier::Bearer => Vec::new(),
            // A browser names the page's origin; the test servers take localhost:8000
            // for their own address.
            Carrier::Cookie => vec![("Origin", "http://localhost:8000".to_owned())],
        };
        self.try_connect_websocket(&headers)
            .await
            .expect("the websocket endpoint accepts the connection")
    }

    /// Tries to open a websocket connection as this client, with further headers on the
    /// handshake. The error is the status the handshake was refused with.
    pub(crate) async fn try_connect_websocket(
        &self,
        headers: &[(&str, String)],
    ) -> Result<WebSocket, StatusCode> {
        use tokio_tungstenite::tungstenite::Error;
        use tokio_tungstenite::tungstenite::client::IntoClientRequest as _;
        use tokio_tungstenite::tungstenite::http::{HeaderName, HeaderValue};

        let mut request = self
            .websocket_url()
            .into_client_request()
            .expect("the websocket address is a URL");
        let mut add = |name: &str, value: &str| {
            request.headers_mut().insert(
                HeaderName::from_bytes(name.as_bytes()).expect("a header name"),
                HeaderValue::from_str(value).expect("a header value"),
            );
        };
        if !self.token.is_empty() {
            match self.carrier {
                Carrier::Bearer => add("Authorization", &format!("Bearer {}", self.token)),
                Carrier::Cookie => add("Cookie", &format!("{SESSION_COOKIE}={}", self.token)),
            }
        }
        for (name, value) in headers {
            add(name, value);
        }
        match tokio_tungstenite::connect_async(request).await {
            Ok((stream, _)) => Ok(stream),
            Err(Error::Http(response)) => {
                Err(StatusCode::from_u16(response.status().as_u16()).expect("a status code"))
            }
            Err(other) => panic!("the websocket handshake failed without an answer: {other}"),
        }
    }

    /// Opens a websocket connection as this client, with a bearer token, whose
    /// socket takes `bytes` of what is sent to it before it is read: for a
    /// connection that does not read, of which the system would hold megabytes
    /// otherwise.
    pub(crate) async fn connect_websocket_receiving(&self, bytes: u32) -> WebSocket {
        use tokio_tungstenite::tungstenite::client::IntoClientRequest as _;
        use tokio_tungstenite::tungstenite::http::HeaderValue;

        let mut request = self
            .websocket_url()
            .into_client_request()
            .expect("the websocket address is a URL");
        let bearer = HeaderValue::from_str(&format!("Bearer {}", self.token)).expect("a token");
        request.headers_mut().insert("Authorization", bearer);
        let address = request
            .uri()
            .authority()
            .expect("the address names a host")
            .as_str()
            .parse()
            .expect("the test servers are reached by address");
        let socket = tokio::net::TcpSocket::new_v4().expect("a socket");
        socket
            .set_recv_buffer_size(bytes)
            .expect("the socket's buffer is set");
        let stream = socket.connect(address).await.expect("the server listens");
        let (stream, _) = tokio_tungstenite::client_async(request, MaybeTlsStream::Plain(stream))
            .await
            .expect("the websocket endpoint accepts the connection");
        stream
    }

    /// Sends a request and reads the whole answer.
    pub(crate) async fn send(request: reqwest::RequestBuilder) -> ApiResponse {
        let (client, request) = request.build_split();
        let request = request.expect("the request is well formed");
        let (method, mut path) = (request.method().clone(), request.url().path().to_owned());
        let answered = client.execute(request).await;
        let response = answered.expect("the server answers");
        let answered_at = response.url().path();
        if answered_at != path {
            path = format!("{path}{LED_TO}{answered_at}");
        }
        let status = response.status();
        let headers = response.headers().clone();
        let body = response
            .bytes()
            .await
            .expect("the answer has a body")
            .to_vec();
        ApiResponse {
            method,
            path,
            status,
            headers,
            body,
        }
    }

    pub(crate) async fn get(&self, path: &str) -> ApiResponse {
        Self::send(self.request(Method::GET, path)).await
    }

    pub(crate) async fn delete(&self, path: &str) -> ApiResponse {
        Self::send(self.request(Method::DELETE, path)).await
    }

    pub(crate) async fn delete_json(&self, path: &str, body: &impl Serialize) -> ApiResponse {
        Self::send(self.request(Method::DELETE, path).json(body)).await
    }

    pub(crate) async fn post(&self, path: &str, body: &impl Serialize) -> ApiResponse {
        Self::send(self.request(Method::POST, path).json(body)).await
    }

    /// A `POST` without a body.
    pub(crate) async fn post_empty(&self, path: &str) -> ApiResponse {
        Self::send(self.request(Method::POST, path)).await
    }

    pub(crate) async fn put(&self, path: &str, body: &impl Serialize) -> ApiResponse {
        Self::send(self.request(Method::PUT, path).json(body)).await
    }

    pub(crate) async fn patch(&self, path: &str, body: &impl Serialize) -> ApiResponse {
        Self::send(self.request(Method::PATCH, path).json(body)).await
    }

    /// A request whose body is sent as given, for malformed input.
    pub(crate) async fn send_raw_body(
        &self,
        method: Method,
        path: &str,
        body: &str,
    ) -> ApiResponse {
        Self::send(self.request(method, path).body(body.to_owned())).await
    }

    /// `Login`: signs in by the account's email address and keeps the session token.
    pub(crate) async fn login(&mut self, email: &str, password: &str) -> ApiResponse {
        let request = LoginRequest {
            email: email.to_owned(),
            password: password.to_owned(),
        };
        let response = self.post("/login", &request).await;
        if response.status == StatusCode::NO_CONTENT {
            self.token = response
                .session_cookie()
                .expect("a login answers with the session cookie");
        }
        response
    }

    /// `GetMe`.
    pub(crate) async fn me(&self) -> User {
        self.get("/users/me").await.ok_json()
    }

    /// Creates a board with the given fields as this client's user.
    pub(crate) async fn create_board(&self, board: &Container) -> ApiResponse {
        self.post(&format!("/w/{}/boards", board.workspace_id), board)
            .await
    }

    /// `AddMemberToBoard` on a board of the test workspace (`TEST_WORKSPACE_ID`).
    pub(crate) async fn add_member(&self, member: &ContainerMember) -> ApiResponse {
        self.add_member_in(TEST_WORKSPACE_ID, member).await
    }

    /// `AddMemberToBoard` on a board of the workspace.
    pub(crate) async fn add_member_in(
        &self,
        workspace_id: &str,
        member: &ContainerMember,
    ) -> ApiResponse {
        self.post(
            &format!(
                "/w/{workspace_id}/containers/{}/members",
                member.container_id
            ),
            member,
        )
        .await
    }
}
