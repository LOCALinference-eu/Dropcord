//! Skutečný `iroh-relay` a falešný inferenční engine pro testy, vše na 127.0.0.1.
#![allow(dead_code)] // Každý test je samostatný program a nepoužívá všechno.

use std::{
    net::{Ipv4Addr, SocketAddr},
    sync::{Arc, Mutex},
    time::Duration,
};

use dropcord_core::*;
use iroh_relay::{
    RelayQuicConfig,
    server::{
        Access, AccessControl, CertConfig, ClientRequest, QuicConfig, RelayConfig as RelayServer,
        Server, ServerConfig, TlsConfig, testing::self_signed_tls_certs_and_config,
    },
};
use tokio::{
    io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader},
    net::{TcpListener, TcpStream},
    sync::{mpsc, watch},
    time::timeout,
};

pub const LOCAL: SocketAddr = SocketAddr::new(std::net::IpAddr::V4(Ipv4Addr::LOCALHOST), 0);
pub const TOKEN: &str = "spravny";
/// Relay při výměně tokenu chvíli přijímá oba.
pub const NEW_TOKEN: &str = "novy";

#[derive(Debug)]
struct TokenAccess;

impl AccessControl for TokenAccess {
    async fn on_connect(&self, request: &ClientRequest) -> Access {
        match request.auth_token().as_deref() {
            Some(TOKEN | NEW_TOKEN) => Access::Allow,
            _ => Access::Deny { reason: None },
        }
    }
}

pub struct TestRelay {
    pub network: Network,
    _server: Server,
}

impl TestRelay {
    pub async fn start() -> Self {
        let (relay_roots, server_config) = self_signed_tls_certs_and_config();
        let mut relay = RelayServer::new(LOCAL);
        let cert = CertConfig::Manual { server_config: server_config.clone() };
        relay.tls = Some(TlsConfig::new(LOCAL, cert));
        relay.access = Arc::new(TokenAccess);
        let mut quic = QuicConfig::new(LOCAL);
        quic.server_config = Some(server_config);
        let mut config = ServerConfig::default();
        config.relay = Some(relay);
        config.quic = Some(quic);
        let server = Server::spawn(config).await.unwrap();

        let url = format!("https://{}", server.https_addr().unwrap()).parse().unwrap();
        let quic = RelayQuicConfig::new(server.quic_addr().unwrap().port());
        let network = Network {
            relay: RelayConfig::new(url, Some(quic)).with_auth_token(TOKEN),
            relay_roots,
            transport: Transport::RelayOnly,
            status: None,
        };
        Self { network, _server: server }
    }

    pub async fn host(
        &self,
        key: &SecretKey,
        engine: Engine,
        devices: &[(&SecretKey, Policy)],
    ) -> Host {
        Host::start(HostConfig {
            key: key.clone(),
            network: self.network.clone(),
            engine,
            devices: devices.iter().map(|(key, policy)| (key.public(), policy.clone())).collect(),
        })
        .await
        .unwrap()
    }

    /// Volby, se kterými uložené nastavení použije tento relay.
    pub fn options(&self) -> NetworkOptions {
        NetworkOptions {
            relay_roots: self.network.relay_roots.clone(),
            relay_only: true,
            bind: None,
        }
    }

    pub async fn client(&self, key: &SecretKey, host: &SecretKey) -> Client {
        Client::start(ClientConfig {
            key: key.clone(),
            network: self.network.clone(),
            host: host.public(),
            listen: LOCAL,
            store: None,
        })
        .await
        .unwrap()
    }
}

pub fn key() -> SecretKey {
    SecretKey::generate()
}

pub fn everything() -> Policy {
    Policy::new(Models::All)
}

/// Chování určuje název modelu: `maly` a `velky` odpoví, `mlci` nikdy neodpoví,
/// `nekonecny` posílá tokeny bez konce a `chyba` vrátí 500.
pub struct FakeEngine {
    pub addr: SocketAddr,
    /// Názvy a stavy modelů, které engine hlásí. Prázdný stav vynechá.
    pub models: Arc<Mutex<Vec<(&'static str, &'static str)>>>,
    /// Hlavičky a tělo každého požadavku kromě dotazů na seznam modelů.
    pub seen: Arc<Mutex<Vec<(String, String)>>>,
    /// Kolik vlastních požadavků poskytovatele engine počítá. `None` znamená, že to nehlásí.
    pub own: Arc<Mutex<Option<usize>>>,
    /// Hlásí požadavky, které gateway opustila před koncem.
    pub abandoned: mpsc::UnboundedReceiver<()>,
}

pub const STREAM: &str = "data: {\"choices\":[{\"delta\":{\"content\":\"ahoj\"}}]}\n\n\
    data: {\"choices\":[],\"usage\":{\"prompt_tokens\":7,\"completion_tokens\":2}}\n\n\
    data: [DONE]\n\n";

impl FakeEngine {
    pub async fn start() -> Self {
        let listener = TcpListener::bind(LOCAL).await.unwrap();
        let addr = listener.local_addr().unwrap();
        let seen = Arc::new(Mutex::new(Vec::new()));
        let (sender, abandoned) = mpsc::unbounded_channel();
        let names = ["maly", "velky", "mlci", "nekonecny", "chyba"];
        let models = Arc::new(Mutex::new(names.map(|name| (name, "loaded")).to_vec()));
        let (log, listed) = (seen.clone(), models.clone());
        let own = Arc::new(Mutex::new(None));
        let activity = Activity { own: own.clone(), sent: Arc::default() };
        tokio::spawn(async move {
            while let Ok((tcp, _)) = listener.accept().await {
                let activity = activity.clone();
                tokio::spawn(answer(tcp, log.clone(), listed.clone(), sender.clone(), activity));
            }
        });
        Self { addr, models, seen, own, abandoned }
    }

    pub fn engine(&self) -> Engine {
        Engine { addr: self.addr, api_key: None, parallel: 4, model: None }
    }

    pub fn count(&self) -> usize {
        self.seen.lock().unwrap().len()
    }

    pub async fn wait_abandoned(&mut self) {
        let waited = timeout(Duration::from_secs(5), self.abandoned.recv()).await;
        waited.expect("engine se o zrušení nedozvěděl").unwrap();
    }
}

/// Jak dlouho falešný engine načítá model.
const LOADING: Duration = Duration::from_millis(1500);

/// Zda jde o žádost o načtení modelu, a jestli ve tvaru pro oMLX.
fn load_order(first: &str) -> Option<bool> {
    let omlx = first.starts_with("POST /v1/models/") && first.contains("/load ");
    (omlx || first.starts_with("POST /models/load ")).then_some(omlx)
}

/// Co engine hlásí o své práci. Požadavky zařízení počítá `sent`.
#[derive(Clone)]
struct Activity {
    own: Arc<Mutex<Option<usize>>>,
    sent: Arc<Mutex<usize>>,
}

/// Jeden požadavek zařízení, dokud ho engine počítá.
struct Working(Arc<Mutex<usize>>);

impl Working {
    fn new(sent: &Arc<Mutex<usize>>) -> Self {
        *sent.lock().unwrap() += 1;
        Self(sent.clone())
    }
}

impl Drop for Working {
    fn drop(&mut self) {
        *self.0.lock().unwrap() -= 1;
    }
}

async fn answer(
    mut tcp: TcpStream,
    seen: Arc<Mutex<Vec<(String, String)>>>,
    models: Arc<Mutex<Vec<(&'static str, &'static str)>>>,
    abandoned: mpsc::UnboundedSender<()>,
    activity: Activity,
) {
    let (read, mut write) = tcp.split();
    let mut read = BufReader::new(read);
    let (mut first, mut headers, mut length) = (String::new(), String::new(), 0);
    read.read_line(&mut first).await.unwrap();
    loop {
        let mut line = String::new();
        if read.read_line(&mut line).await.unwrap() <= 2 {
            break;
        }
        if let Some(value) = line.to_ascii_lowercase().strip_prefix("content-length:") {
            length = value.trim().parse().unwrap();
        }
        headers += &line;
    }
    let mut body = vec![0; length];
    read.read_exact(&mut body).await.unwrap();
    let body = String::from_utf8(body).unwrap();
    let is_list = first.starts_with("GET /v1/models ");
    let is_status = first.starts_with("GET /v1/models/status ");
    let is_activity = first.starts_with("GET /v1/status ") || first.starts_with("GET /slots ");
    let is_work = !is_list && !is_status && !is_activity;
    let _working = is_work.then(|| Working::new(&activity.sent));
    if is_work {
        seen.lock().unwrap().push((format!("{first}{headers}"), body.clone()));
    }

    let respond = |status: &str, kind: &str, body: &str| {
        format!(
            "HTTP/1.1 {status}\r\ncontent-type: {kind}\r\nx-secret: engine\r\nconnection: close\r\n\r\n{body}"
        )
    };
    let own = *activity.own.lock().unwrap();
    let text = if is_activity {
        match own.filter(|_| first.contains("/v1/status")) {
            Some(own) => {
                let running = own + *activity.sent.lock().unwrap();
                let status = format!(r#"{{"concurrency":{{"running":{running},"queued":0}}}}"#);
                respond("200 OK", "application/json", &status)
            }
            None => respond("404 Not Found", "application/json", "{}"),
        }
    } else if is_list {
        let entry = |(name, status): &(&str, &str)| match *status {
            "" => format!(r#"{{"id":"{name}"}}"#),
            status if status.starts_with("omlx") => {
                format!(r#"{{"id":"{name}","owned_by":"omlx","model_type":"llm"}}"#)
            }
            status => format!(r#"{{"id":"{name}","status":{{"value":"{status}"}}}}"#),
        };
        let list: Vec<_> = models.lock().unwrap().iter().map(entry).collect();
        let list = format!(r#"{{"object":"list","data":[{}]}}"#, list.join(","));
        respond("200 OK", "application/json", &list)
    } else if is_status {
        // oMLX hlásí stav jen tady. `omlx-stary` je verze, která tuto adresu nemá.
        let models = models.lock().unwrap();
        let entry = |(name, status): &(&str, &str)| {
            let loaded = *status == "omlx-loaded";
            format!(r#"{{"id":"{name}","model_type":"llm","loaded":{loaded},"is_loading":false}}"#)
        };
        let list: Vec<_> = models.iter().map(entry).collect();
        match models.iter().any(|(_, status)| *status == "omlx-stary") {
            true => respond("404 Not Found", "application/json", "{}"),
            false => {
                let list = format!(r#"{{"models":[{}]}}"#, list.join(","));
                respond("200 OK", "application/json", &list)
            }
        }
    } else if let Some(omlx) = load_order(&first) {
        let asked = |name: &str| match omlx {
            true => first.contains(&format!("/v1/models/{name}/load ")),
            false => body.contains(&format!(r#""model":"{name}""#)),
        };
        tokio::time::sleep(LOADING).await;
        let mut models = models.lock().unwrap();
        if models.iter().any(|(_, status)| status.is_empty()) {
            respond("404 Not Found", "application/json", "{}")
        } else if asked("chyba") {
            respond(
                "503 Service Unavailable",
                "application/json",
                r#"{"error":{"message":"malo pameti"}}"#,
            )
        } else {
            let (on, off) = if omlx { ("omlx-loaded", "omlx") } else { ("loaded", "unloaded") };
            for (name, status) in models.iter_mut() {
                *status = if asked(name) { on } else { off };
            }
            respond("200 OK", "application/json", r#"{"success":true}"#)
        }
    } else if body.contains("\"mlci\"") {
        let _ = read.read(&mut [0]).await;
        let _ = abandoned.send(());
        return;
    } else if body.contains("\"nekonecny\"") {
        let mut text = respond("200 OK", "text/event-stream", "");
        while write.write_all(text.as_bytes()).await.is_ok() {
            text = "data: {\"choices\":[{\"delta\":{\"content\":\"x\"}}]}\n\n".into();
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
        let _ = abandoned.send(());
        return;
    } else if body.contains("\"chyba\"") {
        respond("500 Internal Server Error", "application/json", r#"{"error":"vadny model"}"#)
    } else if body.contains("\"stream\":true") {
        respond("200 OK", "text/event-stream", STREAM)
    } else {
        respond(
            "200 OK",
            "application/json",
            r#"{"usage":{"prompt_tokens":10,"completion_tokens":5}}"#,
        )
    };
    let _ = write.write_all(text.as_bytes()).await;
}

pub struct Answer {
    pub status: u16,
    pub text: String,
}

/// Pošle požadavek tak, jak ho skutečně napíše aplikace, a přečte odpověď do konce.
pub async fn raw(addr: SocketAddr, head: &str, body: &[u8]) -> Answer {
    let mut tcp = TcpStream::connect(addr).await.unwrap();
    let (mut read, mut write) = tcp.split();
    let head = format!("{head}\r\nconnection: close\r\ncontent-length: {}\r\n\r\n", body.len());
    let send = async {
        // Hostitel může odpovědět a zavřít dřív, než přijme celé tělo.
        let _ = write.write_all(head.as_bytes()).await;
        let _ = write.write_all(body).await;
    };
    let mut bytes = Vec::new();
    let (_, received) = tokio::join!(send, read.read_to_end(&mut bytes));
    let text = String::from_utf8(bytes).unwrap();
    let status = text.get(9..12).and_then(|status| status.parse().ok());
    Answer { status: status.unwrap_or_else(|| panic!("bez odpovědi: {received:?}")), text }
}

pub async fn post(addr: SocketAddr, path: &str, body: &str) -> Answer {
    let head = format!("POST {path} HTTP/1.1\r\nhost: {addr}\r\ncontent-type: application/json");
    raw(addr, &head, body.as_bytes()).await
}

/// Model a zprávy požadavku. Sdílí se jen jeden model, chování enginu proto určí obsah zprávy.
pub fn asking(model: &str) -> String {
    match model {
        "mlci" | "nekonecny" | "chyba" => format!(r#""model":"auto","messages":["{model}"]"#),
        model => format!(r#""model":"{model}","messages":[]"#),
    }
}

pub async fn chat(addr: SocketAddr, model: &str) -> Answer {
    post(addr, "/v1/chat/completions", &format!("{{{}}}", asking(model))).await
}

pub async fn get(addr: SocketAddr, path: &str) -> Answer {
    raw(addr, &format!("GET {path} HTTP/1.1\r\nhost: {addr}"), b"").await
}

/// Začne požadavek a vrátí otevřené spojení. U streamu počká na první data.
pub async fn open(addr: SocketAddr, model: &str) -> TcpStream {
    let mut tcp = TcpStream::connect(addr).await.unwrap();
    let body = format!(r#"{{{},"stream":true}}"#, asking(model));
    let head = format!(
        "POST /v1/chat/completions HTTP/1.1\r\nhost: {addr}\r\n\
         content-type: application/json\r\ncontent-length: {}\r\n\r\n",
        body.len()
    );
    tcp.write_all((head + &body).as_bytes()).await.unwrap();
    if model == "nekonecny" {
        tcp.read_exact(&mut [0; 200]).await.unwrap();
    }
    tcp
}

/// Server, který na dotaz, zda zpomaluje, odpovídá pořád stejně.
pub async fn status_server(answer: &'static str) -> String {
    let listener = TcpListener::bind(LOCAL).await.unwrap();
    let addr = listener.local_addr().unwrap().to_string();
    tokio::spawn(async move {
        while let Ok((mut tcp, _)) = listener.accept().await {
            let _ = tcp.read(&mut [0; 1024]).await;
            let head = format!("HTTP/1.1 200 OK\r\ncontent-length: {}\r\n\r\n", answer.len());
            let _ = tcp.write_all((head + answer).as_bytes()).await;
        }
    });
    addr
}

pub async fn reach<T: std::fmt::Debug>(
    mut status: watch::Receiver<T>,
    what: &str,
    condition: impl FnMut(&T) -> bool,
) {
    let result = timeout(Duration::from_secs(25), status.wait_for(condition)).await.map(|_| ());
    assert!(result.is_ok(), "nenastalo: {what}, stav je {:?}", *status.borrow());
}
