use std::{
    future::pending,
    net::SocketAddr,
    sync::{Arc, Mutex, OnceLock, PoisonError},
    time::Duration,
};

use http_body_util::BodyExt;
use hyper::{
    Request,
    body::{Body, Bytes, Incoming},
};
use iroh::{
    Endpoint, EndpointAddr, EndpointId, SecretKey,
    endpoint::{Connection, ConnectionError},
};
use serde_json::Value;
use tokio::{
    net::TcpListener,
    runtime::Handle,
    sync::{Notify, watch},
    task::JoinSet,
    time::{sleep, timeout},
};

use crate::{
    Allowance, ClientStore, Error, Network, Offer, Relay, RelayState, Result, Route, Slowed,
    Source,
    activity::Activity,
    forward::{Guarded, accept, forward},
    gateway::{Answer, Refusal, refuse_browsers},
    host::replace,
    network::{ALPN, NOT_ALLOWED, follow_ping, follow_relay, follow_route},
    relay::is_local,
    relay_load::follow_slowdown,
    served::{
        adapt_list, ask_allowance, ask_usage, follow_offer, is_list, name_source, offline_list,
    },
};

const DIAL_TIMEOUT: Duration = Duration::from_secs(10);
/// Jak dlouho místní požadavek počká na právě navazované spojení.
pub(crate) const REQUEST_WAIT: Duration = Duration::from_secs(10);
/// U seznamu modelů kratší, aplikace na něj nečekají dlouho a poslední známý už máme.
const LIST_WAIT: Duration = Duration::from_millis(1500);
const USAGE_INTERVAL: Duration = Duration::from_secs(10);
const RETRY_MIN: Duration = Duration::from_secs(1);
const RETRY_MAX: Duration = Duration::from_secs(30);
/// Jak často se zkouší nový relay, dokud přes něj hostitel není k nalezení.
const MOVE_RETRY_MIN: Duration = Duration::from_secs(5);
const MOVE_RETRY_MAX: Duration = Duration::from_secs(10 * 60);
const MAX_ANNOUNCEMENT: usize = 8 << 10;

pub struct ClientConfig {
    pub key: SecretKey,
    pub network: Network,
    pub host: EndpointId,
    /// Místní adresa pro aplikace. Musí být na loopbacku, port 0 vybere volný.
    pub listen: SocketAddr,
    /// Kam ukládat spotřebu, kterou hlásí hostitel.
    pub store: Option<ClientStore>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ClientStatus {
    pub relay: RelayState,
    pub host: HostLink,
    /// Cesta k hostiteli a zpět v milisekundách.
    pub ping: Option<u32>,
    /// Model, který poskytovatel právě nabízí.
    pub offer: Offer,
    /// Vlastní limity, jak je naposledy uvedl poskytovatel. Starší verze je nehlásí.
    pub allowance: Option<Allowance>,
    /// Zda relay zpomaluje tento počítač. Zjišťuje se, jen když spojení vede přes něj.
    pub slowed: Option<Slowed>,
}

/// Spojení s hostitelem.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum HostLink {
    #[default]
    Connecting,
    Connected(Route),
    /// Hostitel toto zařízení nepovolil, nebo ho odebral.
    Denied,
    Unreachable,
}

/// Běžící klient. Výpadky řeší sám, dokud není zahozen nebo ukončen.
pub struct Client {
    /// Při přechodu na jiný relay se vymění.
    endpoint: watch::Receiver<Endpoint>,
    local_addr: SocketAddr,
    status: watch::Receiver<ClientStatus>,
    requests: Requests,
    _tasks: JoinSet<()>,
}

impl Client {
    /// Otevře místní port a začne se připojovat. Na hostitele nečeká.
    pub async fn start(config: ClientConfig) -> Result<Self> {
        if !config.listen.ip().is_loopback() {
            return Err(Error::NotLoopback(config.listen));
        }
        let listen_error = |source| Error::Listen { addr: config.listen, source };
        let listener = TcpListener::bind(config.listen).await.map_err(listen_error)?;
        let local_addr = listener.local_addr().map_err(listen_error)?;
        let endpoint = watch::Sender::new(config.network.bind(config.key.clone()).await?);

        let status = Arc::new(watch::Sender::new(ClientStatus::default()));
        let receiver = status.subscribe();
        let link = watch::Sender::new(None);
        let device = config.key.public();
        let names = config.store.clone().map(|store| (store, device));
        let requests = Requests {
            link: link.subscribe(),
            wake: Arc::new(Notify::new()),
            names,
            last: Arc::default(),
            activity: Activity::default(),
        };

        let mut tasks = JoinSet::new();
        let (relay_status, mut current) = (status.clone(), endpoint.subscribe());
        tasks.spawn(async move {
            loop {
                let endpoint = current.borrow_and_update().clone();
                let report = |relay| {
                    relay_status.send_if_modified(|status| replace(&mut status.relay, relay));
                };
                tokio::select! {
                    () = follow_relay(endpoint, report) => {}
                    _ = current.changed() => continue,
                }
                if current.changed().await.is_err() {
                    return;
                }
            }
        });
        let current = endpoint.subscribe();
        let keeper = Keeper {
            key: config.key,
            network: config.network,
            rebind: false,
            endpoint,
            host: config.host,
            status,
            link,
            store: config.store,
        };
        tasks.spawn(keeper.run(requests.wake.clone()));
        let answer = requests.clone();
        tasks.spawn(accept(listener, move |request| answer.clone().answer(request)));
        Ok(Self { endpoint: current, local_addr, status: receiver, requests, _tasks: tasks })
    }

    pub fn id(&self) -> EndpointId {
        self.endpoint.borrow().id()
    }

    /// Adresa, na které naslouchá pro místní aplikace.
    pub fn local_addr(&self) -> SocketAddr {
        self.local_addr
    }

    pub fn status(&self) -> watch::Receiver<ClientStatus> {
        self.status.clone()
    }

    /// Zapojení do zálohy pod názvem, který uvidí uživatel.
    pub fn source(&self, name: impl Into<String>) -> Source {
        Source { name: name.into(), status: self.status(), requests: self.requests.clone() }
    }

    /// Jak dlouho už aplikace na tomto počítači model nepoužívají, ani přes společnou adresu.
    pub fn quiet(&self) -> Duration {
        self.requests.activity.quiet()
    }

    pub async fn shutdown(self) {
        let endpoint = self.endpoint.borrow().clone();
        endpoint.close().await;
    }
}

/// Navázané spojení. Drží ho i rozpracované odpovědi, takže po přechodu na jiný relay doběhnou
/// přes ten dosavadní.
pub(crate) struct Live {
    pub(crate) conn: Connection,
    /// Opuštěný endpoint, který se zavře až s posledním, kdo spojení používá.
    retired: OnceLock<Endpoint>,
}

impl Drop for Live {
    fn drop(&mut self) {
        if let (Some(endpoint), Ok(runtime)) = (self.retired.take(), Handle::try_current()) {
            runtime.spawn(async move { endpoint.close().await });
        }
    }
}

/// Udržuje jedno spojení s hostitelem.
struct Keeper {
    key: SecretKey,
    network: Network,
    /// Změnil se jen token. Stačí ho použít při příštím navazování.
    rebind: bool,
    endpoint: watch::Sender<Endpoint>,
    host: EndpointId,
    status: Arc<watch::Sender<ClientStatus>>,
    link: watch::Sender<Option<Arc<Live>>>,
    store: Option<ClientStore>,
}

impl Keeper {
    async fn run(mut self, wake: Arc<Notify>) {
        let mut delay = RETRY_MIN;
        // Spojení, které zůstalo nebo už je navázané po změně relaye.
        let mut ready = None;
        loop {
            let dialed = match ready.take() {
                Some(conn) => Ok(conn),
                None => {
                    self.use_new_token().await;
                    let endpoint = self.endpoint.borrow().clone();
                    self.dial(&endpoint, &self.network).await
                }
            };
            let outcome = match dialed {
                Ok(conn) => {
                    delay = RETRY_MIN;
                    let live = Arc::new(Live { conn: conn.clone(), retired: OnceLock::new() });
                    self.link.send_replace(Some(live.clone()));
                    let connected = async {
                        follow_route(&conn, |route| self.report(HostLink::Connected(route))).await;
                        conn.closed().await;
                    };
                    let status = self.network.status.as_deref();
                    let relayed = || self.status.borrow().host == HostLink::Connected(Route::Relay);
                    let change = tokio::select! {
                        _ = connected => None,
                        () = follow_offer(&conn, |offer| self.report_offer(offer)) => None,
                        () = self.follow_usage(&conn) => None,
                        () = follow_ping(&conn, |ping| self.report_ping(Some(ping))) => None,
                        () = follow_slowdown(status, relayed, |slowed| self.report_slowed(slowed)) => None,
                        change = self.follow_announcement(&conn) => Some(change),
                    };
                    match change {
                        Some(Change::Token(network)) => {
                            (self.network, self.rebind) = (network, true);
                            ready = Some(conn);
                            continue;
                        }
                        Some(Change::Moved { network, endpoint, conn }) => {
                            let _ = live.retired.set(self.endpoint.send_replace(endpoint));
                            (self.network, self.rebind) = (network, false);
                            self.report_slowed(None);
                            ready = Some(conn);
                            continue;
                        }
                        None => {}
                    }
                    self.report_slowed(None);
                    self.report_offer(Offer::Unknown);
                    self.report_ping(None);
                    self.link.send_replace(None);
                    if was_denied(&conn) { HostLink::Denied } else { HostLink::Connecting }
                }
                Err(outcome) => outcome,
            };
            self.report(outcome);
            // Čekání zkrátí místní požadavek, takže obnova nečeká celý interval.
            tokio::select! {
                _ = sleep(delay) => delay = (delay * 2).min(RETRY_MAX),
                _ = wake.notified() => delay = RETRY_MIN,
            }
        }
    }

    /// Po změně tokenu použije nový. Dokud spojení drželo, nebylo proč ho kvůli tomu přerušit.
    async fn use_new_token(&mut self) {
        if !self.rebind {
            return;
        }
        if let Ok(endpoint) = self.network.bind(self.key.clone()).await {
            self.rebind = false;
            let old = self.endpoint.send_replace(endpoint);
            tokio::spawn(async move { old.close().await });
        }
    }

    /// Počká, až hostitel oznámí jiný relay, vyzkouší ho a uloží. Bez uložení, tedy v sandboxu,
    /// platí to, co je v odkazu.
    async fn follow_announcement(&self, conn: &Connection) -> Change {
        let Some(store) = &self.store else { return pending().await };
        let Some(relay) = announced(conn).await else { return pending().await };
        // Jinak by hostitel mohl tento počítač nutit posílat požadavky jeho vlastním programům.
        if is_local(relay.url()) && !is_local(&self.network.relay.url) {
            return pending().await;
        }
        let saved = store.relay(self.host, &self.key).ok().flatten();
        let save = || store.save_relay(self.host, &self.key, &relay);
        let network = self.network.through(&relay);
        if *relay.url() == self.network.relay.url {
            let same_token = self.network.relay.auth_token == network.relay.auth_token;
            let saved = saved.is_none_or(|saved| saved == relay) || save().is_ok();
            return if same_token || !saved { pending().await } else { Change::Token(network) };
        }
        // Uloží se, až když je tam hostitel opravdu k nalezení. Jinak by překlep v adrese nebo
        // místní firewall připravil toto zařízení o přístup, který teď má.
        let mut delay = MOVE_RETRY_MIN;
        loop {
            if let Ok(endpoint) = network.bind(self.key.clone()).await {
                match self.dial(&endpoint, &network).await {
                    Ok(conn) if save().is_ok() => {
                        return Change::Moved { network, endpoint, conn };
                    }
                    _ => endpoint.close().await,
                }
            }
            sleep(delay).await;
            delay = (delay * 2).min(MOVE_RETRY_MAX);
        }
    }

    async fn follow_usage(&self, conn: &Connection) {
        let Some(store) = &self.store else { return pending().await };
        loop {
            let since = store.history().unwrap_or_default().known_until(self.host);
            if let Some(days) = ask_usage(conn, since).await {
                // Počty jsou jen pro přehled, kvůli chybě zápisu se spojení neruší.
                let _ = store.save_spent(self.host, days);
            }
            let slowed = self.status.borrow().slowed;
            if let Some(allowance) = ask_allowance(conn, slowed).await {
                let new = Some(allowance);
                self.status.send_if_modified(|status| replace(&mut status.allowance, new));
            }
            sleep(USAGE_INTERVAL).await;
        }
    }

    fn report(&self, host: HostLink) {
        self.status.send_if_modified(|status| replace(&mut status.host, host));
    }

    fn report_ping(&self, ping: Option<u32>) {
        self.status.send_if_modified(|status| replace(&mut status.ping, ping));
    }

    fn report_slowed(&self, slowed: Option<Slowed>) {
        self.status.send_if_modified(|status| replace(&mut status.slowed, slowed));
    }

    fn report_offer(&self, offer: Offer) {
        self.status.send_if_modified(|status| replace(&mut status.offer, offer));
    }

    /// Naváže spojení a počká, až hostitel zařízení potvrdí.
    async fn dial(&self, endpoint: &Endpoint, network: &Network) -> Result<Connection, HostLink> {
        let host = EndpointAddr::new(self.host).with_relay_url(network.relay.url.clone());
        let dial = async {
            let conn = endpoint.connect(host, ALPN).await.map_err(|_| HostLink::Unreachable)?;
            match conn.accept_uni().await {
                Ok(_) => Ok(conn),
                Err(_) if was_denied(&conn) => Err(HostLink::Denied),
                Err(_) => Err(HostLink::Unreachable),
            }
        };
        timeout(DIAL_TIMEOUT, dial).await.unwrap_or(Err(HostLink::Unreachable))
    }
}

/// Co hostitel oznámil a klient si uložil.
enum Change {
    Token(Network),
    /// Nové spojení už je navázané.
    Moved {
        network: Network,
        endpoint: Endpoint,
        conn: Connection,
    },
}

/// Oznámení, přes který relay má toto zařízení chodit. Starší verze ho neposílá.
async fn announced(conn: &Connection) -> Option<Relay> {
    let mut stream = conn.accept_uni().await.ok()?;
    Relay::from_announcement(&stream.read_to_end(MAX_ANNOUNCEMENT).await.ok()?)
}

fn was_denied(conn: &Connection) -> bool {
    matches!(
        conn.close_reason(),
        Some(ConnectionError::ApplicationClosed(close)) if close.error_code == NOT_ALLOWED
    )
}

/// Posílá místní požadavky k hostiteli.
#[derive(Clone)]
pub(crate) struct Requests {
    link: watch::Receiver<Option<Arc<Live>>>,
    wake: Arc<Notify>,
    /// Kde najít název, který poskytovateli dal uživatel. Dočasné připojení ho nemá.
    names: Option<(ClientStore, EndpointId)>,
    /// Poslední neprázdný seznam modelů od poskytovatele.
    last: Arc<Mutex<Vec<Value>>>,
    activity: Activity,
}

impl Requests {
    async fn answer(self, request: Request<Incoming>) -> Result<Answer, Refusal> {
        // Hostitel to kontroluje také, ale webová stránka se nemá dostat ani k němu.
        refuse_browsers(request.headers())?;
        if is_list(&request) {
            return self.list(request).await;
        }
        let connection = self.clone().connection().await.ok_or_else(Refusal::unreachable)?;
        self.send(&connection, request).await
    }

    /// Pošle požadavek hostiteli. Model se do konce odpovědi počítá za používaný.
    pub(crate) async fn send<B>(
        &self,
        live: &Arc<Live>,
        request: Request<B>,
    ) -> Result<Answer, Refusal>
    where
        B: Body<Data = Bytes, Error: Into<Box<dyn std::error::Error + Send + Sync>>>
            + Send
            + 'static,
    {
        let busy = (!is_list(&request)).then(|| self.activity.begin());
        let answer = forward(live, request).await?;
        Ok(answer.map(|body| Guarded::new(body, busy).boxed_unsync()))
    }

    /// Seznam modelů. Není-li poskytovatel dostupný, vrátí poslední známý.
    async fn list(self, request: Request<Incoming>) -> Result<Answer, Refusal> {
        let source = || self.names.as_ref().and_then(|(store, device)| store.name_of(*device));
        let last = || self.last.lock().unwrap_or_else(PoisonError::into_inner);
        let known = last().clone();
        let wait = if known.is_empty() { REQUEST_WAIT } else { LIST_WAIT };
        let connection = timeout(wait, self.clone().connection()).await.ok().flatten();
        let answer = match connection {
            Some(connection) => forward(&connection, request).await,
            None => Err(Refusal::unreachable()),
        };
        match answer {
            Ok(answer) if answer.status().is_success() => {
                adapt_list(answer, |models| {
                    if !models.is_empty() {
                        last().clone_from(models);
                    }
                    name_source(models, source().as_deref());
                })
                .await
            }
            Err(_) if !known.is_empty() => Ok(offline_list(known, source().as_deref())),
            answer => answer,
        }
    }

    /// Zkrátí čekání na další pokus o spojení.
    pub(crate) fn wake(&self) {
        self.wake.notify_one();
    }

    /// Spojení s hostitelem. Když právě není, chvíli na něj počká.
    pub(crate) async fn connection(mut self) -> Option<Arc<Live>> {
        if self.link.borrow().is_none() {
            self.wake();
        }
        match timeout(REQUEST_WAIT, self.link.wait_for(Option::is_some)).await {
            Ok(Ok(link)) => link.clone(),
            _ => None,
        }
    }
}
