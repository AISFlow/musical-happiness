use super::*;

#[test]
fn a_reply_is_its_status_its_location_and_its_body() {
    let reply = Reply::parse(
        "HTTP/1.1 303 See Other\r\nLocation: http://localhost:1/x?a=b\r\nSet-Cookie: s=1\r\n\r\nbody",
    )
    .expect("a redirect");
    assert_eq!(reply.status, 303);
    assert_eq!(reply.location.as_deref(), Some("http://localhost:1/x?a=b"));
    assert_eq!(reply.body, "body");
    let bare = Reply::parse("HTTP/1.1 204 No Content").expect("no body, and trimmed");
    assert_eq!((bare.status, bare.body.as_str()), (204, ""));
    assert!(Reply::parse("garbage").is_err(), "no status line");
}

#[test]
fn a_problem_is_known_by_its_status_and_reason() {
    let problem = || {
        Reply::parse(
            "HTTP/1.1 401 Unauthorized\r\n\r\n{\"type\":\"/problems/sso-required\",\"reason\":\"sso_required\"}",
        )
        .expect("a problem")
    };
    assert!(
        problem()
            .expect_problem(401, "sso_required", "a request")
            .is_ok()
    );
    assert!(problem().expect_problem(401, "other", "a request").is_err());
    assert!(
        problem()
            .expect_problem(409, "sso_required", "a request")
            .is_err()
    );
    assert!(problem().expect(200, "a request").is_err());
}

#[test]
fn a_query_is_read_and_one_member_is_replaced_in_place() {
    let url = "http://h/cb?state=a%20b&iss=https%3A%2F%2Fidp.test%2Frealms%2Fr&code=x%2By";
    assert_eq!(parameter(url, "state").as_deref(), Some("a b"));
    assert_eq!(
        parameter(url, "iss").as_deref(),
        Some("https://idp.test/realms/r")
    );
    assert_eq!(parameter(url, "code").as_deref(), Some("x+y"));
    assert_eq!(parameter(url, "missing"), None);
    let tampered = with_parameter(url, "iss", "https://evil.test");
    assert_eq!(
        tampered,
        "http://h/cb?state=a%20b&iss=https%3A%2F%2Fevil.test&code=x%2By"
    );
    assert_eq!(
        with_parameter("http://h/cb", "iss", "a b"),
        "http://h/cb?iss=a%20b"
    );
}

#[test]
fn the_cookies_of_a_jar_are_found_by_name_even_when_they_are_http_only() {
    let jar = "# Netscape HTTP Cookie File\n\n#HttpOnly_localhost\tFALSE\t/\tFALSE\t0\tfvoci_oidc\tsecret\nlocalhost\tFALSE\t/\tFALSE\t0\tother\tvalue\n";
    let names: Vec<&str> = cookie_names(jar).collect();
    assert_eq!(names, ["fvoci_oidc", "other"]);
    assert_eq!(cookie_names("").count(), 0);
    assert_eq!(cookie_names("# only a comment\n").count(), 0);
}

#[test]
fn a_member_is_taken_out_of_a_query_and_the_others_stay_as_written() {
    let url = "http://h/cb?state=a%20b&iss=https%3A%2F%2Fidp.test&code=x";
    assert_eq!(
        without_parameter(url, "iss"),
        "http://h/cb?state=a%20b&code=x"
    );
    assert_eq!(without_parameter("http://h/cb?iss=a", "iss"), "http://h/cb");
    assert_eq!(without_parameter("http://h/cb", "iss"), "http://h/cb");
    assert_eq!(without_parameter(url, "missing"), url);
}

#[test]
fn a_copy_has_the_cookies_of_the_moment_and_goes_its_own_way() {
    use std::os::unix::fs::DirBuilderExt as _;

    let directory = std::env::temp_dir().join(format!("fvoci-xtask-copy-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&directory);
    std::fs::DirBuilder::new()
        .mode(0o700)
        .create(&directory)
        .expect("a private temp root");
    let work = Work::new(&directory).expect("a folder for the step");
    let route = Route::new(PathBuf::from("/none/ca.pem"), 1);
    let browser = Browser::new(&work, "first", "http://localhost:1", &route).expect("a jar");
    std::fs::write(&browser.jar, "localhost\tFALSE\t/\tFALSE\t0\tcookie\tone\n").expect("a cookie");
    let copy = browser.copy(&work, "second").expect("a copy");
    assert_eq!(
        std::fs::read_to_string(&copy.jar).expect("the copy's jar"),
        std::fs::read_to_string(&browser.jar).expect("the first jar")
    );
    std::fs::write(&browser.jar, "").expect("the first browser loses its cookies");
    assert!(
        std::fs::read_to_string(&copy.jar)
            .expect("the copy's jar")
            .contains("cookie"),
        "the copy keeps what the first browser lost"
    );
    drop(work);
    assert!(
        !directory.join("oidc").exists(),
        "the step's folder is gone with it"
    );
    let _ = std::fs::remove_dir_all(&directory);
}

#[test]
fn a_form_value_round_trips_and_a_plus_is_a_space() {
    for text in ["plain", "a b&c=d", "한국어", "x+y/z~"] {
        assert_eq!(form_decoded(&form_encoded(text)), text);
    }
    assert_eq!(form_decoded("a+b%2Bc"), "a b+c");
    assert_eq!(form_decoded("100%"), "100%", "a stray percent stays");
}

#[test]
fn the_login_form_of_a_page_is_found_with_its_ampersands_read() {
    let page = r#"<form id="kc-form-login" onsubmit="x" action="https://h:1/realms/r/login-actions/authenticate?session_code=a&amp;execution=b" method="post">"#;
    assert_eq!(
        form_action(page).as_deref(),
        Some("https://h:1/realms/r/login-actions/authenticate?session_code=a&execution=b")
    );
    assert_eq!(form_action("<html>no form</html>"), None);
}
