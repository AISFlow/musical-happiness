//! How a test server ends: stopped where it refused to serve, killed and started again on
//! the data it had, stopped with its data kept, and torn down.

use fvoci_server::Server;
use fvoci_server::app::App;
use tokio::sync::oneshot;

use super::{Client, KeptData, TestServer};

impl TestServer {
    /// Stops the server, removes its database and files, and returns how serving ended.
    /// For servers that are expected to refuse to serve.
    pub(crate) async fn stop(self) -> anyhow::Result<()> {
        let _ = self.shutdown.send(());
        let served = self.serving.await.expect("the server task does not panic");
        self.database.remove().await;
        let _ = std::fs::remove_dir_all(&self.directory);
        served
    }

    /// Stops the server as a server that is killed stops, past what it does when it
    /// is asked to stop (`abandon`, which is given the application), and starts another
    /// on the same database and files, with the clients signed in as they were.
    pub(crate) async fn killed_and_started_again(self, abandon: impl AsyncFnOnce(&App)) -> Self {
        abandon(&self.app).await;
        let _ = self.shutdown.send(());
        self.serving
            .await
            .expect("the server task does not panic")
            .expect("the server stops");
        let server = Server::new((*self.config).clone(), &self.base_path)
            .await
            .expect("the server starts again");
        let app = server.app().scoped(self.app.store().tenant());
        app.sweep_by_hand();
        let listener = tokio::net::TcpListener::bind(("127.0.0.1", 0))
            .await
            .expect("a local port is free");
        let address = listener.local_addr().expect("the listener has an address");
        let (shutdown, stopped) = oneshot::channel::<()>();
        let serving = tokio::spawn(server.serve(listener, async move {
            let _ = stopped.await;
        }));
        let base_url = format!("http://{address}{}", self.base_path);
        let again = |client: &Client| Client {
            base_url: base_url.clone(),
            ..client.clone()
        };
        Self {
            app,
            metrics_address: None,
            client: again(&self.client),
            client2: again(&self.client2),
            base_url: base_url.clone(),
            stranger: self.stranger,
            shutdown,
            serving,
            database: self.database,
            directory: self.directory,
            config: self.config,
            base_path: self.base_path,
        }
    }

    /// Stops the server cleanly, and keeps its database and files for another server
    /// to start on.
    pub(crate) async fn stop_keeping_data(self) -> KeptData {
        let _ = self.shutdown.send(());
        self.serving
            .await
            .expect("the server task does not panic")
            .expect("the server stops cleanly");
        KeptData {
            database: self.database,
            directory: self.directory,
        }
    }

    /// Stops the server and removes its temporary database and files.
    pub(crate) async fn teardown(self) {
        let _ = self.shutdown.send(());
        self.serving
            .await
            .expect("the server task does not panic")
            .expect("the server stops cleanly");
        self.database.remove().await;
        let _ = std::fs::remove_dir_all(&self.directory);
    }
}
