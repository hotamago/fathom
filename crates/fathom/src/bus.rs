//! The D-Bus side: see `docs/DBUS.md`.

use std::collections::{HashMap, HashSet};
use std::sync::mpsc::Sender;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use anyhow::Context;
use futures_util::StreamExt;
use tokio::sync::{mpsc, oneshot};
use zbus::message::Header;
use zbus::{Connection, fdo, interface};

use crate::station::{Call, Event};

pub const NAME: &str = "io.github.hotamago.Fathom";
pub const PATH: &str = "/io/github/hotamago/Fathom";
pub const INTERFACE: &str = "io.github.hotamago.Fathom1";

/// Leave the bus when nobody has been subscribed for this long.
const LINGER: Duration = Duration::from_secs(120);
const CHECK: Duration = Duration::from_secs(10);
/// Longer than any read can block the station.
const PATIENCE: Duration = Duration::from_secs(8);

type Description = (String, String, String, String, String, String, f64, f64, f64);

struct Fathom {
    calls: Sender<Call>,
    /// Clients whose departure is being watched.
    watched: Arc<Mutex<HashSet<String>>>,
}

impl Fathom {
    async fn ask<T>(&self, call: impl FnOnce(oneshot::Sender<T>) -> Call) -> fdo::Result<T> {
        ask(&self.calls, call)
            .await
            .ok_or_else(|| fdo::Error::Failed("the reading thread does not answer".into()))
    }
}

async fn ask<T>(calls: &Sender<Call>, call: impl FnOnce(oneshot::Sender<T>) -> Call) -> Option<T> {
    let (reply, answer) = oneshot::channel();
    calls.send(call(reply)).ok()?;
    tokio::time::timeout(PATIENCE, answer).await.ok()?.ok()
}

fn caller(header: &Header<'_>) -> fdo::Result<String> {
    header.sender().map(ToString::to_string).ok_or_else(|| fdo::Error::Failed("no sender".into()))
}

#[interface(name = "io.github.hotamago.Fathom1")]
impl Fathom {
    async fn get_catalog(&self) -> fdo::Result<(u32, Vec<Description>, HashMap<String, String>)> {
        let catalog = self.ask(Call::Catalog).await?;
        let metrics = catalog.metrics.into_iter().map(|m| {
            let (group, kind) = (m.group.as_str().to_owned(), m.kind.as_str().to_owned());
            (m.id, group, kind, m.label, m.device, m.source, m.max, m.warn, m.crit)
        });
        Ok((catalog.generation, metrics.collect(), catalog.info))
    }

    async fn subscribe(
        &self,
        metrics: Vec<String>,
        interval_ms: u32,
        #[zbus(header)] header: Header<'_>,
        #[zbus(connection)] connection: &Connection,
    ) -> fdo::Result<u32> {
        let client = caller(&header)?;
        let new = self.watched.lock().unwrap_or_else(PoisonError::into_inner).insert(client.clone());
        if new {
            let (connection, calls, watched) = (connection.clone(), self.calls.clone(), self.watched.clone());
            let client = client.clone();
            tokio::spawn(async move {
                if let Err(error) = wait_until_gone(&connection, &client).await {
                    tracing::warn!(%error, client, "cannot watch a client, ending its subscription");
                }
                watched.lock().unwrap_or_else(PoisonError::into_inner).remove(&client);
                let _ = calls.send(Call::Unsubscribe { client });
            });
        }
        self.ask(|reply| Call::Subscribe { client, metrics, interval_ms, reply }).await
    }

    async fn unsubscribe(&self, #[zbus(header)] header: Header<'_>) -> fdo::Result<()> {
        let client = caller(&header)?;
        self.calls
            .send(Call::Unsubscribe { client })
            .map_err(|_| fdo::Error::Failed("the reading thread is gone".into()))
    }

    async fn get_history(
        &self,
        metrics: Vec<String>,
        step_ms: u32,
        count: u32,
    ) -> fdo::Result<HashMap<String, Vec<f64>>> {
        self.ask(|reply| Call::History { metrics, step_ms, count, reply }).await
    }

    #[zbus(property(emits_changed_signal = "const"))]
    fn version(&self) -> &str {
        env!("CARGO_PKG_VERSION")
    }

    #[zbus(property(emits_changed_signal = "false"))]
    async fn slow(&self) -> fdo::Result<Vec<String>> {
        self.ask(Call::Slow).await
    }

    #[zbus(signal)]
    async fn frame(
        emitter: &zbus::object_server::SignalEmitter<'_>,
        serial: u32,
        values: Vec<f64>,
    ) -> zbus::Result<()>;

    #[zbus(signal)]
    async fn catalog_changed(
        emitter: &zbus::object_server::SignalEmitter<'_>,
        generation: u32,
    ) -> zbus::Result<()>;
}

async fn wait_until_gone(connection: &Connection, client: &str) -> zbus::Result<()> {
    let bus = fdo::DBusProxy::new(connection).await?;
    let mut changes = bus.receive_name_owner_changed_with_args(&[(0, client)]).await?;
    // It may have left before the match was in place.
    if !bus.name_has_owner(client.try_into()?).await? {
        return Ok(());
    }
    while let Some(change) = changes.next().await {
        if change.args()?.new_owner().is_none() {
            break;
        }
    }
    Ok(())
}

/// Serve until nobody needs the service any more or it is told to stop.
pub async fn serve(calls: Sender<Call>, mut events: mpsc::UnboundedReceiver<Event>) -> anyhow::Result<()> {
    let service = Fathom { calls: calls.clone(), watched: Arc::default() };
    let connection = zbus::connection::Builder::session()
        .serve_at(PATH, service)
        .name(NAME)
        .build()
        .await
        .context("cannot take the name on the session bus (is Fathom running already?)")?;
    notify(&[sd_notify::NotifyState::Ready]);

    let mut terminate = tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate())?;
    let mut interrupt = tokio::signal::unix::signal(tokio::signal::unix::SignalKind::interrupt())?;
    let mut check = tokio::time::interval(CHECK);
    check.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    let mut used = Instant::now();
    loop {
        tokio::select! {
            event = events.recv() => {
                let Some(event) = event else { anyhow::bail!("the reading thread ended") };
                used = Instant::now();
                send(&connection, event).await;
            }
            _ = check.tick() => {
                // No answer: no sign of life for systemd, which restarts the service then.
                let Some(clients) = ask(&calls, Call::Ping).await else {
                    tracing::error!("the reading thread hangs");
                    continue;
                };
                notify(&[sd_notify::NotifyState::Watchdog]);
                if clients > 0 {
                    used = Instant::now();
                } else if used.elapsed() >= LINGER {
                    tracing::info!("nobody is listening, leaving");
                    notify(&[sd_notify::NotifyState::Stopping]);
                    connection.release_name(NAME).await?;
                    connection.graceful_shutdown().await;
                    return Ok(());
                }
            }
            _ = terminate.recv() => break,
            _ = interrupt.recv() => break,
        }
    }
    notify(&[sd_notify::NotifyState::Stopping]);
    connection.graceful_shutdown().await;
    Ok(())
}

fn notify(state: &[sd_notify::NotifyState<'_>]) {
    if let Err(error) = sd_notify::notify(state) {
        tracing::debug!(%error, "no service manager to notify");
    }
}

async fn send(connection: &Connection, event: Event) {
    // Only the client that asked gets the signal: others on the bus do not wake up for it.
    let result = match &event {
        Event::Frame { client, serial, values } => {
            connection.emit_signal(Some(client.as_str()), PATH, INTERFACE, "Frame", &(serial, values)).await
        }
        Event::CatalogChanged { client, generation } => {
            connection
                .emit_signal(Some(client.as_str()), PATH, INTERFACE, "CatalogChanged", &(generation,))
                .await
        }
    };
    if let Err(error) = result {
        tracing::debug!(%error, "cannot send a signal");
    }
}
