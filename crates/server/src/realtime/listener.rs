//! One connection as the hub knows it: its queue, its session, and what it may read.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, OnceLock};

use bytes::Bytes;
use fvoci_model::LoginOrigin;
use tokio::sync::mpsc;
use tokio_util::sync::CancellationToken;

use crate::app::{SessionKept, SessionMade};
use crate::auth::limiter::AddressKey;
use crate::metrics::Disconnect;

use super::presence;

#[derive(Debug)]
pub(super) struct Listener {
    /// The user of the session the handshake came with; empty for a connection without
    /// one, which stays so: no message signs a connection in.
    pub(super) user_id: String,
    /// The session the handshake came with; empty for a connection without one.
    pub(super) session_id: String,
    /// Where that session came from when it was made through a provider; `None` for a
    /// password, and without a session.
    pub(super) login: Option<LoginOrigin>,
    /// How that session was made, and what it confirmed at the handshake or since, as
    /// the rule of which session opens what reads it: `None` for a connection without a
    /// session.
    pub(super) making: Option<SessionKept>,
    /// The token the session is looked up by while the connection lasts
    /// (`Hub::session_ends`); `None` for a connection without a session.
    pub(super) token: Option<Arc<SessionToken>>,
    /// Where the connection comes from, as readers by a public link are counted
    /// (`readers.rs`); `None` through the administration socket.
    pub(super) address: Option<AddressKey>,
    pub(super) outbox: mpsc::Sender<Bytes>,
    /// Cancelled when the hub gives the connection up; ends its reading side.
    pub(super) closed: CancellationToken,
    /// Why the hub gave the connection up, set before `closed` is cancelled.
    pub(super) closed_because: Arc<OnceLock<Disconnect>>,
    pub(super) workspaces: Vec<String>,
    pub(super) workspace_roles: HashMap<String, fvoci_model::WorkspaceRole>,
    pub(super) blocks: Vec<String>,
    /// The shared boards whose read token this connection subscribed to blocks with.
    /// When such a board stops being shared under that token, they stop being followed.
    pub(super) shared_containers: Vec<ReadPermit>,
    pub(super) presence: presence::State,
}

/// The token a connection's session is found under now: the one of its handshake,
/// until the session goes on under another and its connections with it.
pub(super) struct SessionToken(Mutex<String>);

impl SessionToken {
    /// The token of a handshake, for the connection and for the hub that hands it the
    /// next one.
    pub(super) fn shared(token: String) -> Arc<Self> {
        Arc::new(Self(Mutex::new(token)))
    }

    /// The token as it is now.
    pub(super) fn current(&self) -> String {
        self.0.lock().expect("the session token's lock").clone()
    }

    pub(super) fn replace(&self, token: &str) {
        token.clone_into(&mut self.0.lock().expect("the session token's lock"));
    }
}

impl std::fmt::Debug for SessionToken {
    /// Leaves out the token.
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SessionToken").finish_non_exhaustive()
    }
}

/// A shared board followed by its read token: the workspace and the blocks the
/// connection named, which it is told of when the token stops opening the board.
#[derive(Clone)]
pub(super) struct ReadPermit {
    pub(super) container: String,
    pub(super) token: String,
    pub(super) workspace: String,
    pub(super) blocks: Vec<String>,
}

impl std::fmt::Debug for ReadPermit {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ReadPermit")
            .field("container", &self.container)
            .field("workspace", &self.workspace)
            .field("blocks", &self.blocks)
            .finish_non_exhaustive()
    }
}

impl Listener {
    /// How the connection's session was made, and what it has confirmed by now; `None`
    /// for an anonymous connection without a session.
    pub(super) fn made(&self) -> Option<SessionMade> {
        self.making.as_ref().map(SessionKept::made)
    }

    /// Gives the connection up, for `reason`; the first reason given is the one counted.
    pub(super) fn close(&self, reason: Disconnect) {
        let _ = self.closed_because.set(reason);
        self.closed.cancel();
    }
}
