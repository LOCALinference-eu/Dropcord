//! Co klientovi poskytovatel právě nabízí.

use std::{net::SocketAddr, time::Duration};

use http_body_util::{BodyExt, Empty, Limited};
use hyper::{Method, Request, Response, StatusCode, body::Bytes, header::HOST};
use hyper_util::rt::TokioIo;
use iroh::endpoint::Connection;
use serde_json::{Value, json};
use tokio::{
    io::{AsyncRead, AsyncWrite},
    net::TcpStream,
    time::{sleep, timeout},
};

use crate::{
    Allowance, Models, Slowed,
    gateway::{Answer, LIMITS_PATH, Refusal, USAGE_PATH, full, json_answer},
    history::Days,
    models::context,
    pairing::is_deceptive,
};

/// Nejpozději za tuto dobu se klient dozví o výměně modelu.
const INTERVAL: Duration = Duration::from_secs(5);
const TIMEOUT: Duration = Duration::from_secs(15);
/// Místní adresa odpovídá hned, ale na poskytovatele, který není připojený, by se čekalo dlouho.
const LOCAL_TIMEOUT: Duration = Duration::from_secs(3);
const MAX_LIST: usize = 1 << 20;
/// Stav modelu v seznamu, který místo poskytovatele vrátil klient.
const OFFLINE: &str = "offline";

/// Nabídka poskytovatele.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum Offer {
    /// Není spojení, nebo ještě nepřišla odpověď.
    #[default]
    Unknown,
    /// Poskytovatel nemá nic načtené.
    Nothing,
    /// Poskytovatel teď zařízení neobslouží, s vysvětlením.
    Refused(String),
    Model(ServedModel),
}

/// Model, jak ho uvádí engine poskytovatele. Nic z toho nejde ověřit.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ServedModel {
    /// Název pro nastavení aplikací, obvykle [`crate::Models::AUTO`].
    pub id: String,
    /// Skutečný název.
    pub name: String,
    /// Délka kontextu v tokenech.
    pub context: Option<u64>,
    /// Úrovně uvažování a ta, která platí pro požadavek bez vlastní úrovně.
    pub efforts: Vec<String>,
    pub default_effort: Option<String>,
}

impl ServedModel {
    fn read(model: &Value) -> Option<Self> {
        let id = text(&model["id"])?;
        let reasoning = &model["reasoning"];
        let efforts = reasoning["supported_efforts"].as_array();
        Some(Self {
            name: text(&model["root"]).unwrap_or_else(|| id.clone()),
            id,
            context: context(model),
            efforts: efforts.into_iter().flatten().filter_map(text).collect(),
            default_effort: text(&reasoning["default_effort"]),
        })
    }
}

/// Ptá se aplikace na seznam modelů?
pub(crate) fn is_list<B>(request: &Request<B>) -> bool {
    request.method() == Method::GET && request.uri().path() == "/v1/models"
}

/// Upraví seznam modelů od poskytovatele, než ho dostane místní aplikace.
pub(crate) async fn adapt_list(
    answer: Answer,
    adapt: impl FnOnce(&mut Vec<Value>),
) -> Result<Answer, Refusal> {
    let (head, body) = answer.into_parts();
    let body = Limited::new(body, MAX_LIST).collect().await;
    let body = body.map_err(|_| Refusal::unreachable())?.to_bytes();
    let mut list: Value = serde_json::from_slice(&body).map_err(|_| Refusal::unreachable())?;
    if let Some(models) = list["data"].as_array_mut() {
        adapt(models);
    }
    Ok(Response::from_parts(head, full(list.to_string().into())))
}

/// Dá modelům název pro člověka: skutečný model a v závorce od koho je. Řada aplikací ukazuje
/// jen název, takže by se modely od různých lidí nedaly rozeznat. `id` zůstává, podle něj si
/// aplikace pamatují výběr.
pub(crate) fn name_source(models: &mut [Value], source: Option<&str>) {
    for model in models.iter_mut().filter(|model| model.is_object()) {
        let own = |field: &str| text(&model[field]);
        let name = match model["id"] == Models::AUTO {
            true => own("root"),
            false => own("name").or_else(|| own("id")),
        };
        if let Some(name) = name {
            let source = source.map(|source| format!(" ({source})")).unwrap_or_default();
            model["name"] = format!("{name}{source}").into();
        }
    }
}

/// Seznam pro dobu, kdy poskytovatel není dostupný: co měl naposledy, s upozorněním v názvu.
/// Jinak by aplikace model ze své nabídky vyřadila a nebylo by poznat proč.
pub(crate) fn offline_list(mut models: Vec<Value>, source: Option<&str>) -> Answer {
    name_source(&mut models, source);
    for model in &mut models {
        let name = text(&model["name"]).or_else(|| text(&model["id"])).unwrap_or_default();
        model["name"] = format!("OFFLINE {name}").into();
        model["status"] = json!({"value": OFFLINE});
    }
    json_answer(StatusCode::OK, &json!({"object": "list", "data": models}))
}

/// Text od druhé strany se vypisuje do terminálu, proto bez klamavých znaků.
pub(crate) fn text(value: &Value) -> Option<String> {
    let text: String = value.as_str()?.chars().filter(|c| !is_deceptive(*c)).take(200).collect();
    Some(text).filter(|text| !text.trim().is_empty())
}

fn read_offer(success: bool, body: &Value) -> Offer {
    if !success {
        return text(&body["error"]["message"]).map_or(Offer::Unknown, Offer::Refused);
    }
    match body["data"].as_array().map(|models| models.first()) {
        Some(Some(model)) if model["status"]["value"] == OFFLINE => Offer::Unknown,
        Some(Some(model)) => ServedModel::read(model).map_or(Offer::Unknown, Offer::Model),
        Some(None) => Offer::Nothing,
        None => Offer::Unknown,
    }
}

/// Hlásí nabídku a její změny. Samo neskončí.
pub(crate) async fn follow_offer(conn: &Connection, report: impl Fn(Offer)) {
    loop {
        // Ojedinělé selhání předchozí údaj nemaže, výpadek spojení hlásí volající.
        if let Ok(Some((success, body))) = timeout(TIMEOUT, get(conn, "/v1/models")).await {
            report(read_offer(success, &body));
        }
        sleep(INTERVAL).await;
    }
}

/// Vlastní spotřeba podle hostitele. Starší verze ji nehlásí.
pub(crate) async fn ask_usage(conn: &Connection, since: u64) -> Option<Days> {
    let path = format!("{USAGE_PATH}?since={since}");
    let (success, body) = timeout(TIMEOUT, get(conn, &path)).await.ok()??;
    serde_json::from_value(body).ok().filter(|_| success)
}

/// Vlastní limity podle hostitele. Starší verze je nehlásí.
/// Zároveň mu řekne, zda relay zpomaluje tento počítač.
pub(crate) async fn ask_allowance(conn: &Connection, slowed: Option<Slowed>) -> Option<Allowance> {
    let path = format!("{LIMITS_PATH}?slowed={}", Slowed::name(slowed));
    read_allowance(timeout(TIMEOUT, get(conn, &path)).await.ok()??)
}

fn read_allowance((success, body): (bool, Value)) -> Option<Allowance> {
    serde_json::from_value(body).ok().filter(|_| success)
}

/// Co nabízí klient, který běží v jiném programu na této místní adrese. `None`, když na ní
/// nikdo neposlouchá.
pub async fn local_offer(addr: SocketAddr) -> Option<(Offer, Option<Allowance>)> {
    let ask = async |path| fetch(TcpStream::connect(addr).await.ok()?, path).await;
    timeout(LOCAL_TIMEOUT, TcpStream::connect(addr)).await.ok()?.ok()?;
    let (offer, allowance) = tokio::join!(
        timeout(LOCAL_TIMEOUT, ask("/v1/models")),
        timeout(LOCAL_TIMEOUT, ask(LIMITS_PATH)),
    );
    let offer = offer.ok().flatten().map(|(success, body)| read_offer(success, &body));
    Some((offer.unwrap_or_default(), allowance.ok().flatten().and_then(read_allowance)))
}

async fn get(conn: &Connection, path: &str) -> Option<(bool, Value)> {
    let (send, recv) = conn.open_bi().await.ok()?;
    fetch(tokio::io::join(recv, send), path).await
}

async fn fetch(stream: impl AsyncRead + AsyncWrite + Unpin, path: &str) -> Option<(bool, Value)> {
    let stream = TokioIo::new(stream);
    let (mut sender, connection) = hyper::client::conn::http1::handshake(stream).await.ok()?;
    let request = Request::get(path).header(HOST, "127.0.0.1").body(Empty::<Bytes>::new());
    let exchange = async {
        let response = sender.send_request(request.ok()?).await.ok()?;
        let success = response.status().is_success();
        let body = Limited::new(response.into_body(), MAX_LIST).collect().await.ok()?;
        Some((success, serde_json::from_slice(&body.to_bytes()).ok()?))
    };
    // Bez obsluhy spojení by výměna neběžela. Končí s ní, takže po ní nic nezůstane.
    let mut exchange = std::pin::pin!(exchange);
    tokio::select! {
        answer = &mut exchange => answer,
        _ = connection => exchange.await,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn offer_shows_the_real_model() {
        let body = json!({"data": [{
            "id": "auto", "root": "flash-next", "context_length": 262144,
            "reasoning": {"supported_efforts": ["high", "none"], "default_effort": "none"},
        }, {"id": "flash-next"}]});
        let expected = ServedModel {
            id: "auto".into(),
            name: "flash-next".into(),
            context: Some(262_144),
            efforts: vec!["high".into(), "none".into()],
            default_effort: Some("none".into()),
        };
        assert_eq!(read_offer(true, &body), Offer::Model(expected));

        let plain = read_offer(true, &json!({"data": [{"id": "maly", "max_model_len": 8192}]}));
        let expected = ServedModel {
            id: "maly".into(),
            name: "maly".into(),
            context: Some(8192),
            ..ServedModel::default()
        };
        assert_eq!(plain, Offer::Model(expected));
    }

    #[test]
    fn limits_of_older_and_newer_versions_are_understood() {
        let read = |body| read_allowance((true, body));
        assert_eq!(read(json!({})), Some(Allowance::default()));
        let newer = json!({"tokens_per_day": 5, "requests_per_minute": null, "new": {"a": 1},
            "today": {"requests": 1, "input_tokens": 2, "output_tokens": 3, "new": 4}});
        let today = crate::Usage { requests: 1, input_tokens: 2, output_tokens: 3 };
        let expected = Allowance { tokens_per_day: Some(5), today, ..Allowance::default() };
        assert_eq!(read(newer), Some(expected));
        // Starší hostitel adresu nezná a odpoví chybou.
        assert_eq!(read_allowance((false, json!({"error": {"code": "not_found"}}))), None);
        assert_eq!(read(json!({"tokens_per_day": -1})), None);
    }

    #[test]
    fn missing_and_hostile_answers_are_handled() {
        assert_eq!(read_offer(true, &json!({"data": []})), Offer::Nothing);
        assert_eq!(read_offer(true, &json!([])), Offer::Unknown);
        assert_eq!(read_offer(true, &json!({"data": [{"id": 1}]})), Offer::Unknown);
        let refused = json!({"error": {"message": "pozastaveno\u{1b}[31m\n"}});
        assert_eq!(read_offer(false, &refused), Offer::Refused("pozastaveno[31m".into()));
    }

    #[test]
    fn models_are_named_after_their_source() {
        let mut models = vec![
            json!({"id": "auto", "name": "auto (flash-next)", "root": "flash-next"}),
            json!({"id": "maly", "root": "maly"}),
            json!({"id": "auto"}),
        ];
        name_source(&mut models, Some("Tom"));
        let names: Vec<_> = models.iter().map(|model| model["name"].as_str()).collect();
        assert_eq!(names, [Some("flash-next (Tom)"), Some("maly (Tom)"), None]);
        assert_eq!(models[0]["id"], "auto");
        // Dočasné připojení bez uloženého názvu.
        name_source(&mut models[1..2], None);
        assert_eq!(models[1]["name"], "maly (Tom)");
    }
}
