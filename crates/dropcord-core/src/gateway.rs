//! HTTP gateway mezi tunelem a inferenčním enginem.
//!
//! Zařízení je ověřené tunelem, gateway tedy jen rozhoduje, co smí. K enginu projdou
//! výhradně vyjmenované cesty a tělo, které prošlo přes [`crate::request::prepare`].

use std::{
    convert::Infallible,
    io,
    net::SocketAddr,
    pin::Pin,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, AtomicUsize, Ordering},
    },
    task::{Context, Poll, ready},
    time::Duration,
};

use http_body_util::{BodyExt, Full, LengthLimitError, Limited, combinators::UnsyncBoxBody};
use hyper::{
    HeaderMap, Method, Request, Response, StatusCode,
    body::{Body, Bytes, Frame, Incoming},
    header::{
        ACCEPT, AUTHORIZATION, CONTENT_ENCODING, CONTENT_TYPE, HOST, HeaderValue, ORIGIN,
        RETRY_AFTER,
    },
    service::service_fn,
};
use hyper_util::rt::{TokioIo, TokioTimer};
use iroh::EndpointId;
use serde_json::{Value, json};
use tokio::{
    io::{AsyncRead, AsyncWrite, ReadBuf},
    net::TcpStream,
    sync::{OwnedSemaphorePermit, Semaphore},
    task::JoinSet,
    time::{Instant, Sleep, sleep, timeout, timeout_at},
};

use crate::{
    Slowed,
    disclosure::Disclosure,
    limits::{Limiter, Meter, Spent},
    models::{EngineModel, OMLX_STATUS_PATH, add_omlx_status, choose, is_omlx, offer, read},
    request::{Endpoint, prepare},
    usage::EventStream,
};

/// Agenti posílají celý kontext znovu a obrázky jsou v base64, proto takto velké.
const MAX_REQUEST: usize = 32 << 20;
const MAX_ANSWER: usize = 64 << 20;
const REQUEST_TIMEOUT: Duration = Duration::from_secs(120);
pub(crate) const IDLE_TIMEOUT: Duration = Duration::from_secs(75);
const ENGINE_CONNECT_TIMEOUT: Duration = Duration::from_secs(5);
const LIST_TIMEOUT: Duration = Duration::from_secs(10);
const FIND_TIMEOUT: Duration = Duration::from_secs(3);
/// Výchozí porty: Basalt, Gufo a llama.cpp, vLLM a hipEngine, Halogen, LM Studio, Ollama.
/// Halogen se hledá dál, ale v textech pro uživatele ho nahradilo Gufo.
const USUAL_PORTS: [u16; 5] = [8080, 8000, 8731, 1234, 11434];
const QUEUE_TIMEOUT: Duration = Duration::from_secs(300);
/// Jak často se engine ptáme, zda už poskytovatel model nepoužívá.
const ACTIVITY_INTERVAL: Duration = Duration::from_millis(500);
/// Agent poskytovatele mezi požadavky chvíli pracuje, třeba spouští testy. Tak krátká
/// přestávka ještě neznamená, že model nepotřebuje.
const OWNER_PAUSE: Duration = Duration::from_secs(3);
/// Jak dlouho smí zařízení neodebírat připravená data. Do té doby drží místo v enginu.
const STALL_TIMEOUT: Duration = Duration::from_secs(60);
/// Kolik dotazů na seznam modelů smí k enginu najednou. Nevztahují se na ně limity zařízení.
const PARALLEL_LISTS: usize = 4;
/// Vyrovnávací paměť jednoho spojení. Výchozích 400 kB by zařízení mohlo mnohokrát znásobit.
const BUFFER: usize = 64 << 10;

type BoxError = Box<dyn std::error::Error + Send + Sync>;
type AnswerBody = UnsyncBoxBody<Bytes, hyper::Error>;
pub(crate) type Answer = Response<AnswerBody>;

/// Inferenční engine s rozhraním kompatibilním s OpenAI.
#[derive(Clone)]
pub struct Engine {
    pub addr: SocketAddr,
    /// Klíč, pokud ho engine vyžaduje. Klienti ho nikdy neuvidí.
    pub api_key: Option<String>,
    /// Kolik požadavků engine počítá současně. Další čekají ve frontě.
    pub parallel: usize,
    /// Model, který poskytovatel vybral ručně. Nutné u enginu, který nehlásí, co má načtené.
    pub model: Option<String>,
}

/// Zařízení se tu dozví jen vlastní spotřebu, `?since=` je první den, který ho zajímá.
pub(crate) const USAGE_PATH: &str = "/dropcord/usage";
/// Vlastní limity zařízení. Zvlášť, protože starší klient by rozšířenou spotřebu nepřečetl.
pub(crate) const LIMITS_PATH: &str = "/dropcord/limits";

pub(crate) struct Gateway {
    engine: Engine,
    /// Mění se za běhu, na rozdíl od ostatních údajů o enginu.
    model: Mutex<Option<String>>,
    /// Semafor obsluhuje čekající v pořadí, v jakém přišli.
    slots: Arc<Semaphore>,
    lists: Semaphore,
    /// Dokud model používá poskytovatel sám, ostatní počkají.
    owner_first: AtomicBool,
    /// Poskytovatel právě mění model, viz [`crate::Switching`].
    switching: AtomicBool,
    /// Kolik požadavků zařízení právě počítá engine.
    sent: Arc<AtomicUsize>,
    pub(crate) limiter: Arc<Limiter>,
}

impl Gateway {
    pub(crate) fn new(engine: Engine, limiter: Limiter) -> Self {
        let slots = Arc::new(Semaphore::new(engine.parallel.clamp(1, Semaphore::MAX_PERMITS)));
        let model = Mutex::new(engine.model.clone());
        let lists = Semaphore::new(PARALLEL_LISTS);
        Self {
            engine,
            model,
            slots,
            lists,
            owner_first: AtomicBool::default(),
            switching: AtomicBool::default(),
            sent: Arc::default(),
            limiter: Arc::new(limiter),
        }
    }

    pub(crate) fn choose_model(&self, model: Option<String>) {
        *self.model.lock().unwrap_or_else(|poisoned| poisoned.into_inner()) = model;
    }

    pub(crate) fn set_owner_first(&self, owner_first: bool) {
        self.owner_first.store(owner_first, Ordering::Relaxed);
    }

    pub(crate) fn set_switching(&self, switching: bool) {
        self.switching.store(switching, Ordering::Relaxed);
    }

    async fn wait_for_switch(&self) {
        while self.switching.load(Ordering::Relaxed) {
            sleep(ACTIVITY_INTERVAL).await;
        }
    }

    /// Počká, dokud engine počítá něco, co nepřišlo od zařízení. Když engine nehlásí, co dělá,
    /// nečeká se.
    async fn wait_for_owner(&self) {
        let mut used = None;
        while self.owner_first.load(Ordering::Relaxed) {
            let sent = self.sent.load(Ordering::Relaxed);
            let Some(running) = self.engine.running().await else { return };
            if running > sent {
                used = Some(Instant::now());
            } else if used.is_none_or(|used| used.elapsed() >= OWNER_PAUSE) {
                return;
            }
            sleep(ACTIVITY_INTERVAL).await;
        }
    }

    fn chosen_model(&self) -> Option<String> {
        self.model.lock().unwrap_or_else(|poisoned| poisoned.into_inner()).clone()
    }

    /// Obslouží jedno HTTP spojení. Když ho klient zavře, zahodí se i rozpracovaný
    /// požadavek a s ním spojení k enginu, který tak přestane počítat.
    pub(crate) async fn serve(
        self: Arc<Self>,
        device: EndpointId,
        stream: impl AsyncRead + AsyncWrite + Send + Unpin + 'static,
    ) {
        let service = service_fn(move |request| {
            let gateway = self.clone();
            async move {
                let answer = gateway.answer(device, request).await;
                Ok::<_, Infallible>(answer.unwrap_or_else(Refusal::into_answer))
            }
        });
        let _ = hyper::server::conn::http1::Builder::new()
            .timer(TokioTimer::new())
            .header_read_timeout(IDLE_TIMEOUT)
            .max_buf_size(BUFFER)
            .serve_connection(TokioIo::new(Impatient::new(stream)), service)
            .await;
    }

    async fn answer(
        &self,
        device: EndpointId,
        request: Request<Incoming>,
    ) -> Result<Answer, Refusal> {
        refuse_browsers(request.headers())?;
        let path = request.uri().path();
        if path == "/v1/models" && request.method() == Method::GET {
            return self.models(device).await;
        }
        if path == USAGE_PATH && request.method() == Method::GET {
            let since = request.uri().query().and_then(|query| query.strip_prefix("since="));
            let since = since.and_then(|day| day.parse().ok()).unwrap_or(0);
            let days = self.limiter.history().of(device, since);
            return Ok(json_answer(StatusCode::OK, &json!(days)));
        }
        if path == LIMITS_PATH && request.method() == Method::GET {
            // Jiný program na stejném zařízení se ptá bez údaje a ten dosavadní nemění.
            let told = request.uri().query().and_then(|query| query.strip_prefix("slowed="));
            if let Some(slowed) = told.and_then(Slowed::from_name) {
                self.limiter.report_slowed(device, slowed);
            }
            let allowance = self.limiter.allowance(device).ok_or_else(Refusal::device)?;
            return Ok(json_answer(StatusCode::OK, &json!(allowance)));
        }
        match Endpoint::from_path(path) {
            Some(endpoint) if request.method() == Method::POST => {
                self.generate(device, endpoint, request).await
            }
            _ => Err(Refusal::new(
                StatusCode::NOT_FOUND,
                "not_found",
                format!("{} {path} is not available", request.method()),
            )),
        }
    }

    async fn models(&self, device: EndpointId) -> Result<Answer, Refusal> {
        let policy = self.limiter.policy(device)?;
        let _turn = self.lists.acquire().await;
        let offered =
            offer(self.engine.list().await?, self.chosen_model().as_deref(), &policy.models);
        Ok(json_answer(StatusCode::OK, &json!({"object": "list", "data": offered})))
    }

    async fn generate(
        &self,
        device: EndpointId,
        endpoint: Endpoint,
        request: Request<Incoming>,
    ) -> Result<Answer, Refusal> {
        let mut meter = self.limiter.admit(device)?;
        let policy = self.limiter.policy(device)?;
        let path = request.uri().path().to_owned();
        let body = read_json(request).await?;
        let prepared = prepare(endpoint, &body, &policy)?;
        drop(body);

        let deadline = Instant::now() + QUEUE_TIMEOUT;
        let busy = || {
            let message = "the engine is busy, try again later";
            Refusal::new(StatusCode::SERVICE_UNAVAILABLE, "queue_timeout", message)
        };
        let slot = match timeout_at(deadline, self.slots.clone().acquire_owned()).await {
            Ok(Ok(slot)) => slot,
            _ => return Err(busy()),
        };
        let waits = async {
            self.wait_for_owner().await;
            self.wait_for_switch().await;
        };
        timeout_at(deadline, waits).await.map_err(|_| busy())?;
        // Poskytovatel mohl mezitím sdílení pozastavit nebo zařízení odebrat.
        self.limiter.policy(device)?;
        // Ověřuje se až po čekání ve frontě: požadavek na model, který poskytovatel mezitím
        // vyměnil, by ho engine přiměl načíst zpátky.
        let model =
            choose(self.engine.list().await?, self.chosen_model().as_deref(), &prepared.model)?;
        // Od této chvíle se počítá i přerušený požadavek. Token má zhruba 4 bajty.
        let input_estimate = prepared.size() as u64 / 4;
        meter.spent = Some(Spent { model: model.0.clone(), input_estimate, ..Spent::default() });
        let hide_usage = prepared.hide_usage;
        let disclosure = Disclosure::new(&model);
        let body = prepared.for_model(&model).into();
        let counted = Counted::new(&self.sent);
        let sent = self.engine.send(Method::POST, &path, Some(body)).await;
        let (response, connection) = sent.inspect_err(|_| meter.spent = None)?;

        let status = response.status();
        let content_type = response.headers().get(CONTENT_TYPE).cloned();
        let is_stream = content_type
            .as_ref()
            .is_some_and(|kind| kind.as_bytes().starts_with(b"text/event-stream"));
        let body = if status.is_success() && is_stream {
            Metered {
                engine: Some(response.into_body()),
                events: EventStream::new(hide_usage, disclosure),
                meter,
                _slot: slot,
                _connection: connection,
                _counted: counted,
            }
            .boxed_unsync()
        } else {
            let body = collect(response).await?;
            if !status.is_success() {
                meter.spent = None;
                return Err(disclosure.refusal(status, &body));
            }
            if let (Some(spent), Ok(value)) = (&mut meter.spent, serde_json::from_slice(&body)) {
                spent.read(&value);
            }
            full(disclosure.rename(body.into()).into())
        };
        let mut answer = Response::new(body);
        *answer.status_mut() = status;
        if let Some(content_type) = content_type {
            answer.headers_mut().insert(CONTENT_TYPE, content_type);
        }
        Ok(answer)
    }
}

/// Místní port klienta je dostupný i webovým stránkám v jeho prohlížeči. Stránka se
/// prozradí hlavičkou `Origin`, podvržené DNS cizím jménem v `Host`.
pub(crate) fn refuse_browsers(headers: &HeaderMap) -> Result<(), Refusal> {
    let host = headers.get(HOST).and_then(|host| host.to_str().ok()).unwrap_or_default();
    let name = host.rsplit_once(':').map_or(host, |(name, port)| {
        if port.bytes().all(|byte| byte.is_ascii_digit()) { name } else { host }
    });
    let local = ["127.0.0.1", "localhost", "[::1]"].iter().any(|n| name.eq_ignore_ascii_case(n));
    // `Origin` u jednoduchého dotazu GET chybí, třeba když stránka místní adresu vydává za obrázek.
    let own = |site: &HeaderValue| site == "none" || site == "same-origin";
    let foreign = headers.get("sec-fetch-site").is_some_and(|site| !own(site));
    if !local || foreign || headers.contains_key(ORIGIN) {
        return Err(Refusal::new(
            StatusCode::FORBIDDEN,
            "browser_refused",
            "requests from web pages are not allowed",
        ));
    }
    Ok(())
}

async fn read_json(request: Request<Incoming>) -> Result<Bytes, Refusal> {
    let headers = request.headers();
    // Jiný typ by prohlížeč poslal i bez svolení, a mohl by tak obejít kontrolu `Origin`.
    let kind = headers.get(CONTENT_TYPE).and_then(|kind| kind.to_str().ok()).unwrap_or_default();
    let kind = kind.split(';').next().unwrap_or_default().trim();
    if !kind.eq_ignore_ascii_case("application/json") || headers.contains_key(CONTENT_ENCODING) {
        return Err(Refusal::new(
            StatusCode::UNSUPPORTED_MEDIA_TYPE,
            "invalid_request",
            "the body must be uncompressed application/json",
        ));
    }
    read_body(request.into_body()).await
}

pub(crate) async fn read_body(body: Incoming) -> Result<Bytes, Refusal> {
    let body = Limited::new(body, MAX_REQUEST).collect();
    match timeout(REQUEST_TIMEOUT, body).await {
        Ok(Ok(body)) => Ok(body.to_bytes()),
        Ok(Err(err)) if err.is::<LengthLimitError>() => Err(Refusal::new(
            StatusCode::PAYLOAD_TOO_LARGE,
            "body_too_large",
            format!("the request is larger than {} MB", MAX_REQUEST >> 20),
        )),
        Ok(Err(_)) => Err(Refusal::invalid("the request body did not arrive complete")),
        Err(_) => Err(Refusal::new(
            StatusCode::REQUEST_TIMEOUT,
            "request_timeout",
            "the request body did not arrive in time",
        )),
    }
}

/// Vynechá enginy bez modelů a dopředu dá ty, které mají model načtený.
fn worth_sharing(
    mut engines: Vec<(SocketAddr, Vec<EngineModel>)>,
) -> Vec<(SocketAddr, Vec<EngineModel>)> {
    engines.retain(|(_, models)| !models.is_empty());
    engines.sort_by_key(|(_, models)| !models.iter().any(|model| model.loaded == Some(true)));
    engines
}

impl Engine {
    /// Najde enginy běžící na tomto počítači i s jejich modely. Ptá se bez klíče a jen na seznam
    /// modelů. Engine bez modelů není co sdílet, proto ve výsledku není.
    pub async fn find() -> Vec<(SocketAddr, Vec<EngineModel>)> {
        let mut searches = JoinSet::new();
        for (order, port) in USUAL_PORTS.into_iter().enumerate() {
            let addr = SocketAddr::from(([127, 0, 0, 1], port));
            searches.spawn(async move {
                let engine = Engine { addr, api_key: None, parallel: 1, model: None };
                let models = timeout(FIND_TIMEOUT, engine.models()).await.ok()?.ok()?;
                Some((order, (addr, models)))
            });
        }
        let mut found: Vec<_> = searches.join_all().await.into_iter().flatten().collect();
        found.sort_unstable_by_key(|(order, _)| *order);
        worth_sharing(found.into_iter().map(|(_, engine)| engine).collect())
    }

    /// Modely enginu včetně nenačtených. Dotaz žádný model nenačte.
    pub async fn models(&self) -> crate::Result<Vec<EngineModel>> {
        let list = self.list().await.map_err(|_| crate::Error::Engine(self.addr))?;
        Ok(read(list, self.model.as_deref()).into_iter().map(|(model, _)| model).collect())
    }

    /// Kolik požadavků engine právě počítá a kolik jich u něj čeká, ať přišly odkudkoli.
    /// `None`, když to nehlásí. Basalt má počty ve `/v1/status`, llama.cpp stav míst ve `/slots`.
    pub async fn running(&self) -> Option<usize> {
        if let Ok(status) = self.read("/v1/status").await {
            let count = |name: &str| status["concurrency"][name].as_u64();
            if let Some(running) = count("running") {
                return usize::try_from(running + count("queued").unwrap_or(0)).ok();
            }
        }
        let slots = self.read("/slots").await.ok()?;
        let busy = |slot: &Value| slot["is_processing"].as_bool();
        let busy: Option<Vec<bool>> = slots.as_array()?.iter().map(busy).collect();
        Some(busy?.into_iter().filter(|busy| *busy).count())
    }

    pub(crate) async fn list(&self) -> Result<Vec<Value>, Refusal> {
        let models = match self.read("/v1/models").await?["data"].take() {
            Value::Array(models) => models,
            _ => return Err(Refusal::engine()),
        };
        if !is_omlx(&models) {
            return Ok(models);
        }
        // Starší verze tuto adresu nemá. Poskytovatel pak model vybere ručně.
        Ok(match self.read(OMLX_STATUS_PATH).await {
            Ok(status) => add_omlx_status(models, &status),
            Err(_) => models,
        })
    }

    async fn read(&self, path: &str) -> Result<Value, Refusal> {
        let load = async {
            let (response, _connection) = self.send(Method::GET, path, None).await?;
            let status = response.status();
            Ok((status, collect(response).await?))
        };
        let (status, body) = timeout(LIST_TIMEOUT, load).await.map_err(|_| Refusal::engine())??;
        if !status.is_success() {
            return Err(Refusal::engine());
        }
        serde_json::from_slice(&body).map_err(|_| Refusal::engine())
    }

    pub(crate) async fn send(
        &self,
        method: Method,
        path: &str,
        body: Option<Bytes>,
    ) -> Result<(Response<Incoming>, HttpConnection), Refusal> {
        self.try_send(method, path, body).await.map_err(|_| Refusal::engine())
    }

    async fn try_send(
        &self,
        method: Method,
        path: &str,
        body: Option<Bytes>,
    ) -> Result<(Response<Incoming>, HttpConnection), BoxError> {
        let tcp = timeout(ENGINE_CONNECT_TIMEOUT, TcpStream::connect(self.addr)).await??;
        tcp.set_nodelay(true)?;
        let (mut sender, connection) =
            hyper::client::conn::http1::handshake(TokioIo::new(tcp)).await?;
        let connection = HttpConnection::spawn(connection);

        // Hlavičky klienta se nepředávají, engine dostane jen tyto.
        let mut request = Request::builder()
            .method(method)
            .uri(path)
            .header(HOST, self.addr.to_string())
            .header(ACCEPT, "application/json, text/event-stream");
        if body.is_some() {
            request = request.header(CONTENT_TYPE, "application/json");
        }
        if let Some(key) = &self.api_key {
            let mut value = HeaderValue::try_from(format!("Bearer {key}"))?;
            value.set_sensitive(true);
            request = request.header(AUTHORIZATION, value);
        }
        let request = request.body(Full::new(body.unwrap_or_default()))?;
        Ok((sender.send_request(request).await?, connection))
    }
}

/// Spojení k serveru. Zahozením se zavře, i když odpověď ještě neskončila.
pub(crate) struct HttpConnection(tokio::task::AbortHandle);

impl HttpConnection {
    pub(crate) fn spawn(connection: impl Future<Output: Send> + Send + 'static) -> Self {
        let task = tokio::spawn(async move {
            let _ = connection.await;
        });
        Self(task.abort_handle())
    }
}

impl Drop for HttpConnection {
    fn drop(&mut self) {
        self.0.abort();
    }
}

/// Spojení se zařízením, které se přeruší, když druhá strana dlouho neodebírá data. Čeká-li se
/// naopak na engine, nic se nezapisuje a čas neběží, takže pomalému modelu nevadí.
struct Impatient<S> {
    stream: S,
    stalled: Option<Pin<Box<Sleep>>>,
}

impl<S> Impatient<S> {
    fn new(stream: S) -> Self {
        Self { stream, stalled: None }
    }

    fn check<T>(
        &mut self,
        cx: &mut Context<'_>,
        written: Poll<io::Result<T>>,
    ) -> Poll<io::Result<T>> {
        if written.is_ready() {
            self.stalled = None;
            return written;
        }
        let stalled = self.stalled.get_or_insert_with(|| Box::pin(sleep(STALL_TIMEOUT)));
        ready!(stalled.as_mut().poll(cx));
        self.stalled = None;
        Poll::Ready(Err(io::ErrorKind::TimedOut.into()))
    }
}

impl<S: AsyncRead + Unpin> AsyncRead for Impatient<S> {
    fn poll_read(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buffer: &mut ReadBuf<'_>,
    ) -> Poll<io::Result<()>> {
        Pin::new(&mut self.stream).poll_read(cx, buffer)
    }
}

impl<S: AsyncWrite + Unpin> AsyncWrite for Impatient<S> {
    fn poll_write(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        data: &[u8],
    ) -> Poll<io::Result<usize>> {
        let written = Pin::new(&mut self.stream).poll_write(cx, data);
        self.check(cx, written)
    }

    fn poll_flush(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        let written = Pin::new(&mut self.stream).poll_flush(cx);
        self.check(cx, written)
    }

    fn poll_shutdown(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        let written = Pin::new(&mut self.stream).poll_shutdown(cx);
        self.check(cx, written)
    }
}

pub(crate) async fn collect(response: Response<Incoming>) -> Result<Bytes, Refusal> {
    let body = Limited::new(response.into_body(), MAX_ANSWER).collect().await;
    Ok(body.map_err(|_| Refusal::engine())?.to_bytes())
}

/// Požadavek zařízení, který právě počítá engine.
struct Counted(Arc<AtomicUsize>);

impl Counted {
    fn new(sent: &Arc<AtomicUsize>) -> Self {
        sent.fetch_add(1, Ordering::Relaxed);
        Self(sent.clone())
    }
}

impl Drop for Counted {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::Relaxed);
    }
}

/// Streamovaná odpověď enginu, která cestou počítá spotřebu. Do svého konce nebo
/// zahození drží místo ve frontě.
struct Metered {
    engine: Option<Incoming>,
    events: EventStream,
    meter: Meter,
    _slot: OwnedSemaphorePermit,
    _connection: HttpConnection,
    _counted: Counted,
}

impl Body for Metered {
    type Data = Bytes;
    type Error = hyper::Error;

    fn poll_frame(
        self: Pin<&mut Self>,
        cx: &mut Context<'_>,
    ) -> Poll<Option<Result<Frame<Bytes>, hyper::Error>>> {
        let this = self.get_mut();
        loop {
            let Some(engine) = &mut this.engine else { return Poll::Ready(None) };
            let spent = this.meter.spent.get_or_insert_default();
            let output = match ready!(Pin::new(engine).poll_frame(cx)) {
                Some(Ok(frame)) => match frame.into_data() {
                    Ok(data) => this.events.push(&data, spent),
                    Err(_) => continue,
                },
                Some(Err(err)) => return Poll::Ready(Some(Err(err))),
                None => {
                    this.engine = None;
                    this.events.finish(spent)
                }
            };
            if !output.is_empty() {
                return Poll::Ready(Some(Ok(Frame::data(output.into()))));
            }
        }
    }
}

/// Odmítnutý požadavek. Klient dostane chybu ve formátu, kterému rozumí knihovny OpenAI
/// i Anthropic.
#[derive(Debug)]
pub(crate) struct Refusal {
    status: StatusCode,
    code: &'static str,
    message: String,
    retry_after: Option<Duration>,
}

impl Refusal {
    pub(crate) fn new(status: StatusCode, code: &'static str, message: impl Into<String>) -> Self {
        Self { status, code, message: message.into(), retry_after: None }
    }

    pub(crate) fn invalid(message: impl Into<String>) -> Self {
        Self::new(StatusCode::BAD_REQUEST, "invalid_request", message)
    }

    pub(crate) fn device() -> Self {
        Self::new(StatusCode::FORBIDDEN, "device_not_allowed", "this device is not allowed")
    }

    pub(crate) fn paused() -> Self {
        let message = "the provider paused access for this device";
        Self::new(StatusCode::FORBIDDEN, "device_paused", message)
    }

    pub(crate) fn ended() -> Self {
        let message = "your access has ended, ask the provider to extend it";
        Self::new(StatusCode::FORBIDDEN, "access_ended", message)
    }

    pub(crate) fn sharing_paused() -> Self {
        let message = "the provider paused sharing, try again later";
        // Pozastavení může skončit kdykoli, proto se agent nemá odmlčet nadlouho.
        let retry_after = Some(Duration::from_secs(30));
        Self {
            retry_after,
            ..Self::new(StatusCode::SERVICE_UNAVAILABLE, "sharing_paused", message)
        }
    }

    pub(crate) fn limit(message: &str, retry_after: Duration) -> Self {
        let retry_after = Some(retry_after);
        let status = StatusCode::TOO_MANY_REQUESTS;
        Self { retry_after, ..Self::new(status, "rate_limit_exceeded", message) }
    }

    /// Odpovídá klient sám, k hostiteli se požadavek nedostal nebo odpověď nedorazila.
    pub(crate) fn unreachable() -> Self {
        let message = "the provider is not connected right now, try again later";
        Self::new(StatusCode::BAD_GATEWAY, "provider_unreachable", message)
    }

    fn engine() -> Self {
        let message = "the provider's engine is not responding correctly";
        Self::new(StatusCode::BAD_GATEWAY, "engine_unavailable", message)
    }

    pub(crate) fn into_answer(self) -> Answer {
        let kind = match self.status {
            StatusCode::TOO_MANY_REQUESTS => "rate_limit_error",
            status if status.is_server_error() => "api_error",
            _ => "invalid_request_error",
        };
        let error = json!({"message": self.message, "type": kind, "code": self.code});
        let mut answer = json_answer(self.status, &json!({"type": "error", "error": error}));
        if let Some(wait) = self.retry_after {
            let seconds = wait.as_secs() + 1;
            answer.headers_mut().insert(RETRY_AFTER, seconds.into());
        }
        answer
    }
}

pub(crate) fn json_answer(status: StatusCode, value: &Value) -> Answer {
    let mut answer = Response::new(full(value.to_string().into()));
    *answer.status_mut() = status;
    let json = HeaderValue::from_static("application/json");
    answer.headers_mut().insert(CONTENT_TYPE, json);
    answer
}

pub(crate) fn full(body: Bytes) -> AnswerBody {
    Full::new(body).map_err(|never| match never {}).boxed_unsync()
}

#[cfg(test)]
mod tests {
    use http_body_util::StreamBody;
    use tokio::{
        io::{AsyncReadExt, AsyncWriteExt, DuplexStream, duplex},
        sync::mpsc,
    };
    use tokio_stream::wrappers::ReceiverStream;

    use super::*;

    type Parts = mpsc::Sender<Result<Frame<Bytes>, Infallible>>;

    #[test]
    fn engine_with_a_loaded_model_is_first_and_empty_one_is_left_out() {
        let engine = |port, loaded: &[Option<bool>]| {
            let model = |loaded: &Option<bool>| EngineModel {
                name: "model".to_owned(),
                loaded: *loaded,
                context: None,
                owner: None,
            };
            (SocketAddr::from(([127, 0, 0, 1], port)), loaded.iter().map(model).collect())
        };
        let found = vec![
            engine(1, &[]),
            engine(2, &[Some(false)]),
            engine(3, &[None]),
            engine(4, &[Some(false), Some(true)]),
        ];
        let ports: Vec<_> = worth_sharing(found).iter().map(|(addr, _)| addr.port()).collect();
        assert_eq!(ports, [4, 2, 3]);
    }

    /// Zařízení uprostřed odpovědi, jejíž části posílá test místo enginu.
    async fn answering() -> (Parts, DuplexStream) {
        let (engine, parts) = mpsc::channel(1);
        let (mut device, stream) = duplex(1024);
        let parts = Mutex::new(Some(parts));
        let service = service_fn(move |_: Request<Incoming>| {
            let parts = parts.lock().unwrap().take().unwrap();
            let body = StreamBody::new(ReceiverStream::new(parts));
            async move { Ok::<_, Infallible>(Response::new(body)) }
        });
        tokio::spawn(async move {
            let stream = TokioIo::new(Impatient::new(stream));
            let _ = hyper::server::conn::http1::Builder::new()
                .max_buf_size(BUFFER)
                .serve_connection(stream, service)
                .await;
        });
        device.write_all(b"GET / HTTP/1.1\r\nhost: a\r\n\r\n").await.unwrap();
        (engine, device)
    }

    fn part() -> Result<Frame<Bytes>, Infallible> {
        Ok(Frame::data(vec![b'x'; 16 << 10].into()))
    }

    #[tokio::test(start_paused = true)]
    async fn answer_nobody_reads_is_ended() {
        let (engine, _device) = answering().await;
        let start = tokio::time::Instant::now();
        while engine.send(part()).await.is_ok() {}
        let waited = start.elapsed();
        assert!(waited >= STALL_TIMEOUT && waited < STALL_TIMEOUT * 2, "{waited:?}");
    }

    #[tokio::test(start_paused = true)]
    async fn slow_engine_and_slow_reader_are_left_alone() {
        let (engine, mut device) = answering().await;
        let mut data = vec![0; 1000];
        for _ in 0..3 {
            sleep(STALL_TIMEOUT * 10).await;
            engine.send(part()).await.expect("odpověď skončila, i když se čekalo na engine");
            for _ in 0..8 {
                sleep(STALL_TIMEOUT / 2).await;
                device.read_exact(&mut data).await.unwrap();
            }
            // Zbytek, aby se příště opět čekalo jen na engine.
            while timeout(Duration::from_secs(1), device.read(&mut data)).await.is_ok() {}
        }
    }
}
