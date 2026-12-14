use super::*;

fn default_tmp() -> PathBuf {
    PathBuf::from("./files/.tmp")
}

#[test]
fn map_base_path_accepts_same_origin_paths_and_explicit_https_or_loopback_urls() {
    let s3 = S3Config::default();
    let tmp = default_tmp();
    let default_plan = MapTilesSettings::default()
        .check(ServerScheme::Https, "local", "./files", &tmp, &s3)
        .expect("default");
    assert_eq!(default_plan.base_path, "/api/geo");
    assert_eq!(default_plan.connect_origin(), None);

    let tiles = MapTilesSettings {
        map_base_path: "/tiles/".to_owned(),
        ..MapTilesSettings::default()
    }
    .check(ServerScheme::Https, "local", "./files", &tmp, &s3)
    .expect("/tiles allowed");
    assert_eq!(tiles.base_path, "/tiles");
    assert_eq!(tiles.connect_origin(), None);
    assert!(tiles.basemap_available(), "/tiles assumes edge R2 routing");

    let disabled = MapTilesSettings {
        map_base_path: String::new(),
        ..MapTilesSettings::default()
    }
    .check(ServerScheme::Https, "local", "./files", &tmp, &s3)
    .expect("empty disables");
    assert_eq!(disabled.connect_origin(), None);
    assert!(!disabled.basemap_available());

    for (scheme, raw, want_base, want_origin) in [
        (
            ServerScheme::Https,
            "https://maps.fvoci.com",
            "https://maps.fvoci.com",
            "https://maps.fvoci.com",
        ),
        (
            ServerScheme::Https,
            "https://maps.fvoci.com/",
            "https://maps.fvoci.com",
            "https://maps.fvoci.com",
        ),
        (
            ServerScheme::Https,
            "https://maps.fvoci.com/v4/",
            "https://maps.fvoci.com/v4",
            "https://maps.fvoci.com",
        ),
        (
            ServerScheme::Https,
            "https://maps.fvoci.com:443/",
            "https://maps.fvoci.com",
            "https://maps.fvoci.com",
        ),
        (
            ServerScheme::Https,
            "https://maps.fvoci.com:8443/v4",
            "https://maps.fvoci.com:8443/v4",
            "https://maps.fvoci.com:8443",
        ),
        (
            ServerScheme::Http,
            "http://127.0.0.1:28170",
            "http://127.0.0.1:28170",
            "http://127.0.0.1:28170",
        ),
        (
            ServerScheme::Http,
            "http://localhost:28170/tiles/",
            "http://localhost:28170/tiles",
            "http://localhost:28170",
        ),
    ] {
        let plan = MapTilesSettings {
            map_base_path: raw.to_owned(),
            ..MapTilesSettings::default()
        }
        .check(scheme, "local", "./files", &tmp, &s3)
        .unwrap_or_else(|err| panic!("expected {raw:?} to be accepted: {err}"));
        assert_eq!(plan.base_path, want_base, "{raw}");
        assert_eq!(plan.connect_origin(), Some(want_origin), "{raw}");
        assert!(plan.basemap_available(), "{raw}");
    }
}

const INVALID_MAP_BASE_PATHS: &[(ServerScheme, &str, &str)] = &[
    (
        ServerScheme::Http,
        "//cdn.example.com/tiles",
        "protocol-relative",
    ),
    (ServerScheme::Http, "tiles", "same-origin path"),
    (
        ServerScheme::Http,
        "javascript:alert(1)",
        "same-origin path",
    ),
    (
        ServerScheme::Http,
        "data:text/plain,tiles",
        "same-origin path",
    ),
    (ServerScheme::Http, "/", "cannot be \"/\""),
    (ServerScheme::Http, "/tiles//", "empty path segments"),
    (ServerScheme::Http, "/tiles//v4", "empty path segments"),
    (
        ServerScheme::Http,
        "https://maps.fvoci.com//",
        "empty path segments",
    ),
    (
        ServerScheme::Http,
        "https://maps.fvoci.com/v4//x",
        "empty path segments",
    ),
    (ServerScheme::Http, "/tiles/../secret", "traversal"),
    (ServerScheme::Http, "/tiles/./v4", "traversal"),
    (ServerScheme::Http, "/tiles/%2e%2e/secret", "traversal"),
    (
        ServerScheme::Http,
        "https://maps.fvoci.com/../x",
        "traversal",
    ),
    (
        ServerScheme::Http,
        "https://maps.fvoci.com/v4/./x",
        "traversal",
    ),
    (
        ServerScheme::Http,
        "https://maps.fvoci.com/v4/%2e%2e",
        "traversal",
    ),
    (
        ServerScheme::Http,
        "https://maps.fvoci.com/v4/%2E%2E/x",
        "traversal",
    ),
    (ServerScheme::Http, "https:///tiles", "must name a host"),
    (
        ServerScheme::Http,
        "https:///maps.example.test",
        "must name a host",
    ),
    (ServerScheme::Http, "/tiles?foo=1", "forbidden character"),
    (ServerScheme::Http, "/tiles#frag", "forbidden character"),
    (
        ServerScheme::Http,
        "https://maps.fvoci.com?x=1",
        "forbidden character",
    ),
    (
        ServerScheme::Http,
        "https://maps.fvoci.com#frag",
        "forbidden character",
    ),
    (
        ServerScheme::Http,
        "https://maps.fvoci.com\\x",
        "forbidden character",
    ),
    (
        ServerScheme::Http,
        "https://maps.fvoci.com/a b",
        "forbidden character",
    ),
    (
        ServerScheme::Http,
        "http://remote.example.com",
        "must use https://",
    ),
    (
        ServerScheme::Http,
        "http://tiles.example.com/v4",
        "must use https://",
    ),
    (
        ServerScheme::Http,
        "http://127.0.0.2:28170",
        "must use https://",
    ),
    (
        ServerScheme::Http,
        "ftp://maps.fvoci.com",
        "must use https://",
    ),
    (
        ServerScheme::Https,
        "http://127.0.0.1:28170",
        "when server_url uses https://",
    ),
    (
        ServerScheme::Https,
        "http://localhost:28170/tiles",
        "when server_url uses https://",
    ),
    (ServerScheme::Http, "http://[::1]:28170", "IPv6 literal"),
    (ServerScheme::Https, "https://[::1]/tiles", "IPv6 literal"),
    (
        ServerScheme::Http,
        "https://user:pass@maps.fvoci.com",
        "must not contain credentials",
    ),
    (
        ServerScheme::Http,
        "https://@maps.fvoci.com",
        "must not contain credentials",
    ),
    (
        ServerScheme::Http,
        "https://*.fvoci.com",
        "Content-Security-Policy",
    ),
    (
        ServerScheme::Http,
        "https://maps_bad.fvoci.com",
        "Content-Security-Policy",
    ),
];

#[test]
fn map_base_path_rejects_invalid_values_with_specific_reasons() {
    let s3 = S3Config::default();
    let tmp = default_tmp();

    for &(scheme, bad, want_fragment) in INVALID_MAP_BASE_PATHS {
        let err = MapTilesSettings {
            map_base_path: bad.to_owned(),
            ..MapTilesSettings::default()
        }
        .check(scheme, "local", "./files", &tmp, &s3)
        .expect_err("must reject bad map_base_path");
        let msg = err.to_string();
        assert!(msg.contains("map_base_path"), "{bad}: {msg}");
        assert!(
            msg.contains(want_fragment),
            "{bad}: expected {want_fragment:?} in {msg:?}"
        );
    }
}

#[test]
fn map_base_path_redacts_raw_input_and_rejects_mismatched_storage() {
    let s3 = S3Config::default();
    let tmp = default_tmp();

    for (idx, candidate) in [
        "https://deploy:s3cr3t_tok@maps.fvoci.com",
        "https://maps.fvoci.com?sig=s3cr3t_q#s3cr3t_f",
        "https://maps.fvoci.com/s3cr3t_dir/%2e%2e",
        "http://s3cr3t-host.internal/tiles",
        "https://s3cr3t_bad.fvoci.com",
        "s3cr3t_relative",
    ]
    .into_iter()
    .enumerate()
    {
        let err = MapTilesSettings {
            map_base_path: candidate.to_owned(),
            ..MapTilesSettings::default()
        }
        .check(ServerScheme::Https, "local", "./files", &tmp, &s3)
        .expect_err("must reject invalid map_base_path");
        let msg = err.to_string();
        assert!(msg.contains("map_base_path"), "case #{idx}: {msg}");
        assert!(
            !msg.contains("s3cr3t"),
            "case #{idx}: error must never echo raw map_base_path: {msg}"
        );
    }

    // Non-default map_base_path combined with server storage must fail fast at startup.
    for (base, storage) in [
        ("/tiles", "local"),
        ("/tiles", "s3"),
        ("https://maps.fvoci.com", "local"),
        ("https://maps.fvoci.com", "s3"),
        ("", "local"),
    ] {
        let err = MapTilesSettings {
            map_base_path: base.to_owned(),
            map_tiles_storage: storage.to_owned(),
            map_tiles_path: "/var/tmp/fvoci-distinct-maps".to_owned(),
            map_tiles_s3_bucket: "fvoci-maps".to_owned(),
            ..MapTilesSettings::default()
        }
        .check(ServerScheme::Https, "local", "./files", &tmp, &s3)
        .expect_err("non-default base_path with server storage must be refused");
        assert!(
            err.to_string().contains("map_tiles_storage"),
            "{base}/{storage}: {err}"
        );
    }
}

#[test]
fn basemap_storage_must_be_isolated_from_org_file_storage() {
    let tmp = default_tmp();
    let org_s3 = S3Config {
        access_key_id: "org-key".to_owned(),
        secret_access_key: "org-secret".to_owned(),
        bucket: "fvoci-files".to_owned(),
        endpoint: "account.r2.cloudflarestorage.com".to_owned(),
        region: "auto".to_owned(),
        https: true,
        ..S3Config::default()
    };
    // Dedicated fvoci-maps bucket passes and inherits endpoint/region/credentials by default.
    let dedicated = MapTilesSettings {
        map_tiles_storage: "s3".to_owned(),
        map_tiles_s3_bucket: "fvoci-maps".to_owned(),
        ..MapTilesSettings::default()
    }
    .check(ServerScheme::Https, "s3", "./files", &tmp, &org_s3)
    .expect("dedicated bucket ok");
    assert!(dedicated.basemap_available());
    let MapTilesStorageKind::S3(resolved) = dedicated.storage else {
        panic!("expected S3");
    };
    assert_eq!(resolved.bucket, "fvoci-maps");
    assert_eq!(resolved.endpoint, "account.r2.cloudflarestorage.com");
    assert_eq!(resolved.region, "auto");
    assert_eq!(resolved.access_key_id, "org-key");
    assert_eq!(resolved.secret_access_key, "org-secret");

    // Dedicated least-privilege credentials override file_storage_s3 and stay hidden in Debug.
    let scoped_settings = MapTilesSettings {
        map_tiles_storage: "s3".to_owned(),
        map_tiles_s3_bucket: "fvoci-maps".to_owned(),
        map_tiles_s3_access_key_id: "maps-ro-key".to_owned(),
        map_tiles_s3_secret_access_key: "maps-ro-secret".to_owned(),
        ..MapTilesSettings::default()
    };
    let debug = format!("{scoped_settings:?}");
    assert!(!debug.contains("maps-ro-secret"), "secret hidden: {debug}");
    let scoped = scoped_settings
        .check(ServerScheme::Https, "s3", "./files", &tmp, &org_s3)
        .expect("scoped creds ok");
    let MapTilesStorageKind::S3(scoped_s3) = scoped.storage else {
        panic!("expected S3");
    };
    assert_eq!(scoped_s3.access_key_id, "maps-ro-key");
    assert_eq!(scoped_s3.secret_access_key, "maps-ro-secret");

    // Half-configured credentials are refused so key/secret pairs never cross buckets.
    let half = MapTilesSettings {
        map_tiles_storage: "s3".to_owned(),
        map_tiles_s3_bucket: "fvoci-maps".to_owned(),
        map_tiles_s3_access_key_id: "maps-only-id".to_owned(),
        ..MapTilesSettings::default()
    }
    .check(ServerScheme::Https, "s3", "./files", &tmp, &org_s3)
    .expect_err("half-configured credentials refused");
    assert!(half.to_string().contains("map_tiles_s3_access_key_id"));

    // Same bucket without disjoint prefixes is refused, including default AWS endpoint aliasing.
    let overlap = MapTilesSettings {
        map_tiles_storage: "s3".to_owned(),
        map_tiles_s3_bucket: "fvoci-files".to_owned(),
        ..MapTilesSettings::default()
    }
    .check(ServerScheme::Https, "s3", "./files", &tmp, &org_s3)
    .expect_err("overlapping S3 bucket refused");
    assert!(overlap.to_string().contains("separate"));

    let aws_org = S3Config {
        bucket: "shared-bucket".to_owned(),
        region: "ap-northeast-2".to_owned(),
        endpoint: String::new(),
        https: true,
        key_prefix: "org//files".to_owned(),
        ..S3Config::default()
    };
    let aws_alias_overlap = MapTilesSettings {
        map_tiles_storage: "s3".to_owned(),
        map_tiles_s3_bucket: "shared-bucket".to_owned(),
        map_tiles_s3_endpoint: "s3.ap-northeast-2.amazonaws.com:443".to_owned(),
        map_tiles_s3_key_prefix: "org/files/maps".to_owned(),
        ..MapTilesSettings::default()
    }
    .check(ServerScheme::Https, "s3", "./files", &tmp, &aws_org)
    .expect_err("AWS default endpoint alias overlap refused");
    assert!(aws_alias_overlap.to_string().contains("separate"));

    // Malformed S3 prefix with internal empty segment is refused.
    let bad_prefix = MapTilesSettings {
        map_tiles_storage: "s3".to_owned(),
        map_tiles_s3_bucket: "fvoci-maps".to_owned(),
        map_tiles_s3_key_prefix: "a//b".to_owned(),
        ..MapTilesSettings::default()
    }
    .check(ServerScheme::Https, "s3", "./files", &tmp, &org_s3)
    .expect_err("empty segment prefix refused");
    assert!(bad_prefix.to_string().contains("map_tiles_s3_key_prefix"));
}

#[test]
fn local_basemap_storage_rejects_org_files_and_tmp_overlap() {
    let tmp = default_tmp();
    let org_s3 = S3Config::default();

    // Local basemap inside org file_storage_path is refused even when file_storage is "s3".
    for mode in ["local", "s3"] {
        let nested_local = MapTilesSettings {
            map_tiles_storage: "local".to_owned(),
            map_tiles_path: "./files/maps".to_owned(),
            ..MapTilesSettings::default()
        }
        .check(ServerScheme::Https, mode, "./files", &tmp, &org_s3)
        .expect_err("nested local path refused");
        assert!(
            nested_local.to_string().contains("isolated"),
            "{mode}: {nested_local}"
        );
    }

    // Local basemap overlapping tmp_dir uploads/exports is refused even under s3 file_storage.
    let custom_tmp = PathBuf::from("/var/tmp/fvoci-custom-tmp");
    for overlapping in [
        "/var/tmp/fvoci-custom-tmp",
        "/var/tmp/fvoci-custom-tmp/uploads",
        "/var/tmp/fvoci-custom-tmp/exports/maps",
    ] {
        let err = MapTilesSettings {
            map_tiles_storage: "local".to_owned(),
            map_tiles_path: overlapping.to_owned(),
            ..MapTilesSettings::default()
        }
        .check(
            ServerScheme::Https,
            "s3",
            "/var/tmp/fvoci-other-files",
            &custom_tmp,
            &org_s3,
        )
        .expect_err("tmp overlap refused");
        assert!(err.to_string().contains("isolated"), "{overlapping}: {err}");
    }
}

#[cfg(unix)]
#[test]
fn local_path_overlap_resolves_symlinks_and_relative_paths() {
    let root = std::env::temp_dir().join(format!("fvoci-map-iso-{}", fvoci_model::new_id()));
    let real_files = root.join("real-files");
    let symlink_alias = root.join("files-link");
    let separate_tmp = root.join("tmp");
    std::fs::create_dir_all(&real_files).expect("create real files dir");
    std::os::unix::fs::symlink(&real_files, &symlink_alias).expect("create symlink");

    let err = MapTilesSettings {
        map_tiles_storage: "local".to_owned(),
        map_tiles_path: symlink_alias.join("maps").to_string_lossy().into_owned(),
        ..MapTilesSettings::default()
    }
    .check(
        ServerScheme::Https,
        "local",
        &real_files.to_string_lossy(),
        &separate_tmp,
        &S3Config::default(),
    )
    .expect_err("symlink into file_storage_path must be refused");
    assert!(err.to_string().contains("isolated"), "{err}");

    if let Err(error) = std::fs::remove_dir_all(&root) {
        panic!("failed to remove temp dir {}: {error}", root.display());
    }
}
