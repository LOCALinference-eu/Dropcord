use std::{
    collections::{BTreeMap, BTreeSet, HashMap},
    future::pending,
    sync::{Arc, Mutex, MutexGuard},
    time::Duration,
};

use iroh::{Endpoint, EndpointId, RelayUrl, SecretKey, endpoint::Connection};
use tokio::{
    sync::{Semaphore, watch},
    task::JoinSet,
    time::{sleep, timeout},
};

use crate::{
    Engine, History, HostStore, Network, Paused, Policy, Relay, RelayState, Result, Route, Slowed,
    Usage,
    gateway::Gateway,
    limits::Limiter,
    network::{NOT_ALLOWED, PAIR_ALPN, follow_ping, follow_relay, follow_route},
    pairing::{ACCEPTED, FAILED, REFUSED},
    relay_load::follow_slowdown,
};

const PAIR_TIMEOUT: Duration = Duration::from_secs(10);
/// Neplatná pozvánka se odmítne až po této době a párování smí běžet jen několik najednou.
const PAIR_PENALTY: Duration = Duration::from_secs(1);
const PAIR_PARALLEL: usize = 16;
/// Kolik cizích pokusů o spojení se řeší najednou a jak dlouho.
const HANDSHAKES: usize = 64;
const HANDSHAKE_TIMEOUT: Duration = Duration::from_secs(10);
/// Zařízení potřebuje jedno spojení. Po výpadku chvíli trvá, než staré vyprší.
const MAX_CONNECTIONS: usize = 4;
/// Jak dlouho smí po opuštění předchozího relaye dobíhat rozpracované odpovědi.
const FINISH: Duration = Duration::from_secs(10 * 60);

pub struct HostConfig {
    pub key: SecretKey,
    pub network: Network,
    pub engine: Engine,
    pub devices: BTreeMap<EndpointId, Policy>,
}

/// Co k hostiteli přidává uložené nastavení.
pub(crate) struct Stored {
    pub(crate) store: HostStore,
    pub(crate) history: History,
    /// Relay, který se oznamuje spárovaným zařízením.
    pub(crate) relay: Relay,
    /// Totéž připojení přes předchozí relaye, dokud na nich někdo čeká.
    pub(crate) old: Vec<Network>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct HostStatus {
    pub relay: RelayState,
    /// Povolená zařízení.
    pub devices: BTreeMap<EndpointId, DeviceStatus>,
    /// Proč se právě nesdílí. Rozpracované odpovědi se dokončí.
    pub paused: Option<Paused>,
    /// Zda relay zpomaluje tento počítač. Zjišťuje se, jen když přes něj je někdo připojený.
    pub slowed: Option<Slowed>,
    /// Proč neplatí poslední změna uloženého nastavení. Do opravy platí předchozí.
    pub problem: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DeviceStatus {
    pub policy: Policy,
    /// `None` znamená, že zařízení právě není připojené.
    pub route: Option<Route>,
    /// Cesta k zařízení a zpět v milisekundách.
    pub ping: Option<u32>,
    /// Běžící a čekající požadavky.
    pub active: u32,
    pub usage: Usage,
    /// Zda relay zpomaluje zařízení, podle něj samého.
    pub slowed: Option<Slowed>,
}

impl DeviceStatus {
    fn new(policy: Policy) -> Self {
        Self { policy, route: None, ping: None, active: 0, usage: Usage::default(), slowed: None }
    }
}

/// Běžící hostitel. Zahozením přestane přijímat nová spojení, pro čisté odpojení
/// zařízení zavolejte [`Host::shutdown`].
pub struct Host {
    /// První je hlavní, ostatní vedou přes předchozí relaye.
    endpoints: Vec<Endpoint>,
    pub(crate) shared: Arc<Shared>,
    _tasks: JoinSet<()>,
}

pub(crate) struct Shared {
    gateway: Arc<Gateway>,
    /// Oprávnění jsou přímo ve stavu, aby se od něj nemohla odchýlit.
    status: Arc<watch::Sender<HostStatus>>,
    /// Zámek drží i souběh: zařízení nejde zaregistrovat uprostřed jeho odebrání.
    connections: Mutex<HashMap<EndpointId, Vec<Connection>>>,
    /// Bez uloženého nastavení nejde párovat.
    pub(crate) store: Option<HostStore>,
    relay: Option<Relay>,
    /// Předchozí relaye, na kterých ještě někdo čeká.
    pub(crate) waiting: watch::Sender<BTreeSet<RelayUrl>>,
    pub(crate) syncing: Mutex<()>,
    pairing: Semaphore,
}

impl Host {
    /// Spustí hostitele. Nečeká na relay, jeho dostupnost ukazuje [`Host::status`].
    pub async fn start(config: HostConfig) -> Result<Self> {
        Self::launch(config, None).await
    }

    pub(crate) async fn start_stored(config: HostConfig, stored: Stored) -> Result<Self> {
        Self::launch(config, Some(stored)).await
    }

    async fn launch(config: HostConfig, stored: Option<Stored>) -> Result<Self> {
        let endpoint = config.network.bind(config.key.clone()).await?;
        let (store, history, relay, old) = match stored {
            Some(Stored { store, history, relay, old }) => (Some(store), history, Some(relay), old),
            None => (None, History::default(), None, Vec::new()),
        };
        let mut previous = Vec::new();
        for network in &old {
            previous.push((network.relay.url.clone(), network.bind(config.key.clone()).await?));
        }
        let waiting = previous.iter().map(|(url, _)| url.clone()).collect();
        let devices = config.devices.into_iter();
        let status = Arc::new(watch::Sender::new(HostStatus {
            relay: RelayState::default(),
            devices: devices.map(|(id, policy)| (id, DeviceStatus::new(policy))).collect(),
            paused: None,
            slowed: None,
            problem: None,
        }));
        let shared = Arc::new(Shared {
            gateway: Arc::new(Gateway::new(config.engine, Limiter::new(status.clone(), history))),
            status,
            connections: Mutex::default(),
            store,
            relay,
            waiting: watch::Sender::new(waiting),
            syncing: Mutex::default(),
            pairing: Semaphore::new(PAIR_PARALLEL),
        });

        let mut tasks = JoinSet::new();
        let state = shared.clone();
        tasks.spawn(follow_relay(endpoint.clone(), move |relay| {
            state.status.send_if_modified(|status| replace(&mut status.relay, relay.clone()));
        }));
        let state = shared.clone();
        tasks.spawn(async move {
            let relayed = || state.status.borrow().is_relayed();
            let report = |slowed| {
                state.status.send_if_modified(|status| replace(&mut status.slowed, slowed));
            };
            follow_slowdown(config.network.status.as_deref(), relayed, report).await;
        });
        tasks.spawn(accept(endpoint.clone(), shared.clone(), true));
        let mut endpoints = vec![endpoint];
        for (url, endpoint) in previous {
            endpoints.push(endpoint.clone());
            tasks.spawn(serve_previous(url, endpoint, shared.clone()));
        }
        Ok(Self { endpoints, shared, _tasks: tasks })
    }

    pub fn id(&self) -> EndpointId {
        self.endpoints[0].id()
    }

    pub fn status(&self) -> watch::Receiver<HostStatus> {
        self.shared.status.subscribe()
    }

    /// Povolí zařízení, nebo změní jeho oprávnění. Platí pro každý další požadavek.
    pub fn allow(&self, device: EndpointId, policy: Policy) {
        self.shared.allow(device, policy);
    }

    /// Odebere zařízení a okamžitě ukončí jeho spojení včetně rozpracovaných odpovědí.
    pub fn revoke(&self, device: EndpointId) {
        self.shared.revoke(device);
    }

    /// Přestane přijímat požadavky a nejvýš `longest` počká, až doběhnou ty rozpracované.
    /// Zařízení se dozví totéž co při pozastavení. Zpět to vezme [`Host::reopen`].
    pub fn finish(&self, longest: Duration) -> impl Future<Output = ()> + use<> {
        self.shared.gateway.limiter.set_closing(true);
        let mut status = self.status();
        async move {
            let idle = |status: &HostStatus| status.devices.values().all(|d| d.active == 0);
            let _ = timeout(longest, status.wait_for(idle)).await;
        }
    }

    pub fn reopen(&self) {
        self.shared.gateway.limiter.set_closing(false);
    }

    /// Jak dlouho už žádné zařízení model nepoužívá.
    pub fn quiet(&self) -> Duration {
        self.shared.gateway.limiter.activity.quiet()
    }

    pub async fn shutdown(self) {
        let closing: JoinSet<()> = self
            .endpoints
            .into_iter()
            .map(|endpoint| async move { endpoint.close().await })
            .collect();
        closing.join_all().await;
    }
}

/// Přijímá spojení. `current` říká, že přišla přes relay, který je teď nastavený.
async fn accept(endpoint: Endpoint, state: Arc<Shared>, current: bool) {
    let handshakes = Arc::new(Semaphore::new(HANDSHAKES));
    while let Some(incoming) = endpoint.accept().await {
        let Ok(slot) = handshakes.clone().try_acquire_owned() else {
            incoming.refuse();
            continue;
        };
        let state = state.clone();
        tokio::spawn(async move {
            let conn = timeout(HANDSHAKE_TIMEOUT, incoming).await;
            drop(slot);
            if let Ok(Ok(conn)) = conn {
                state.handle(conn, current).await;
            }
        });
    }
}

/// Obsluhuje zařízení, která znají jen předchozí relay. Skončí, když už na něm nikdo nečeká.
async fn serve_previous(url: RelayUrl, endpoint: Endpoint, state: Arc<Shared>) {
    let mut waiting = state.waiting.subscribe();
    tokio::select! {
        () = accept(endpoint.clone(), state.clone(), false) => {}
        _ = waiting.wait_for(|waiting| !waiting.contains(&url)) => {}
    }
    // Odpovědi, které začaly před přechodem na nový relay, mohou doběhnout.
    let _ = timeout(FINISH, async {
        while state.status.borrow().devices.values().any(|device| device.active > 0) {
            sleep(Duration::from_secs(1)).await;
        }
    })
    .await;
    endpoint.close().await;
}

impl HostStatus {
    /// Je přes relay někdo připojený?
    fn is_relayed(&self) -> bool {
        self.devices.values().any(|device| device.route == Some(Route::Relay))
    }
}

impl Shared {
    fn allow(&self, device: EndpointId, policy: Policy) {
        self.status.send_if_modified(|status| match status.devices.get_mut(&device) {
            Some(current) => replace(&mut current.policy, policy),
            None => {
                status.devices.insert(device, DeviceStatus::new(policy));
                true
            }
        });
        self.gateway.limiter.refresh(device);
    }

    fn revoke(&self, device: EndpointId) {
        let mut connections = self.connections();
        self.status.send_if_modified(|status| status.devices.remove(&device).is_some());
        for conn in connections.remove(&device).unwrap_or_default() {
            conn.close(NOT_ALLOWED, b"revoked");
        }
    }

    /// Nahradí celý seznam povolených zařízení.
    pub(crate) fn set_devices(&self, devices: BTreeMap<EndpointId, Policy>) {
        let current: Vec<EndpointId> = self.status.borrow().devices.keys().copied().collect();
        for device in current.iter().filter(|device| !devices.contains_key(*device)) {
            self.revoke(*device);
        }
        for (device, policy) in devices {
            self.allow(device, policy);
        }
    }

    pub(crate) fn choose_model(&self, model: Option<String>) {
        self.gateway.choose_model(model);
    }

    pub(crate) fn set_switching(&self, switching: bool) {
        self.gateway.set_switching(switching);
    }

    pub(crate) fn set_owner_first(&self, owner_first: bool) {
        self.gateway.set_owner_first(owner_first);
    }

    pub(crate) fn set_paused(&self, paused: Option<Paused>) {
        self.status.send_if_modified(|status| replace(&mut status.paused, paused));
    }

    pub(crate) fn report_problem(&self, problem: Option<String>) {
        self.status.send_if_modified(|status| replace(&mut status.problem, problem));
    }

    pub(crate) fn history(&self) -> History {
        self.gateway.limiter.history().clone()
    }

    fn connections(&self) -> MutexGuard<'_, HashMap<EndpointId, Vec<Connection>>> {
        self.connections.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    /// Vrátí `false`, když zařízení není povolené.
    fn register(&self, conn: &Connection) -> bool {
        let mut connections = self.connections();
        let allowed = self.status.borrow().devices.contains_key(&conn.remote_id());
        if allowed {
            let open = connections.entry(conn.remote_id()).or_default();
            if open.len() >= MAX_CONNECTIONS {
                open.remove(0).close(0u32.into(), b"replaced by a newer connection");
            }
            open.push(conn.clone());
        }
        allowed
    }

    fn unregister(&self, conn: &Connection) {
        let id = conn.remote_id();
        let mut connections = self.connections();
        // Po výpadku se zařízení může připojit znovu dřív, než staré spojení vyprší.
        if let Some(open) = connections.get_mut(&id) {
            open.retain(|other| other.stable_id() != conn.stable_id());
            if open.is_empty() {
                connections.remove(&id);
                self.set_route(id, None);
            }
        }
    }

    fn set_route(&self, device: EndpointId, route: Option<Route>) {
        self.status.send_if_modified(|status| {
            let device = status.devices.get_mut(&device);
            device.is_some_and(|device| {
                if route.is_none() {
                    device.ping = None;
                    device.slowed = None;
                }
                replace(&mut device.route, route)
            })
        });
    }

    fn set_ping(&self, device: EndpointId, ping: u32) {
        self.status.send_if_modified(|status| {
            let device = status.devices.get_mut(&device).filter(|device| device.route.is_some());
            device.is_some_and(|device| replace(&mut device.ping, Some(ping)))
        });
    }

    async fn handle(self: Arc<Self>, conn: Connection, current: bool) {
        if conn.alpn() == PAIR_ALPN {
            if let Ok(_slot) = self.pairing.try_acquire() {
                let _ = timeout(PAIR_TIMEOUT, self.clone().pair(&conn)).await;
            }
            conn.close(0u32.into(), b"");
            return;
        }
        if !self.register(&conn) {
            conn.close(NOT_ALLOWED, b"not allowed");
            return;
        }
        let device = conn.remote_id();
        if current {
            self.clone().note_moved(device);
        }
        let serve = async {
            confirm(&conn).await?;
            let requests = async {
                loop {
                    let (send, recv) = conn.accept_bi().await?;
                    let stream = tokio::io::join(recv, send);
                    tokio::spawn(self.gateway.clone().serve(device, stream));
                }
            };
            // Až po potvrzení: klient pozná streamy jen podle pořadí.
            tokio::select! {
                end = requests => end,
                () = self.announce_relay(&conn) => Ok(()),
            }
        };
        let serve = async {
            let _: Result<(), Box<dyn std::error::Error + Send + Sync>> = serve.await;
        };
        tokio::join!(follow_route(&conn, |route| self.set_route(device, Some(route))), async {
            tokio::select! {
                () = serve => {}
                () = follow_ping(&conn, |ping| self.set_ping(device, ping)) => {}
            }
        });
        self.unregister(&conn);
    }
}

impl Shared {
    async fn pair(
        self: Arc<Self>,
        conn: &Connection,
    ) -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
        let (mut send, mut recv) = conn.accept_bi().await?;
        let secret = recv.read_to_end(64).await?;
        let answer = match self.redeem(secret, conn.remote_id()).await {
            Ok(true) => ACCEPTED,
            Ok(false) => {
                sleep(PAIR_PENALTY).await;
                REFUSED
            }
            Err(_) => FAILED,
        };
        send.write_all(&[answer]).await?;
        send.finish()?;
        // Spojení zavírá klient, jinak by se odpověď mohla ztratit.
        conn.closed().await;
        Ok(())
    }
}

impl Shared {
    /// Řekne zařízení, přes který relay má chodit. Až když tam tento počítač opravdu je, jinak by
    /// je překlep v adrese odřízl. Jde to vlastním streamem, protože dotazy přes místní port
    /// klienta umí poslat kterýkoli program a odpověď obsahuje token. Samo neskončí.
    async fn announce_relay(&self, conn: &Connection) {
        let announce = async {
            let relay = self.relay.as_ref()?;
            let mut status = self.status.subscribe();
            status.wait_for(|status| status.relay == RelayState::Connected).await.ok()?;
            let mut stream = conn.open_uni().await.ok()?;
            stream.write_all(&relay.announce()).await.ok()?;
            stream.finish().ok()
        };
        announce.await;
        pending().await
    }

    /// Zařízení se ozvalo přes nastavený relay, na předchozím už na něj není třeba čekat.
    fn note_moved(self: Arc<Self>, device: EndpointId) {
        if self.waiting.borrow().is_empty() {
            return;
        }
        // Při chybě zápisu se to jen zkusí znovu při dalším připojení.
        tokio::task::spawn_blocking(move || {
            if let (Some(store), Some(relay)) = (&self.store, &self.relay)
                && store.note_moved(device, relay.url()).is_ok()
            {
                self.sync();
            }
        });
    }
}

/// Potvrdí zařízení, že je povolené. Klient do té doby nic neposílá.
async fn confirm(conn: &Connection) -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
    let mut hello = conn.open_uni().await?;
    hello.write_all(b"ok").await?;
    hello.finish()?;
    Ok(())
}

/// Zapíše hodnotu a vrátí, zda se změnila.
pub(crate) fn replace<T: PartialEq>(current: &mut T, new: T) -> bool {
    let changed = *current != new;
    *current = new;
    changed
}
