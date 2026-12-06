use std::time::Duration;

use super::*;

/// The depth of `method` on a collection, where the rules are.
fn depth(method: Method, value: &str) -> Result<Depth, HeaderError> {
    Depth::for_method(method, ResourceKind::Collection, Some(value.as_bytes()))
}

#[test]
fn a_missing_depth_is_infinity_which_propfind_refuses_with_its_precondition() {
    for method in [Method::Copy, Method::Move, Method::Delete, Method::Lock] {
        assert_eq!(
            Depth::for_method(method, ResourceKind::Collection, None),
            Ok(Depth::Infinity),
            "{method}"
        );
    }
    let refused = Depth::for_method(Method::Propfind, ResourceKind::Collection, None);
    assert_eq!(refused, Err(HeaderError::InfinitePropfind));
    let error = refused.expect_err("refused above");
    assert_eq!(error.status(), Status::Forbidden);
    assert_eq!(
        error.precondition(),
        Some(Precondition::PropfindFiniteDepth)
    );
    assert_eq!(
        depth(Method::Propfind, "infinity"),
        Err(HeaderError::InfinitePropfind)
    );
}

#[test]
fn each_method_takes_the_depths_of_its_section() {
    let cases = [
        (Method::Propfind, "0", Some(Depth::Zero)),
        (Method::Propfind, "1", Some(Depth::One)),
        (Method::Copy, "0", Some(Depth::Zero)),
        (Method::Copy, "1", None),
        (Method::Copy, "Infinity", Some(Depth::Infinity)),
        (Method::Lock, "0", Some(Depth::Zero)),
        (Method::Lock, "1", None),
        (Method::Lock, "infinity", Some(Depth::Infinity)),
        (Method::Move, "0", None),
        (Method::Move, "infinity", Some(Depth::Infinity)),
        (Method::Delete, "1", None),
        (Method::Delete, " infinity ", Some(Depth::Infinity)),
    ];
    for (method, value, want) in cases {
        let got = depth(method, value);
        match want {
            Some(want) => assert_eq!(got, Ok(want), "{method} {value:?}"),
            None => assert!(
                matches!(got, Err(HeaderError::DepthNotAllowed { method: m, .. }) if m == method),
                "{method} {value:?}: {got:?}"
            ),
        }
    }
}

#[test]
fn below_a_resource_that_is_no_collection_there_is_nothing() {
    let file = |method, value: Option<&str>| {
        Depth::for_method(method, ResourceKind::Resource, value.map(str::as_bytes))
    };
    for method in [Method::Propfind, Method::Copy, Method::Move, Method::Delete] {
        for value in [None, Some("0"), Some("1"), Some("infinity")] {
            assert_eq!(file(method, value), Ok(Depth::Zero), "{method} {value:?}");
        }
        assert_eq!(
            file(method, Some("2")),
            Err(HeaderError::Malformed(Header::Depth)),
            "{method}"
        );
    }
    assert_eq!(file(Method::Lock, None), Ok(Depth::Infinity));
    assert_eq!(file(Method::Lock, Some("0")), Ok(Depth::Zero));
    assert!(matches!(
        file(Method::Lock, Some("1")),
        Err(HeaderError::DepthNotAllowed { .. })
    ));
}

#[test]
fn a_depth_that_is_no_depth_is_malformed() {
    for value in ["", "2", "-1", "infinite", "0 1", "00"] {
        assert_eq!(
            depth(Method::Copy, value),
            Err(HeaderError::Malformed(Header::Depth)),
            "{value:?}"
        );
    }
}

#[test]
fn methods_without_a_depth_act_on_the_resource_alone() {
    for method in [Method::Get, Method::Put, Method::Proppatch, Method::Mkcol] {
        assert_eq!(depth(method, "infinity"), Ok(Depth::Zero), "{method}");
        assert_eq!(depth(method, "bogus"), Ok(Depth::Zero), "{method}");
    }
}

#[test]
fn overwrite_is_t_unless_it_says_f() {
    assert_eq!(Overwrite::from_header(None), Ok(Overwrite::Allowed));
    assert_eq!(Overwrite::from_header(Some(b"T")), Ok(Overwrite::Allowed));
    assert_eq!(
        Overwrite::from_header(Some(b" f")),
        Ok(Overwrite::Forbidden)
    );
    for value in [&b""[..], b"true", b"FT", b"0"] {
        assert_eq!(
            Overwrite::from_header(Some(value)),
            Err(HeaderError::Malformed(Header::Overwrite)),
            "{value:?}"
        );
    }
}

#[test]
fn the_first_timeout_is_granted_up_to_the_ceiling() {
    let ceiling = Duration::from_secs(3600);
    let cases: [(Option<&str>, u64); 6] = [
        (None, 3600),
        (Some("Infinite, Second-4100000000"), 3600),
        (Some("Second-60"), 60),
        (Some("second-60, Infinite"), 60),
        (Some("Second-99999999999999999999"), 3600),
        (Some(" , Second-5,"), 5),
    ];
    for (value, seconds) in cases {
        let timeout = Timeout::from_header(value.map(str::as_bytes)).expect("a timeout");
        assert_eq!(
            timeout.grant(ceiling),
            Duration::from_secs(seconds),
            "{value:?}"
        );
    }
    assert_eq!(
        Timeout::from_header(Some(b"Second-99999999999")),
        Ok(Timeout::Seconds(u32::MAX))
    );
}

#[test]
fn a_timeout_list_with_one_bad_entry_is_malformed() {
    for value in [
        "",
        ",",
        "Second-",
        "Second-1x",
        "Second- 1",
        "Seconds-1",
        "Infinite, 5",
    ] {
        assert_eq!(
            Timeout::from_header(Some(value.as_bytes())),
            Err(HeaderError::Malformed(Header::Timeout)),
            "{value:?}"
        );
    }
}
