//! The requests the backend makes itself: lists, completions, their errors.

use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};

use super::*;

#[test]
fn truncate_error_body_respects_utf8_char_boundaries() {
    let mut body = "a".repeat(199);
    body.push_str("게이트웨이 오류");
    let truncated = truncate_error_body(&body);
    assert_eq!(truncated.len(), 199, "splits before multi-byte char at 200");
    assert!(truncated.bytes().all(|b| b == b'a'));

    let short = "게이트웨이";
    assert_eq!(truncate_error_body(short), short);

    let mut fits_first_char = "b".repeat(197);
    fits_first_char.push_str("게이트웨이 오류");
    let truncated_fit = truncate_error_body(&fits_first_char);
    assert_eq!(truncated_fit.len(), 200);
    assert!(truncated_fit.ends_with('게'));
}

#[tokio::test]
async fn fetch_page_error_with_multibyte_body_at_byte_200_does_not_panic() {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .expect("bind local listener");
    let addr = listener.local_addr().expect("local addr");
    let mut body = "x".repeat(199);
    body.push_str("게이트웨이 오류");
    let response = format!(
        "HTTP/1.1 502 Bad Gateway\r\nContent-Type: text/plain; charset=utf-8\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    );
    let server = tokio::spawn(async move {
        let (mut stream, _) = listener.accept().await.expect("accept");
        let mut buf = [0_u8; 1024];
        let _ = stream.read(&mut buf).await;
        stream
            .write_all(response.as_bytes())
            .await
            .expect("write response");
    });
    let config = S3Config {
        endpoint: addr.to_string(),
        bucket: "test-bucket".to_owned(),
        https: false,
        ..S3Config::default()
    };
    let client =
        BucketRequests::new(&config, reach_of(&config), String::new(), None).expect("client");
    let err = client
        .list_all()
        .await
        .expect_err("502 response must error cleanly without panicking");
    let msg = err.to_string();
    assert!(msg.contains("502"), "expected status in error: {msg}");
    assert!(msg.contains(&"x".repeat(199)), "expected prefix in error");
    server.await.expect("server task");
}

#[test]
fn debug_redacts_secret_access_key() {
    let secret = "SUPER_SECRET_S3_KEY_VALUE";
    let config = S3Config {
        endpoint: "127.0.0.1:9000".to_owned(),
        bucket: "test-bucket".to_owned(),
        access_key_id: "AKIA_PUBLIC_ID".to_owned(),
        secret_access_key: secret.to_owned(),
        ..S3Config::default()
    };
    let credentials: AwsCredentialProvider = std::sync::Arc::new(
        object_store::StaticCredentialProvider::new(object_store::aws::AwsCredential {
            key_id: config.access_key_id.clone(),
            secret_key: secret.to_owned(),
            token: None,
        }),
    );
    let client = BucketRequests::new(
        &config,
        reach_of(&config),
        "pfx".to_owned(),
        Some(credentials),
    )
    .expect("client");
    let formatted = format!("{client:?}");
    assert!(
        formatted.contains("<hidden>"),
        "expected redacted placeholder: {formatted}"
    );
    assert!(
        !formatted.contains(secret),
        "secret_access_key leaked in Debug output: {formatted}"
    );
}

/// Where requests go for `config`, an S3-compatible server addressed by path.
fn reach_of(config: &S3Config) -> Reach {
    Reach {
        region: "us-east-1".to_owned(),
        base_url: format!("http://{}/{}", config.endpoint, config.bucket),
    }
}

#[test]
fn a_refused_signature_names_no_key_or_signed_text_in_the_error() {
    let refused = "<?xml version=\"1.0\"?><Error><Code>SignatureDoesNotMatch</Code>\
        <Message>The request signature we calculated does not match</Message>\
        <AWSAccessKeyId>AKIDEXAMPLE</AWSAccessKeyId><StringToSign>AWS4-HMAC-SHA256\
        </StringToSign><SignatureProvided>0123abcd</SignatureProvided></Error>";
    let said = bucket_said(refused);
    assert_eq!(
        said,
        "SignatureDoesNotMatch: The request signature we calculated does not match"
    );
    assert_eq!(bucket_said("Bad Gateway"), "Bad Gateway");
}
