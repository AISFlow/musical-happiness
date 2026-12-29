//! Making what runs in a container ready for the tests: PostgreSQL with the role the tests
//! connect as, and the bucket of the object store.

use std::io::{Read as _, Write as _};
use std::net::{Ipv4Addr, SocketAddr, TcpStream};
use std::time::Duration;

use anyhow::{Context as _, Result, bail};

use super::{
    CONNECT_TIMEOUT, Container, POSTGRES_DATABASE, POSTGRES_MAX_CONNECTIONS, POSTGRES_PASSWORD,
    POSTGRES_TEST_ROLE, POSTGRES_USER, POSTGRES_WITHOUT_DURABILITY, S3_BUCKET, Uses, docker,
    wait_until,
};
use crate::steps::{capture, say};

/// Makes sure PostgreSQL runs and accepts connections. Returns the URLs for the tests:
/// of the role they connect as, and of the superuser.
///
/// # Errors
///
/// Fails if docker is missing, the container cannot be started, or the database does
/// not accept connections in time.
pub(crate) fn prepare_postgres(uses: &mut Uses) -> Result<PostgresUrls> {
    let container = Container::postgres()?;
    container.ensure_running(uses)?;
    wait_until(&container.name, || postgres_ready(&container))?;
    {
        // One run at a time: two that alter the role at once fail ("tuple concurrently
        // updated").
        let _setup = uses.lock_setup(&container.name)?;
        docker(&[
            "exec",
            &container.name,
            "psql",
            "--username",
            POSTGRES_USER,
            "--dbname",
            POSTGRES_DATABASE,
            "--set",
            "ON_ERROR_STOP=1",
            "--quiet",
            "--command",
            &test_role_statements(),
        ])
        .with_context(|| format!("making the role {POSTGRES_TEST_ROLE} in {}", container.name))?;
        allow_connections(&container)?;
    }
    say(&format!(
        "    {}: accepting connections on port {}, the tests connect as {POSTGRES_TEST_ROLE}",
        container.name, container.host_port
    ));
    Ok(PostgresUrls {
        tests: container.postgres_url(),
        superuser: container.postgres_superuser_url(),
    })
}

/// Gives a container made before them [`POSTGRES_WITHOUT_DURABILITY`], and raises the
/// connections it takes to [`POSTGRES_MAX_CONNECTIONS`], which needs a restart of the
/// server in it. That happens once to a container: other test runs that use it at that
/// moment lose their connections.
fn allow_connections(container: &Container) -> Result<()> {
    let psql = |command: &str| {
        capture(
            "docker",
            &[
                "exec",
                &container.name,
                "psql",
                "--username",
                POSTGRES_USER,
                "--dbname",
                POSTGRES_DATABASE,
                "--no-align",
                "--tuples-only",
                "--command",
                command,
            ],
        )
    };
    // A container made before it took the settings without durability takes them
    // here: the server reads them again without a restart.
    if psql("SHOW fsync")?.output.trim() == "on" {
        for setting in POSTGRES_WITHOUT_DURABILITY {
            let (name, value) = setting.split_once('=').unwrap_or((setting, ""));
            let altered = psql(&format!("ALTER SYSTEM SET {name} = {value}"))?;
            if !altered.succeeded {
                bail!("setting {setting} in {}: {}", container.name, altered.error);
            }
        }
        psql("SELECT pg_reload_conf()")?;
    }
    let shown = psql("SHOW max_connections")?;
    let now: u32 =
        shown.output.trim().parse().with_context(|| {
            format!("reading max_connections of {}: {:?}", container.name, shown)
        })?;
    if now >= POSTGRES_MAX_CONNECTIONS {
        return Ok(());
    }
    say(&format!(
        "    {}: takes {now} connections; restarting it to take {POSTGRES_MAX_CONNECTIONS}",
        container.name
    ));
    let altered = psql(&format!(
        "ALTER SYSTEM SET max_connections = {POSTGRES_MAX_CONNECTIONS}"
    ))?;
    if !altered.succeeded {
        bail!(
            "raising max_connections of {}: {}",
            container.name,
            altered.error
        );
    }
    docker(&["restart", &container.name])?;
    wait_until(&container.name, || postgres_ready(container))
}

/// Whether PostgreSQL in the container accepts connections over TCP: while the image
/// initializes a new database it answers on the socket only, and restarts once more
/// before it is ready.
fn postgres_ready(container: &Container) -> Result<()> {
    docker(&[
        "exec",
        &container.name,
        "pg_isready",
        "--host",
        "127.0.0.1",
        "--username",
        POSTGRES_USER,
        "--dbname",
        POSTGRES_DATABASE,
    ])
}

/// The PostgreSQL URLs the tests are given.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct PostgresUrls {
    /// Of the role the tests connect as, which the policies hold.
    pub(crate) tests: String,
    /// Of a superuser, for the tests of what the server makes of such a role.
    pub(crate) superuser: String,
}

/// The statements that make [`POSTGRES_TEST_ROLE`] what the tests need, whether it is
/// there already or not: a role that logs in, is no superuser and is held by row-level
/// security, as the server's role is. It owns nothing: every test database is a copy of
/// a template the superuser migrates, whose tables the superuser owns and lets the role
/// use.
pub(super) fn test_role_statements() -> String {
    format!(
        "DO $$ BEGIN CREATE ROLE {POSTGRES_TEST_ROLE}; \
         EXCEPTION WHEN duplicate_object THEN NULL; END $$; \
         ALTER ROLE {POSTGRES_TEST_ROLE} LOGIN NOSUPERUSER NOBYPASSRLS NOCREATEDB \
         NOCREATEROLE PASSWORD '{POSTGRES_PASSWORD}';"
    )
}

/// Makes sure the object store runs and has the test bucket. Returns the endpoint and
/// the bucket for the tests.
///
/// # Errors
///
/// Fails if docker is missing, the container cannot be started, or the bucket cannot be
/// created in time.
pub(crate) fn prepare_object_store(uses: &mut Uses) -> Result<(String, &'static str)> {
    let container = Container::object_store()?;
    container.ensure_running(uses)?;
    wait_until(&container.name, || {
        create_bucket(container.host_port, S3_BUCKET)
    })?;
    say(&format!(
        "    {}: bucket {S3_BUCKET} is there, port {}",
        container.name, container.host_port
    ));
    Ok((container.s3_endpoint(), S3_BUCKET))
}

/// Creates a bucket with a plain `PUT /<bucket>`; an existing bucket is fine.
fn create_bucket(port: u16, bucket: &str) -> Result<()> {
    // With a limit: on some machines a connection to a closed loopback port hangs
    // instead of being refused, and one hanging probe would outlast the whole wait.
    let address = SocketAddr::from((Ipv4Addr::LOCALHOST, port));
    let mut stream = TcpStream::connect_timeout(&address, CONNECT_TIMEOUT)
        .with_context(|| format!("connecting to port {port}"))?;
    stream.set_read_timeout(Some(Duration::from_secs(10)))?;
    stream.set_write_timeout(Some(Duration::from_secs(10)))?;
    write!(
        stream,
        "PUT /{bucket} HTTP/1.1\r\nHost: localhost:{port}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
    )?;
    let mut reply = String::new();
    // The status line is all that matters; a reset after it is no failure.
    let _ = stream.read_to_string(&mut reply);
    let status = status_code(&reply)
        .with_context(|| format!("the bucket request got no HTTP answer: {reply:?}"))?;
    // 409: the bucket exists already.
    if status == 200 || status == 409 {
        Ok(())
    } else {
        bail!("creating the bucket {bucket} answered {status}")
    }
}

/// The status code of an HTTP/1.1 response.
pub(super) fn status_code(response: &str) -> Option<u16> {
    let mut parts = response.lines().next()?.split_whitespace();
    if !parts.next()?.starts_with("HTTP/") {
        return None;
    }
    parts.next()?.parse().ok()
}
