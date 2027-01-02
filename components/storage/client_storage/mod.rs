/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! The client storage thread.
//!
//! The thread owns the client storage registry, which tracks the storage of
//! each origin, and reads two kinds of input:
//!
//! - control messages ([`ClientStorageThreadMessage`]) on its control channel,
//!   from the constellation and from the other storage threads
//! - events from client storage connections, see `crate::connection`: the
//!   requests of clients, such as globals in script, and the end of each
//!   connection.
//!
//! For each connection, the thread keeps a `ClientStorageConnection`, and
//! connections with the same storage key share an `OriginState`. Both are
//! released when their connections end.
//!
//! The parts of the thread are split into files next to this one:
//!
//! - `connection.rs`: what the thread keeps for each connection
//! - `origin.rs`: the state shared by all connections of a storage key
//! - `storage_manager.rs`: StorageManager requests

use std::collections::HashMap;
use std::rc::{Rc, Weak};
use std::sync::Arc;
use std::thread;

use crossbeam_channel::{Receiver, Select};
use log::warn;
use servo_base::generic_channel::{
    GenericCallback, GenericReceiver, GenericSender, RoutedReceiver,
};
use servo_base::id::{BrowsingContextId, WebViewId};
use storage_traits::client_storage::connection::{
    ClientStorageProtocol, Request, RequestId, Response, ToClient,
};
use storage_traits::client_storage::{
    ClientStorageThreadHandle, ClientStorageThreadMessage, StorageKey, StorageProxyMap, StorageType,
};
use vedro::{ClientStorageError, RegistryEngine, Shed, SqliteEngine};

use self::connection::ClientStorageConnection;
use self::origin::OriginState;
use self::storage_manager::handle_storage_manager_request;
use crate::DataDirectory;
use crate::connection::{Acceptor, ConnectionId, DestroyReason};
use crate::quota::{Limits, Quota, disk_size, site_of};

mod connection;
mod origin;
mod storage_manager;

pub trait ClientStorageThreadFactory {
    fn new(storage_directory: &DataDirectory, channel: ClientStorageChannel) -> Self;
    /// A thread whose registry and databases are held in memory, for private pages.
    fn in_memory(channel: ClientStorageChannel) -> Self;
}

impl ClientStorageThreadFactory for ClientStorageThreadHandle {
    fn new(
        storage_directory: &DataDirectory,
        channel: ClientStorageChannel,
    ) -> ClientStorageThreadHandle {
        let quota = Quota::new(Limits::of_disk(disk_size(&storage_directory.path())));
        start_client_storage_thread(
            storage_directory,
            channel,
            Arc::new(quota),
            crossbeam_channel::never(),
        )
    }

    fn in_memory(channel: ClientStorageChannel) -> ClientStorageThreadHandle {
        let quota = Arc::new(Quota::in_memory(Limits::private()));
        start_client_storage_thread_in_memory(channel, quota, crossbeam_channel::never())
    }
}

/// A thread with its databases in `storage_directory`, which counts them in `quota`. It also
/// reads `processes`, what the gates of content processes pass on (#719).
pub(crate) fn start_client_storage_thread(
    storage_directory: &DataDirectory,
    channel: ClientStorageChannel,
    quota: Arc<Quota>,
    processes: RoutedReceiver<ClientStorageThreadMessage>,
) -> ClientStorageThreadHandle {
    let storage_directory = storage_directory.subdirectory("client-storage-v1");
    std::fs::create_dir_all(&storage_directory)
        .expect("Failed to create ClientStorage storage directory");
    spawn_client_storage_thread(channel, quota, processes, move || {
        SqliteEngine::new(storage_directory.clone()).unwrap_or_else(|error| {
            warn!("Failed to initialize ClientStorage engine into storage dir: {error:?}");
            SqliteEngine::memory(storage_directory).unwrap()
        })
    })
}

/// As [`start_client_storage_thread`], for private pages.
pub(crate) fn start_client_storage_thread_in_memory(
    channel: ClientStorageChannel,
    quota: Arc<Quota>,
    processes: RoutedReceiver<ClientStorageThreadMessage>,
) -> ClientStorageThreadHandle {
    spawn_client_storage_thread(channel, quota, processes, || {
        SqliteEngine::without_files().expect("Failed to initialize ClientStorage in memory")
    })
}

/// The channel to a client storage thread, made before the thread is started.
type ClientStorageChannel = (
    GenericSender<ClientStorageThreadMessage>,
    GenericReceiver<ClientStorageThreadMessage>,
);

fn spawn_client_storage_thread(
    (generic_sender, generic_receiver): ClientStorageChannel,
    quota: Arc<Quota>,
    processes: RoutedReceiver<ClientStorageThreadMessage>,
    engine: impl FnOnce() -> SqliteEngine + Send + 'static,
) -> ClientStorageThreadHandle {
    let sender_clone = generic_sender.clone();
    thread::Builder::new()
        .name("ClientStorageThread".to_owned())
        .spawn(move || {
            let mut thread =
                ClientStorageThread::new(sender_clone, generic_receiver, engine(), quota);
            thread.processes = processes;
            thread.start();
        })
        .expect("Thread spawning failed");

    ClientStorageThreadHandle::new(generic_sender)
}

struct ClientStorageThread<E: RegistryEngine> {
    receiver: RoutedReceiver<ClientStorageThreadMessage>,
    /// What the gates of content processes pass on: the same messages as on `receiver`, on a
    /// channel of their own that has an end (#719).
    processes: RoutedReceiver<ClientStorageThreadMessage>,
    sender: GenericSender<ClientStorageThreadMessage>,
    engine: E,
    /// Told which databases there are.
    quota: Arc<Quota>,
    acceptor: Acceptor<ClientStorageProtocol>,
    client_storage_connections: HashMap<ConnectionId, ClientStorageConnection>,
    /// The state of each storage key that has at least one connection.
    origins: HashMap<StorageKey, Weak<OriginState>>,
    /// Requests from all connections, and the end of each connection, queued
    /// for this thread.
    events: Receiver<ConnectionEvent>,
}

/// Queued for the client storage thread by its connections, see
/// [`crate::connection`].
type ConnectionEvent = crate::connection::ConnectionEvent<ClientStorageProtocol>;

/// Something the client storage thread received.
enum Event {
    Control(Option<ClientStorageThreadMessage>),
    /// A message whose descriptors the system could not give to this process (issue #2399).
    Unreadable(String),
    /// No gate can pass anything on any more.
    NoProcesses,
    Connection(ConnectionEvent),
}

/// <https://storage.spec.whatwg.org/#obtain-a-storage-bottle-map>
/// Steps 1-3: select the storage shed for `storage_type`.
fn storage_shed<E>(
    storage_type: StorageType,
    webview: Option<WebViewId>,
) -> Result<Shed, ClientStorageError<E>> {
    // Step 1. Let shed be null.
    match storage_type {
        // Step 2. If type is "local", then set shed to the user agent’s storage shed.
        StorageType::Local => Ok(Shed::Local),
        StorageType::Session => {
            // Step 3: Otherwise:
            // Step 3.1: Assert: type is "session".
            let Some(webview) = webview else {
                debug_assert!(false, "Session storage is only available on Window.");
                return Err(ClientStorageError::SessionStorageRequiresWindow);
            };

            // Step 3.2: Set shed to environment’s global object’s associated Document’s
            // node navigable’s traversable navigable’s storage shed.
            // Note: using the browsing context of the webview as the traversable navigable.
            Ok(Shed::Session(
                Into::<BrowsingContextId>::into(webview).to_string(),
            ))
        },
    }
}

impl<E> ClientStorageThread<E>
where
    E: RegistryEngine,
{
    pub fn new(
        sender: GenericSender<ClientStorageThreadMessage>,
        receiver: GenericReceiver<ClientStorageThreadMessage>,
        engine: E,
        quota: Arc<Quota>,
    ) -> ClientStorageThread<E> {
        let (event_sender, events) = crossbeam_channel::unbounded();
        ClientStorageThread {
            sender,
            receiver: receiver.route_preserving_errors(),
            processes: crossbeam_channel::never(),
            engine,
            quota,
            acceptor: Acceptor::new(event_sender),
            client_storage_connections: HashMap::new(),
            origins: HashMap::new(),
            events,
        }
    }

    /// Waits for a control message or for something from a connection.
    fn next_event(&self) -> Event {
        let mut select = Select::new();
        let control = select.recv(&self.receiver);
        let processes = select.recv(&self.processes);
        select.recv(&self.events);
        let operation = select.select();
        if operation.index() == control {
            match operation.recv(&self.receiver) {
                Ok(Ok(message)) => Event::Control(Some(message)),
                Ok(Err(error)) => Event::Unreadable(format!("{error:?}")),
                Err(_) => Event::Control(None),
            }
        } else if operation.index() == processes {
            match operation.recv(&self.processes) {
                Ok(Ok(message)) => Event::Control(Some(message)),
                Ok(Err(error)) => Event::Unreadable(format!("{error:?}")),
                Err(_) => Event::NoProcesses,
            }
        } else {
            Event::Connection(
                operation
                    .recv(&self.events)
                    .expect("The thread keeps a sender for its own events"),
            )
        }
    }

    /// Tells the quota which databases there are.
    fn sync_quota(&mut self) {
        match self.engine.databases() {
            Ok(databases) => self.quota.sync(&databases),
            Err(error) => warn!("The stored databases cannot be listed: {error}"),
        }
    }

    /// Tells the quota which sites are persistent.
    fn sync_persistent(&mut self) {
        let origins = self.engine.persistent_origins();
        if let Err(error) = &origins {
            warn!("Nothing is evicted, as the persistent sites cannot be listed: {error}");
        }
        self.quota.set_persistent(origins.ok());
    }

    /// Deletes the databases of every origin of the `sites`, and gives the sites of which
    /// nothing is left. With `evicting`, that is to make room, and a site that is to stay by
    /// now is left alone.
    fn delete_databases_of_sites(&mut self, mut sites: Vec<String>, evicting: bool) -> Vec<String> {
        if evicting {
            let doomed = self.quota.doomed();
            sites.retain(|site| doomed.contains(site));
        }
        let databases = match self.engine.databases() {
            Ok(databases) => databases,
            Err(error) => {
                warn!("The stored databases cannot be listed: {error}");
                self.quota
                    .not_deleted(|_, site| sites.iter().any(|other| other == site));
                return Vec::new();
            },
        };
        let mut failed_paths = Vec::new();
        let mut failed_sites = Vec::new();
        for database in databases {
            let site = site_of(&database.origin);
            if !sites.contains(&site) {
                continue;
            }
            if let Err(error) = self
                .engine
                .delete_database(database.bottle_id, database.name)
            {
                warn!(
                    "A database of {} was not deleted: {error:?}",
                    database.origin
                );
                failed_paths.push(database.path);
                failed_sites.push(site);
            }
        }
        self.quota
            .not_deleted(|path, _| failed_paths.iter().any(|failed| failed == path));
        sites.retain(|site| !failed_sites.contains(site));
        if let Err(error) = self
            .engine
            .forget_persistence(&|origin| sites.contains(&site_of(origin)))
        {
            warn!("Persistence of cleared sites was not taken back: {error}");
        }
        self.sync_persistent();
        self.sync_quota();
        sites
    }

    pub fn start(&mut self) {
        // No bottle has been handed out yet. A site that was cleared leaves nothing behind.
        if let Err(error) = self.engine.drop_unused_shelves() {
            warn!("Unused shelves were not dropped: {error}");
        }
        if let Err(error) = self.engine.remove_deleted_directories() {
            warn!("Deleted databases were not all removed: {error}");
        }
        self.sync_persistent();
        self.sync_quota();
        loop {
            let message = match self.next_event() {
                Event::Control(Some(message)) => message,
                Event::Control(None) => break,
                Event::NoProcesses => {
                    self.processes = crossbeam_channel::never();
                    continue;
                },
                Event::Unreadable(error) => {
                    warn!("A client storage message cannot be read: {error}");
                    continue;
                },
                Event::Connection(ConnectionEvent::Request {
                    connection,
                    id,
                    request,
                }) => {
                    self.handle_request(connection, id, request);
                    continue;
                },
                Event::Connection(ConnectionEvent::Destroyed(id, reason)) => {
                    self.remove_client_storage_connection(id, reason);
                    continue;
                },
            };
            match message {
                ClientStorageThreadMessage::ObtainBottleMap {
                    storage_type,
                    webview,
                    storage_key,
                    storage_identifier,
                    sender,
                } => {
                    let result = storage_shed(storage_type, webview)
                        .and_then(|shed| {
                            self.engine.obtain_a_storage_bottle_map(
                                shed,
                                &storage_key.serialize(),
                                storage_identifier,
                            )
                        })
                        // <https://storage.spec.whatwg.org/#obtain-a-storage-bottle-map>
                        // Step 8. Let proxyMap be a new storage proxy map whose backing map is
                        // bottle’s map.
                        // Step 9. Append proxyMap to bottle’s proxy map reference set.
                        // Step 10. Return proxyMap.
                        .map(|bottle_id| StorageProxyMap {
                            bottle_id,
                            handle: ClientStorageThreadHandle::new(self.sender.clone()),
                        });
                    let _ = sender.send(result.map_err(|e| format!("{:?}", e)));
                },
                ClientStorageThreadMessage::CreateDatabase {
                    bottle_id,
                    name,
                    sender,
                } => {
                    let result = self.engine.create_database(bottle_id, name);
                    if matches!(result, Ok((_, true))) {
                        self.sync_quota();
                    }
                    let _ = sender.send(result.map_err(|e| format!("{:?}", e)));
                },
                ClientStorageThreadMessage::DeleteDatabase {
                    bottle_id,
                    name,
                    sender,
                } => {
                    let result = self.engine.delete_database(bottle_id, name);
                    self.sync_quota();
                    let _ = sender.send(result.map_err(|e| format!("{:?}", e)));
                },
                ClientStorageThreadMessage::NewConnection {
                    storage_key,
                    client,
                } => self.add_client_storage_connection(storage_key, client),
                ClientStorageThreadMessage::DatabaseOrigins { sender } => {
                    let databases = self.engine.databases().unwrap_or_default();
                    let origins = databases.into_iter().map(|database| database.origin);
                    let _ = sender.send(origins.collect());
                },
                ClientStorageThreadMessage::SitesInTabs(origins) => {
                    self.quota.set_in_tabs(origins.into_iter());
                },
                ClientStorageThreadMessage::DeleteDatabasesOfSites {
                    sites,
                    evicting,
                    sender,
                } => {
                    let _ = sender.send(self.delete_databases_of_sites(sites, evicting));
                },
                ClientStorageThreadMessage::EndPrivateSession => {
                    self.engine.forget();
                    self.sync_quota();
                },
                ClientStorageThreadMessage::Exit(sender) => {
                    let _ = sender.send(());
                    break;
                },
            }
        }
    }

    /// Creates the thread's end of a connection that the constellation
    /// approved, and sends it to the client.
    fn add_client_storage_connection(
        &mut self,
        storage_key: StorageKey,
        client: GenericCallback<ToClient>,
    ) {
        // If the client is already gone, a disconnect is queued and the
        // connection removed again.
        let Some(id) = self.acceptor.accept(&client) else {
            return;
        };
        let origin = self.origin_state(storage_key);
        self.client_storage_connections
            .insert(id, ClientStorageConnection { origin, client });
    }

    /// Returns the state of `storage_key`, creating it if no client of it is
    /// alive.
    fn origin_state(&mut self, storage_key: StorageKey) -> Rc<OriginState> {
        if let Some(origin) = self.origins.get(&storage_key).and_then(Weak::upgrade) {
            return origin;
        }
        let origin = Rc::new(OriginState {
            serialized_origin: storage_key.serialize(),
            storage_key: storage_key.clone(),
        });
        self.origins.insert(storage_key, Rc::downgrade(&origin));
        origin
    }

    /// The client is done or gone, release everything kept for it, including
    /// the state of its storage key if it was the last client of it.
    fn remove_client_storage_connection(&mut self, id: ConnectionId, reason: DestroyReason) {
        let Some(connection) = self.client_storage_connections.remove(&id) else {
            return;
        };
        let storage_key = connection.origin.storage_key.clone();
        connection.destroy(reason);
        if self
            .origins
            .get(&storage_key)
            .is_some_and(|origin| origin.strong_count() == 0)
        {
            self.origins.remove(&storage_key);
        }
    }

    fn handle_request(&mut self, connection: ConnectionId, id: RequestId, request: Request) {
        // Requests can still arrive for a connection that was just removed.
        let Some(connection) = self.client_storage_connections.get(&connection) else {
            return;
        };
        let response = match request {
            Request::StorageManager(request) => {
                Response::StorageManager(handle_storage_manager_request(
                    &mut self.engine,
                    &self.quota,
                    &connection.origin,
                    request,
                ))
            },
        };
        let _ = connection.client.send(ToClient::Response { id, response });
    }
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::rc::Rc;
    use std::sync::Arc;

    use servo_base::generic_channel;
    use servo_url::ServoUrl;
    use storage_traits::client_storage::connection::ClientStorageConnection;
    use storage_traits::client_storage::{StorageIdentifier, StorageKey};
    use vedro::{RegistryEngine, SqliteEngine};

    use super::{
        ClientStorageThread, ClientStorageThreadFactory, ClientStorageThreadHandle,
        ClientStorageThreadMessage, ConnectionEvent, DestroyReason, Event, Limits, Quota, Shed,
    };
    use crate::DataDirectory;
    use crate::quota::Room;

    fn storage_key(url: &str) -> StorageKey {
        StorageKey::new(ServoUrl::parse(url).unwrap().origin()).unwrap()
    }

    /// Connections with the same storage key share its state, which goes away
    /// with the last of them.
    #[test]
    fn test_origin_state_lives_as_long_as_its_connections() {
        let storage_directory = DataDirectory::temporary_with_fallback(None);
        let (sender, receiver) = generic_channel::channel().unwrap();
        let engine = SqliteEngine::memory(storage_directory.path().to_owned()).unwrap();
        let quota = Arc::new(Quota::new(Limits::private()));
        let mut thread = ClientStorageThread::new(sender, receiver, engine, quota);

        let mut connect = |url: &str| {
            let (connection, client) = ClientStorageConnection::new().unwrap();
            thread.add_client_storage_connection(storage_key(url), client);
            connection
        };
        let first = connect("https://example.com");
        let second = connect("https://example.com");
        let other = connect("https://example.org");

        let example = thread.origins[&storage_key("https://example.com")]
            .upgrade()
            .unwrap();
        assert_eq!(Rc::strong_count(&example), 3);
        assert_eq!(thread.origins.len(), 2);
        drop(example);

        let disconnect = |thread: &mut ClientStorageThread<SqliteEngine>,
                          connection: ClientStorageConnection| {
            drop(connection);
            let Event::Connection(ConnectionEvent::Destroyed(id, DestroyReason::ClientGone)) =
                thread.next_event()
            else {
                panic!("Expected the client to be gone");
            };
            thread.remove_client_storage_connection(id, DestroyReason::ClientGone);
        };
        disconnect(&mut thread, first);
        assert!(
            thread
                .origins
                .contains_key(&storage_key("https://example.com"))
        );
        disconnect(&mut thread, second);
        assert!(
            !thread
                .origins
                .contains_key(&storage_key("https://example.com"))
        );
        assert_eq!(thread.origins.len(), 1);
        disconnect(&mut thread, other);
        assert!(thread.origins.is_empty());
    }

    /// A connection that is closed is released right away, while the client
    /// still holds its end.
    #[test]
    fn test_closed_connection_is_released_before_it_is_dropped() {
        let storage_directory = DataDirectory::temporary_with_fallback(None);
        let (sender, receiver) = generic_channel::channel().unwrap();
        let engine = SqliteEngine::memory(storage_directory.path().to_owned()).unwrap();
        let quota = Arc::new(Quota::new(Limits::private()));
        let mut thread = ClientStorageThread::new(sender, receiver, engine, quota);

        let (connection, client) = ClientStorageConnection::new().unwrap();
        thread.add_client_storage_connection(storage_key("https://example.com"), client);
        connection.close();

        let Event::Connection(ConnectionEvent::Destroyed(id, DestroyReason::Closed)) =
            thread.next_event()
        else {
            panic!("Expected the close");
        };
        thread.remove_client_storage_connection(id, DestroyReason::Closed);
        assert!(thread.client_storage_connections.is_empty());
        assert!(thread.origins.is_empty());

        // Dropping the client's end afterwards doesn't end the connection a
        // second time.
        drop(connection);
        assert!(thread.events.try_recv().is_err());
    }

    /// The limit of all sites, in an ordinary window and in a private one, which keeps its
    /// databases in memory.
    #[test]
    fn test_past_the_total_a_closed_site_goes_and_else_the_write_fails() {
        let storage_directory = DataDirectory::temporary_with_fallback(None);
        let ordinary = SqliteEngine::memory(storage_directory.path().to_owned()).unwrap();
        past_the_total(ordinary);
        past_the_total(SqliteEngine::without_files().unwrap());
    }

    fn past_the_total<E: RegistryEngine>(engine: E) {
        let (sender, receiver) = generic_channel::channel().unwrap();
        let quota = Arc::new(Quota::new(Limits {
            site: 100,
            total: 250,
        }));
        let mut thread = ClientStorageThread::new(sender, receiver, engine, quota);

        let origins = ["https://a.test", "https://b.test", "https://e.test"];
        let [a, b, e] = origins.map(|origin| {
            let bottle = thread
                .engine
                .obtain_a_storage_bottle_map(Shed::Local, origin, StorageIdentifier::IndexedDB)
                .unwrap();
            thread
                .engine
                .create_database(bottle, "db".to_owned())
                .unwrap()
                .0
        });
        thread.sync_quota();
        assert!(thread.quota.grow(&a, 100));
        assert!(thread.quota.grow(&b, 100));

        // One is open and one persistent: nothing can go.
        thread
            .quota
            .set_in_use(["https://a.test".to_owned()].into_iter());
        assert!(thread.engine.persist("https://b.test", true).unwrap());
        thread.sync_persistent();
        assert!(!thread.quota.grow(&e, 100));
        assert!(thread.quota.doomed().is_empty());

        // The open one is closed.
        thread.quota.set_in_use(std::iter::empty());
        assert_eq!(thread.quota.try_grow(&e, 100), Room::Wanted);
        assert_eq!(thread.quota.doomed(), ["a.test"]);
        let emptied = thread.delete_databases_of_sites(thread.quota.doomed(), true);
        assert_eq!(emptied, ["a.test"]);
        let mut left: Vec<_> = thread
            .engine
            .databases()
            .unwrap()
            .into_iter()
            .map(|database| database.origin)
            .collect();
        left.sort();
        assert_eq!(left, ["https://b.test", "https://e.test"]);
        assert!(thread.quota.doomed().is_empty());
        assert_eq!(thread.quota.try_grow(&e, 100), Room::Made);
    }

    /// A thread with one database for each of `a.test` and `b.test`.
    fn thread_with_two_sites(
        engine: SqliteEngine,
        total: u64,
    ) -> (ClientStorageThread<SqliteEngine>, [std::path::PathBuf; 2]) {
        let (sender, receiver) = generic_channel::channel().unwrap();
        let quota = Arc::new(Quota::new(Limits { site: 100, total }));
        let mut thread = ClientStorageThread::new(sender, receiver, engine, quota);
        let paths = ["https://a.test", "https://b.test"].map(|origin| {
            let bottle = thread
                .engine
                .obtain_a_storage_bottle_map(Shed::Local, origin, StorageIdentifier::IndexedDB)
                .unwrap();
            thread
                .engine
                .create_database(bottle, "db".to_owned())
                .unwrap()
                .0
        });
        thread.sync_quota();
        (thread, paths)
    }

    /// Between the write that chose a site and its deletion, the site can become one to keep.
    #[test]
    fn test_a_site_that_is_to_stay_by_now_is_not_evicted() {
        let (mut thread, [a, b]) =
            thread_with_two_sites(SqliteEngine::without_files().unwrap(), 100);
        assert!(thread.quota.grow(&a, 100));
        assert_eq!(thread.quota.try_grow(&b, 100), Room::Wanted);
        let chosen = thread.quota.doomed();
        assert_eq!(chosen, ["a.test"]);
        assert!(thread.engine.persist("https://a.test", true).unwrap());
        thread.sync_persistent();
        assert!(
            thread
                .delete_databases_of_sites(chosen.clone(), true)
                .is_empty()
        );
        assert_eq!(thread.engine.databases().unwrap().len(), 2);
        // The person clearing it is another matter.
        assert_eq!(
            thread.delete_databases_of_sites(chosen.clone(), false),
            chosen
        );
        assert_eq!(thread.engine.databases().unwrap().len(), 1);
    }

    #[test]
    fn test_a_site_that_cannot_be_emptied_counts_and_is_left_alone() {
        let storage_directory = DataDirectory::temporary_with_fallback(None);
        let directory = storage_directory.path().to_owned();
        fs::create_dir_all(&directory).unwrap();
        let engine = SqliteEngine::new(directory.clone()).unwrap();
        let (mut thread, [a, b]) = thread_with_two_sites(engine, 100);
        rusqlite::Connection::open(directory.join("reg.sqlite"))
            .unwrap()
            .execute_batch(
                "CREATE TRIGGER stays BEFORE DELETE ON databases \
                 BEGIN SELECT RAISE(ABORT, 'stays'); END;",
            )
            .unwrap();
        assert!(thread.quota.grow(&a, 100));
        assert_eq!(thread.quota.try_grow(&b, 100), Room::Wanted);
        assert_eq!(thread.quota.doomed(), ["a.test"]);
        assert!(
            thread
                .delete_databases_of_sites(thread.quota.doomed(), true)
                .is_empty()
        );
        assert!(thread.quota.doomed().is_empty());
        assert_eq!(thread.quota.estimate("https://a.test").0, 100);
        // Nothing else can go: `b.test` writes, and `a.test` is not chosen for it again.
        thread.quota.record(&b, 0);
        assert!(!thread.quota.grow(&b, 100));
        assert!(thread.quota.doomed().is_empty());
    }

    /// The news of a tab comes to the thread that deletes, whatever the IndexedDB thread does.
    #[test]
    fn test_a_site_that_got_a_tab_after_it_was_chosen_stays() {
        // The client storage thread cannot be moved: it is made on the thread that runs it.
        let (made, started) = std::sync::mpsc::channel();
        let running = std::thread::spawn(move || {
            let (mut thread, [a, b]) =
                thread_with_two_sites(SqliteEngine::without_files().unwrap(), 100);
            assert!(thread.quota.grow(&a, 100));
            assert_eq!(thread.quota.try_grow(&b, 100), Room::Wanted);
            made.send((thread.quota.clone(), thread.sender.clone()))
                .unwrap();
            thread.start();
        });
        let (quota, sender) = started.recv().unwrap();
        let chosen = quota.doomed();
        assert_eq!(chosen, ["a.test"]);

        let client = ClientStorageThreadHandle::new(sender);
        client
            .send(ClientStorageThreadMessage::SitesInTabs(vec![
                "https://a.test".to_owned(),
            ]))
            .unwrap();
        let (sender, receiver) = generic_channel::channel().unwrap();
        client
            .send(ClientStorageThreadMessage::DeleteDatabasesOfSites {
                sites: chosen,
                evicting: true,
                sender,
            })
            .unwrap();
        assert!(receiver.recv().unwrap().is_empty());
        assert_eq!(quota.estimate("https://a.test").0, 100);
        let (sender, receiver) = generic_channel::channel().unwrap();
        client
            .send(ClientStorageThreadMessage::Exit(sender))
            .unwrap();
        receiver.recv().unwrap();
        running.join().unwrap();
    }

    /// <https://github.com/servo/servo/issues/49656>
    #[test]
    fn test_temporary_storage_directory_removed_on_drop() {
        let storage_directory = DataDirectory::temporary_with_fallback(None);
        let directory = storage_directory.path();
        let handle = <ClientStorageThreadHandle as ClientStorageThreadFactory>::new(
            &storage_directory,
            generic_channel::channel().expect("a channel"),
        );

        // Shut the thread down the way the constellation does before Servo
        // drops its data directories: send Exit and wait for the reply.
        // Dropping the handle alone doesn't stop the thread, which keeps a
        // sender of its own, so it could still be creating its files.
        let (sender, receiver) = generic_channel::channel().unwrap();
        handle
            .send(ClientStorageThreadMessage::Exit(sender))
            .unwrap();
        receiver.recv().unwrap();

        drop(storage_directory);
        assert!(matches!(fs::read_dir(directory), std::io::Result::Err(_)));
    }
}
