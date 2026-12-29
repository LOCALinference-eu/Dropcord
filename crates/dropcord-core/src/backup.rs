//! Záloha: jedna místní adresa, za kterou je víc poskytovatelů v pořadí podle uživatele.
//!
//! Požadavek dostane první, kdo může odpovědět. Když odmítne nebo se ztratí dřív, než začne
//! odpovídat, dostane tentýž požadavek další. Rozepsaná odpověď se jinam nepřenáší: text by
//! nenavazoval a volání nástroje by se mohlo provést dvakrát.
//!
//! Komu se smí posílat, určuje výhradně uživatel, viz [`ClientStore::set_backup`].
//!
//! [`ClientStore::set_backup`]: crate::ClientStore::set_backup

use std::{
    collections::HashMap,
    net::SocketAddr,
    sync::{Arc, Mutex, MutexGuard},
    time::Duration,
};

use http_body_util::{BodyExt, Full, Limited};
use hyper::{
    Method, Request, Response, StatusCode,
    body::{Bytes, Incoming},
    header::RETRY_AFTER,
};
use serde_json::Value;
use tokio::{
    net::TcpListener,
    sync::watch,
    task::JoinSet,
    time::{Instant, sleep},
};

use crate::{
    ClientStatus, Error, HostLink, Models, Offer, RelayState, Result, SWITCHING, ServedModel,
    client::{REQUEST_WAIT, Requests},
    forward::{Guarded, accept},
    gateway::{Answer, Refusal, full, read_body, refuse_browsers},
    host::replace,
    models::{UNKNOWN_CONTEXT, limit_context},
    network::silence,
    served::{adapt_list, is_list, text},
};

/// Po jaké době klidu se konverzace vrátí k prvnímu v pořadí. Každý přesun znamená, že nový
/// poskytovatel čte celou konverzaci od začátku.
const QUIET: Duration = Duration::from_secs(5 * 60);
/// Jak dlouho dostane přednost ten, ke komu se spojení teprve navazuje.
const HEAD_START: Duration = Duration::from_secs(2);
/// Jak dlouho se vynechá, kdo odmítl a neřekl, kdy to zkusit znovu.
const REST: Duration = Duration::from_secs(15);
/// Pozastavení a chybějící model ukáže do pár sekund i nabídka, ta je pak přesnější.
const REST_UNTIL_OFFER: Duration = Duration::from_secs(6);
/// Delší čekání se zkracuje, poskytovatel mohl limit mezitím změnit.
const REST_MAX: Duration = Duration::from_secs(10 * 60);
/// Odmítnutí s takto krátkým čekáním je jen chvilkový souběh, konverzace se kvůli němu nestěhuje.
const MOMENT: Duration = Duration::from_secs(2);
const TICK: Duration = Duration::from_secs(1);
/// Největší odmítnutí nebo seznam modelů.
const MAX_SHORT: usize = 1 << 20;

/// Poskytovatel za společnou adresou, viz [`crate::Client::source`].
#[derive(Clone)]
pub struct Source {
    pub(crate) name: String,
    pub(crate) status: watch::Receiver<ClientStatus>,
    pub(crate) requests: Requests,
}

/// Komu by teď šel další požadavek.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct BackupStatus {
    /// `None`, když nemůže odpovědět nikdo.
    pub now: Option<String>,
    /// Poskytovatelé, kteří mají v pořadí přednost, a proč se přesto vynechají.
    pub skipped: Vec<(String, String)>,
    pub model: Option<ServedModel>,
    /// Nejkratší kontext ze všech zapojených. Delší se nikomu neslibuje.
    pub context: Option<u64>,
}

/// Běžící společná adresa.
pub struct Backup {
    local_addr: SocketAddr,
    sources: watch::Sender<Vec<Source>>,
    status: watch::Receiver<BackupStatus>,
    _tasks: JoinSet<()>,
}

impl Backup {
    /// Otevře místní port. Poskytovatele dodá [`Backup::set_sources`].
    pub async fn start(listen: SocketAddr) -> Result<Self> {
        if !listen.ip().is_loopback() {
            return Err(Error::NotLoopback(listen));
        }
        let listen_error = |source| Error::Listen { addr: listen, source };
        let listener = TcpListener::bind(listen).await.map_err(listen_error)?;
        let local_addr = listener.local_addr().map_err(listen_error)?;
        let sources = watch::Sender::new(Vec::new());
        let status = watch::Sender::new(BackupStatus::default());
        let receiver = status.subscribe();
        let switch = Arc::new(Switch { sources: sources.subscribe(), state: Mutex::default() });

        let mut tasks = JoinSet::new();
        let shown = switch.clone();
        tasks.spawn(async move {
            loop {
                let new = shown.status();
                status.send_if_modified(|old| replace(old, new));
                sleep(TICK).await;
            }
        });
        tasks.spawn(accept(listener, move |request| switch.clone().answer(request)));
        Ok(Self { local_addr, sources, status: receiver, _tasks: tasks })
    }

    /// Určí poskytovatele a jejich pořadí. Platí hned, i pro otevřená spojení aplikací.
    pub fn set_sources(&self, sources: Vec<Source>) {
        self.sources.send_replace(sources);
    }

    pub fn local_addr(&self) -> SocketAddr {
        self.local_addr
    }

    pub fn status(&self) -> watch::Receiver<BackupStatus> {
        self.status.clone()
    }
}

impl Drop for Backup {
    /// Otevřená spojení aplikací mohou zálohu přežít a nesmí pak už nikam posílat.
    fn drop(&mut self) {
        self.sources.send_replace(Vec::new());
    }
}

/// Proč poskytovatel teď nemůže odpovědět.
struct Problem {
    reason: String,
    /// Může se to vyřešit samo během chvíle, takže má smysl počkat.
    brief: bool,
}

impl Source {
    fn problem(&self) -> Option<Problem> {
        let status = self.status.borrow();
        let problem = |reason: &str, brief| Some(Problem { reason: reason.to_owned(), brief });
        if status.relay == RelayState::Denied {
            return problem("the relay rejected its link", false);
        }
        if status.relay == RelayState::Outdated {
            return problem("this Dropcord is too old for its relay server, update it", false);
        }
        match status.host {
            HostLink::Connected(_) => {}
            HostLink::Connecting => return problem("connecting", true),
            HostLink::Unreachable => return problem("not reachable", true),
            HostLink::Denied => return problem("this device is not allowed", false),
        }
        match &status.offer {
            Offer::Model(model) if model.id == Models::AUTO => None,
            // Jméno modelu by u dalšího v pořadí neplatilo.
            Offer::Model(_) => problem("it shares only models chosen by name", false),
            Offer::Nothing => problem("no model is loaded", false),
            Offer::Refused(reason) => problem(reason, false),
            Offer::Unknown => problem("connecting", true),
        }
    }

    fn is_connecting(&self) -> bool {
        let status = self.status.borrow();
        match status.host {
            HostLink::Connecting => {
                !matches!(status.relay, RelayState::Denied | RelayState::Outdated)
            }
            HostLink::Connected(_) => status.offer == Offer::Unknown,
            _ => false,
        }
    }
}

#[derive(Default)]
struct State {
    /// Komu patří rozdělaná konverzace.
    current: Option<String>,
    /// Pořadí změny `current`, aby konec staré odpovědi nezměnil údaje nového poskytovatele.
    change: u64,
    /// Kolik požadavků u něj právě běží a kdy skončil poslední.
    active: usize,
    last: Option<Instant>,
    /// Kdo odmítl, do kdy se vynechá a proč.
    resting: HashMap<String, (Instant, String)>,
    /// Naposledy známé délky kontextu. Platí i u toho, kdo je právě vypnutý.
    contexts: HashMap<String, Option<u64>>,
}

struct Switch {
    sources: watch::Receiver<Vec<Source>>,
    state: Mutex<State>,
}

/// Odmítnutí, po kterém má smysl zkusit dalšího poskytovatele.
struct Refused {
    code: String,
    reason: String,
    wait: Option<Duration>,
    /// Jak odmítnutí přišlo. `None`, když se poskytovatel neozval.
    answer: Option<Box<Response<Bytes>>>,
}

impl Refused {
    fn lost() -> Self {
        let reason = "the connection was lost".to_owned();
        Self { code: String::new(), reason, wait: None, answer: None }
    }

    /// Souběh, který za okamžik pomine. Konverzace se kvůli němu nestěhuje.
    fn is_brief(&self) -> bool {
        self.code == "rate_limit_exceeded" && self.wait.is_some_and(|wait| wait <= MOMENT)
    }

    fn rest(&self) -> Duration {
        match self.code.as_str() {
            "sharing_paused" | "device_paused" | "model_not_loaded" => REST_UNTIL_OFFER,
            _ => self.wait.unwrap_or(REST).min(REST_MAX),
        }
    }
}

/// Zeptá se jednoho poskytovatele. Chyba v samotném požadavku je odpověď, jinde by dopadl stejně.
async fn ask(source: &Source, request: Request<Full<Bytes>>) -> Result<Answer, Refused> {
    let connection = source.requests.clone().connection().await.ok_or_else(Refused::lost)?;
    let answer = tokio::select! {
        answer = source.requests.send(&connection, request) => answer.map_err(|_| Refused::lost())?,
        // Spojení se vzdá až po delší době, poslat požadavek jinam jde bez rizika hned.
        () = silence(&connection.conn) => return Err(Refused::lost()),
    };
    let (status, wait) = (answer.status(), answer.headers().get(RETRY_AFTER));
    let elsewhere = [
        StatusCode::FORBIDDEN,
        StatusCode::NOT_FOUND,
        StatusCode::TOO_MANY_REQUESTS,
        StatusCode::BAD_GATEWAY,
        StatusCode::SERVICE_UNAVAILABLE,
        StatusCode::GATEWAY_TIMEOUT,
    ];
    if !elsewhere.contains(&status) {
        return Ok(answer);
    }
    let wait = wait.and_then(|wait| wait.to_str().ok()?.parse().ok()).map(Duration::from_secs);
    let (head, body) = answer.into_parts();
    let body = Limited::new(body, MAX_SHORT).collect().await.map_err(|_| Refused::lost())?;
    let body = body.to_bytes();
    let error = serde_json::from_slice::<Value>(&body).unwrap_or_default();
    let code = error["error"]["code"].as_str().unwrap_or_default().to_owned();
    let reason = text(&error["error"]["message"]).unwrap_or_else(|| format!("error {status}"));
    let answer = Response::from_parts(head, body);
    // Neznámá adresa je chyba aplikace, kdežto model může mít někdo jiný.
    if status == StatusCode::NOT_FOUND && code != "model_not_found" {
        return Ok(answer.map(full));
    }
    Err(Refused { code, reason, wait, answer: Some(Box::new(answer)) })
}

/// Drží konverzaci u poskytovatele, dokud neskončí odpověď.
struct Turn {
    switch: Arc<Switch>,
    change: u64,
}

impl Drop for Turn {
    fn drop(&mut self) {
        let mut state = self.switch.state();
        if state.change == self.change {
            state.active -= 1;
            state.last = Some(Instant::now());
        }
    }
}

impl Switch {
    fn state(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    /// Poskytovatelé v pořadí, v jakém se mají zkoušet. Rozdělaná konverzace zůstává, kde je.
    fn order(&self) -> Vec<Source> {
        let mut sources = self.sources.borrow().clone();
        let state = self.state();
        let busy = state.active > 0 || state.last.is_some_and(|last| last.elapsed() < QUIET);
        if busy && let Some(current) = &state.current {
            sources.sort_by_key(|source| source.name != *current);
        }
        sources
    }

    fn resting(&self, source: &Source) -> Option<String> {
        let state = self.state();
        let (until, reason) = state.resting.get(&source.name)?;
        (Instant::now() < *until).then(|| reason.clone())
    }

    fn pick<'a>(&self, sources: &'a [Source]) -> Option<&'a Source> {
        let ready = || sources.iter().filter(|source| source.problem().is_none());
        // Kdo nedávno odmítl, je pořád lepší než nikdo.
        ready().find(|source| self.resting(source).is_none()).or_else(|| ready().next())
    }

    /// Nejkratší kontext. Kdo ho neuvádí, u toho se počítá s opatrným odhadem.
    fn context(&self) -> Option<u64> {
        let sources = self.sources.borrow().clone();
        let mut state = self.state();
        let known = |name: &String| sources.iter().any(|source| source.name == *name);
        state.contexts.retain(|name, _| known(name));
        state.resting.retain(|name, _| known(name));
        for source in &sources {
            if let Offer::Model(model) = &source.status.borrow().offer {
                state.contexts.insert(source.name.clone(), model.context);
            }
        }
        let known = state.contexts.values().any(Option::is_some);
        let lengths = state.contexts.values().map(|length| length.unwrap_or(UNKNOWN_CONTEXT));
        lengths.min().filter(|_| known)
    }

    fn status(&self) -> BackupStatus {
        let order = self.order();
        let context = self.context();
        let now = self.pick(&order);
        let sources = self.sources.borrow().clone();
        let before = sources.iter().take_while(|source| now.is_none_or(|n| n.name != source.name));
        let skipped = before.map(|source| {
            let reason = source.problem().map(|problem| problem.reason);
            let reason = reason.or_else(|| self.resting(source)).unwrap_or_else(|| {
                "available again, used after 5 minutes without requests".to_owned()
            });
            (source.name.clone(), reason)
        });
        let model = now.and_then(|source| match &source.status.borrow().offer {
            Offer::Model(model) => Some(ServedModel { context, ..model.clone() }),
            _ => None,
        });
        BackupStatus {
            skipped: skipped.collect(),
            now: now.map(|source| source.name.clone()),
            model,
            context,
        }
    }

    async fn answer(self: Arc<Self>, request: Request<Incoming>) -> Result<Answer, Refusal> {
        refuse_browsers(request.headers())?;
        let (head, body) = request.into_parts();
        // Celý, protože ho možná bude potřeba poslat znovu.
        let body = Full::new(read_body(body).await?);
        let request = Request::from_parts(head, body);
        let is_list = is_list(&request);

        let start = Instant::now();
        let mut refused: Vec<(String, Refused)> = Vec::new();
        let mut moves = request.method() == Method::POST;
        while let Some(source) = self.next(&refused, start).await {
            let turn = moves.then(|| self.begin(&source.name));
            match ask(&source, request.clone()).await {
                Ok(answer) if is_list => return self.adapt_list(answer).await,
                Ok(answer) => return Ok(answer.map(|body| Guarded::new(body, turn).boxed_unsync())),
                Err(refusal) => {
                    if refusal.is_brief() {
                        moves = false;
                    } else {
                        let rest = (Instant::now() + refusal.rest(), refusal.reason.clone());
                        self.state().resting.insert(source.name.clone(), rest);
                    }
                    refused.push((source.name, refusal));
                }
            }
        }
        self.nobody(refused)
    }

    /// Další, koho zkusit. Když nikdo připravený není, chvíli počká na ty, kdo se připojují.
    async fn next(&self, refused: &[(String, Refused)], start: Instant) -> Option<Source> {
        let mut woken = false;
        loop {
            let mut left = self.order();
            left.retain(|source| refused.iter().all(|(name, _)| *name != source.name));
            if let Some(found) = self.pick(&left) {
                let mut preferred = left.iter().take_while(|source| source.name != found.name);
                if start.elapsed() >= HEAD_START || !preferred.any(Source::is_connecting) {
                    return Some(found.clone());
                }
            } else {
                left.retain(|source| source.problem().is_none_or(|problem| problem.brief));
                if left.is_empty() || start.elapsed() >= REQUEST_WAIT {
                    return None;
                }
                if !std::mem::replace(&mut woken, true) {
                    left.iter().for_each(|source| source.requests.wake());
                }
            }
            sleep(Duration::from_millis(100)).await;
        }
    }

    /// Konverzace patří tomuto poskytovateli, dokud nenastane delší klid.
    fn begin(self: &Arc<Self>, name: &str) -> Turn {
        let mut state = self.state();
        if state.current.as_deref() != Some(name) {
            state.current = Some(name.to_owned());
            state.change += 1;
            state.active = 0;
        }
        state.active += 1;
        Turn { switch: self.clone(), change: state.change }
    }

    /// V seznamu nechá jen `auto`, jiný název by u dalšího poskytovatele neplatil.
    async fn adapt_list(&self, answer: Answer) -> Result<Answer, Refusal> {
        adapt_list(answer, |models| {
            models.retain(|model| model["id"] == Models::AUTO);
            for model in models {
                // Pokaždé může odpovědět někdo jiný, proto bez názvu modelu a zdroje.
                model["name"] = SWITCHING.into();
                if let Some(context) = self.context() {
                    limit_context(model, context);
                }
            }
        })
        .await
    }

    /// Neodpověděl nikdo. Shodný důvod předá, jak přišel, jinak vyjmenuje všechny.
    fn nobody(&self, mut refused: Vec<(String, Refused)>) -> Result<Answer, Refusal> {
        // Příště se začne zase od prvního v pořadí, ne od posledního neúspěšného.
        self.state().current = None;
        let sources = self.sources.borrow().clone();
        let same = refused.windows(2).all(|pair| pair[0].1.code == pair[1].1.code);
        if !refused.is_empty() && refused.len() == sources.len() && same {
            let answer = refused.swap_remove(0).1.answer.ok_or_else(Refusal::unreachable)?;
            return Ok(answer.map(full));
        }
        let reasons = sources.iter().map(|source| {
            let tried = refused.iter().find(|(name, _)| *name == source.name);
            let reason = tried.map(|(_, refusal)| refusal.reason.clone());
            let reason = reason.or_else(|| Some(source.problem()?.reason));
            format!("{}: {}", source.name, reason.unwrap_or_else(|| "not reachable".to_owned()))
        });
        let reasons: Vec<_> = reasons.collect();
        let message = format!("no provider can answer right now ({})", reasons.join("; "));
        Err(Refusal::new(StatusCode::SERVICE_UNAVAILABLE, "no_provider_available", message))
    }
}
