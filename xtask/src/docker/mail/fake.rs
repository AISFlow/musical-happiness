//! The fake provider: a container in fvoci's network namespace that takes what fvoci
//! sends and keeps each request for the step to read.

use std::time::{Duration, Instant};

use anyhow::{Result, bail, ensure};

use super::super::Trial;
use super::FAKE_PORT;
use crate::steps::{capture, interrupted};

/// How long a reset link may take to reach the fake provider.
const ARRIVE_WITHIN: Duration = Duration::from_secs(60);

/// The fake provider: answers every request as each provider takes a message, and
/// appends each request, head and body, to `/tmp/requests`. It never prints a request.
const FAKE: &str = r#"
use IO::Socket::INET;
my $server = IO::Socket::INET->new(LocalAddr => "127.0.0.1", LocalPort => $ARGV[0],
    Listen => 8, ReuseAddr => 1) or die "fake provider: $!\n";
$| = 1;
print "listening\n";
my $answer = '{"success":true,"errors":[],"messages":[],"result":{"delivered":[],"permanent_bounces":[],"queued":[]},"MessageId":"fake"}';
while (my $client = $server->accept) {
    my $head = "";
    while (my $line = <$client>) { $head .= $line; last if $line eq "\r\n"; }
    my ($length) = $head =~ /^content-length:\s*(\d+)/mi;
    my $body = "";
    read($client, $body, $length // 0);
    open(my $file, ">>", "/tmp/requests") or die "fake provider: $!\n";
    print $file $head, $body, "\n=====\n";
    close $file;
    print $client "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: "
        . length($answer) . "\r\nConnection: close\r\n\r\n" . $answer;
    close $client;
}
"#;

/// The label of the fake provider's container, valued with the trial's project.
const FAKE_LABEL: &str = "fvoci-smoke-fake";

/// The fake provider's container, removed when this is dropped.
pub(super) struct Fake<'a> {
    trial: &'a Trial,
    name: String,
}

impl<'a> Fake<'a> {
    /// Starts the fake provider in fvoci's network namespace, as nobody, and waits
    /// until it listens.
    pub(super) fn start(trial: &'a Trial) -> Result<Self> {
        let fvoci = trial.compose(&["ps", "--quiet", "fvoci"])?;
        ensure!(
            fvoci.succeeded && !fvoci.output.is_empty(),
            "no running fvoci"
        );
        let fake = Fake {
            trial,
            name: fake_name(trial),
        };
        let network = format!("container:{}", fvoci.output);
        let port = FAKE_PORT.to_string();
        let label = format!("{FAKE_LABEL}={}", trial.project);
        let started = capture(
            "docker",
            &[
                "run",
                "--detach",
                "--rm",
                "--name",
                &fake.name,
                "--network",
                &network,
                "--label",
                &label,
                "--user",
                "65534:65534",
                // Over the image's volume, which `docker rm` would otherwise leave as an
                // anonymous volume of no project.
                "--mount",
                "type=tmpfs,destination=/var/lib/postgresql",
                "--entrypoint",
                "perl",
                crate::containers::POSTGRES_IMAGE,
                "-e",
                FAKE,
                &port,
            ],
        )?;
        ensure!(
            started.succeeded,
            "the fake provider did not start: {}",
            started.error
        );
        let mounts = capture(
            "docker",
            &[
                "inspect",
                "--format",
                "{{range .Mounts}}{{.Type}} {{end}}",
                &fake.name,
            ],
        )?;
        ensure!(
            mounts.succeeded,
            "the fake provider's mounts could not be read: {}",
            mounts.error
        );
        ensure!(
            !mounts.output.contains("volume"),
            "the fake provider has a volume, which its removal would leave: {}",
            mounts.output
        );
        let since = Instant::now();
        loop {
            let logs = capture("docker", &["logs", &fake.name])?;
            if logs.output.contains("listening") {
                return Ok(fake);
            }
            if since.elapsed() > Duration::from_secs(30) || interrupted() {
                bail!("the fake provider does not listen: {}", logs.error);
            }
            std::thread::sleep(Duration::from_millis(200));
        }
    }

    /// The first request the fake provider was sent, once there is one.
    pub(super) fn request(&self) -> Result<String> {
        let since = Instant::now();
        loop {
            let requests = capture("docker", &["exec", &self.name, "cat", "/tmp/requests"])?;
            if requests.succeeded
                && let Some((first, _)) = requests.output.split_once("\n=====")
            {
                return Ok(first.to_owned());
            }
            if since.elapsed() > ARRIVE_WITHIN || interrupted() {
                bail!("no message reached the fake provider within {ARRIVE_WITHIN:?}");
            }
            std::thread::sleep(Duration::from_millis(500));
        }
    }
}

impl Drop for Fake<'_> {
    fn drop(&mut self) {
        // A container that stays is found by the take-down's look for leftovers.
        let _ = remove_fake(self.trial);
    }
}

fn fake_name(trial: &Trial) -> String {
    format!("{}-fake-mail", trial.project)
}

/// Removes the fake provider's container, if there is one: before fvoci's own goes.
///
/// # Errors
///
/// Fails if a container of the trial's fake provider is left.
pub(in crate::docker) fn remove_fake(trial: &Trial) -> Result<()> {
    let _ = capture("docker", &["rm", "--force", "--volumes", &fake_name(trial)]);
    let label = format!("label={FAKE_LABEL}={}", trial.project);
    let left = capture(
        "docker",
        &["container", "ls", "--all", "--quiet", "--filter", &label],
    )?;
    ensure!(
        left.succeeded && left.output.is_empty(),
        "the fake mail provider's container is left: {} {}",
        left.output,
        left.error
    );
    Ok(())
}
