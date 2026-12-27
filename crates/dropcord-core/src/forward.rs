//! Místní HTTP rozhraní klienta. Každý požadavek jde k hostiteli vlastním streamem.
//!
//! K hostiteli projdou jen hlavičky, které potřebuje. Aplikace jinak posílají i klíč k jiné
//! službě, který v nich zůstal nastavený, a ten poskytovateli nepatří.

use std::{
    io,
    pin::Pin,
    sync::Arc,
    task::{Context, Poll},
    time::Duration,
};

use http_body_util::BodyExt;
use hyper::{
    HeaderMap, Method, Request, Response, StatusCode, Uri,
    body::{Body, Bytes, Frame, Incoming, SizeHint},
    header::{
        ACCEPT, ACCESS_CONTROL_ALLOW_HEADERS, ACCESS_CONTROL_ALLOW_METHODS,
        ACCESS_CONTROL_ALLOW_ORIGIN, CONTENT_ENCODING, CONTENT_TYPE, HOST, HeaderName, HeaderValue,
        ORIGIN, RETRY_AFTER, X_CONTENT_TYPE_OPTIONS,
    },
    http::uri::PathAndQuery,
    service::service_fn,
};
use hyper_util::rt::{TokioIo, TokioTimer};
use tokio::{
    io::{AsyncRead, AsyncWrite, AsyncWriteExt, ReadBuf, copy, join, sink},
    net::{TcpListener, TcpStream},
    time::{sleep, timeout},
};

use crate::{
    client::Live,
    gateway::{Answer, HttpConnection, IDLE_TIMEOUT, Refusal, full, refuse_browsers},
};

const REQUEST_HEADERS: [HeaderName; 3] = [CONTENT_TYPE, CONTENT_ENCODING, ACCEPT];
const ANSWER_HEADERS: [HeaderName; 1] = [RETRY_AFTER];

/// AI v OnlyOffice pro počítač běží v jeho okně jako stránka s tímto původem. `Origin` vyplňuje
/// prohlížeč a schéma `onlyoffice` zná jen OnlyOffice, takže se za něj stránka z internetu
/// vydávat nemůže. Jiný původ sem nepatří, hlavně ne `null` a `*`.
const ONLYOFFICE: HeaderValue = HeaderValue::from_static("onlyoffice://plugin");

/// Jak dlouho se po konci odpovědi ještě čtou data od aplikace. Kdyby se spojení zavřelo
/// s nepřečtenými daty, systém by mohl zahodit i odpověď, například odmítnutí příliš
/// velkého požadavku.
const LINGER: Duration = Duration::from_secs(1);

/// Přijímá spojení místních aplikací. `answer` vyřídí jeden požadavek. Když aplikace spojení
/// zavře, zahodí se i rozpracovaná odpověď a hostitel to pozná.
pub(crate) async fn accept<F>(
    listener: TcpListener,
    answer: impl Fn(Request<Incoming>) -> F + Clone + Send + Sync + 'static,
) where
    F: Future<Output = Result<Answer, Refusal>> + Send + 'static,
{
    loop {
        match listener.accept().await {
            Ok((tcp, _)) => {
                tokio::spawn(serve(tcp, answer.clone()));
            }
            // Například vyčerpané deskriptory. Bez pauzy by smyčka zahltila procesor.
            Err(_) => sleep(Duration::from_millis(100)).await,
        }
    }
}

async fn serve<F>(tcp: TcpStream, answer: impl Fn(Request<Incoming>) -> F)
where
    F: Future<Output = Result<Answer, Refusal>> + Send + 'static,
{
    let _ = tcp.set_nodelay(true);
    let service = service_fn(|mut request| {
        let onlyoffice = admit_onlyoffice(&mut request);
        let answer = match onlyoffice && request.method() == Method::OPTIONS {
            true => Err(permission(&request)),
            false => Ok(answer(request)),
        };
        Box::pin(async move {
            let answer = match answer {
                Ok(answer) => answer.await,
                Err(permission) => permission,
            };
            let mut answer = answer.unwrap_or_else(Refusal::into_answer);
            if onlyoffice {
                answer.headers_mut().insert(ACCESS_CONTROL_ALLOW_ORIGIN, ONLYOFFICE);
            }
            // Prohlížeč otevřený na místní adrese nemá v odpovědi hledat stránku.
            let nosniff = HeaderValue::from_static("nosniff");
            answer.headers_mut().insert(X_CONTENT_TYPE_OPTIONS, nosniff);
            Ok::<_, std::convert::Infallible>(answer)
        })
    });
    let served = hyper::server::conn::http1::Builder::new()
        .timer(TokioTimer::new())
        .header_read_timeout(IDLE_TIMEOUT)
        .serve_connection(TokioIo::new(tcp), service)
        .without_shutdown()
        .await;
    if let Ok(parts) = served {
        let mut tcp = parts.io.into_inner();
        let _ = tcp.shutdown().await;
        let _ = timeout(LINGER, copy(&mut tcp, &mut sink())).await;
    }
}

/// Pozná požadavek z OnlyOffice a odebere z něj, co by ho dál prozradilo jako stránku.
/// Kontrola jména v `Host` platí i pro něj.
fn admit_onlyoffice<B>(request: &mut Request<B>) -> bool {
    let headers = request.headers_mut();
    let known = headers.get(ORIGIN) == Some(&ONLYOFFICE);
    if known {
        headers.remove(ORIGIN);
        headers.remove("sec-fetch-site");
    }
    known
}

/// Odpověď na dotaz, kterým si prohlížeč v OnlyOffice předem ověří, že smí požadavek poslat.
fn permission<B>(request: &Request<B>) -> Result<Answer, Refusal> {
    refuse_browsers(request.headers())?;
    let mut answer = Response::new(full(Bytes::new()));
    *answer.status_mut() = StatusCode::NO_CONTENT;
    let headers = answer.headers_mut();
    let methods = HeaderValue::from_static("GET, POST, OPTIONS");
    headers.insert(ACCESS_CONTROL_ALLOW_METHODS, methods);
    let allowed = HeaderValue::from_static("Authorization, Content-Type");
    headers.insert(ACCESS_CONTROL_ALLOW_HEADERS, allowed);
    Ok(answer)
}

/// Pošle požadavek hostiteli. Zahozením se zruší i stream k němu.
pub(crate) async fn forward<B>(live: &Arc<Live>, request: Request<B>) -> Result<Answer, Refusal>
where
    B: Body<Data = Bytes, Error: Into<Box<dyn std::error::Error + Send + Sync>>> + Send + 'static,
{
    let (send, recv) = live.conn.open_bi().await.map_err(|_| Refusal::unreachable())?;
    let stream = TokioIo::new(Lenient(join(recv, send)));
    let (mut sender, exchange) =
        hyper::client::conn::http1::handshake(stream).await.map_err(|_| Refusal::unreachable())?;
    let exchange = HttpConnection::spawn(exchange);
    let answer = sender.send_request(outgoing(request)).await;
    let answer = answer.map_err(|_| Refusal::unreachable())?;
    Ok(incoming(answer).map(|body| Guarded::new(body, (exchange, live.clone())).boxed_unsync()))
}

/// Požadavek pro hostitele, jen s vyjmenovanými hlavičkami.
fn outgoing<B>(request: Request<B>) -> Request<B> {
    let (from, body) = request.into_parts();
    let path = from.uri.path_and_query().cloned();
    let mut request = Request::new(body);
    *request.method_mut() = from.method;
    *request.uri_mut() = Uri::from(path.unwrap_or_else(|| PathAndQuery::from_static("/")));
    pick(&from.headers, &REQUEST_HEADERS, request.headers_mut());
    request.headers_mut().insert(HOST, HeaderValue::from_static("127.0.0.1"));
    request
}

/// Odpověď pro aplikaci. Upravený hostitel by hlavičkami mohl například povolit přístup
/// webovým stránkám a jako `text/html` by se odpověď v prohlížeči otevřela se svým skriptem.
fn incoming<B>(answer: Response<B>) -> Response<B> {
    let (from, body) = answer.into_parts();
    let mut answer = Response::new(body);
    *answer.status_mut() = from.status;
    pick(&from.headers, &ANSWER_HEADERS, answer.headers_mut());
    let kind = from.headers.get(CONTENT_TYPE).and_then(|kind| kind.to_str().ok());
    let kind = kind.and_then(|kind| kind.split(';').next()).unwrap_or_default().trim();
    let kind = match kind.eq_ignore_ascii_case("text/event-stream") {
        true => "text/event-stream",
        false => "application/json",
    };
    answer.headers_mut().insert(CONTENT_TYPE, HeaderValue::from_static(kind));
    answer
}

fn pick(from: &HeaderMap, names: &[HeaderName], to: &mut HeaderMap) {
    for name in names {
        if let Some(value) = from.get(name) {
            to.insert(name, value.clone());
        }
    }
}

/// Tělo odpovědi, které do svého konce nebo zahození něco drží, například stream k hostiteli.
pub(crate) struct Guarded<B, G> {
    body: B,
    _guard: G,
}

impl<B, G> Guarded<B, G> {
    pub(crate) fn new(body: B, guard: G) -> Self {
        Self { body, _guard: guard }
    }
}

impl<B: Body + Unpin, G: Unpin> Body for Guarded<B, G> {
    type Data = B::Data;
    type Error = B::Error;

    fn poll_frame(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
    ) -> Poll<Option<Result<Frame<B::Data>, B::Error>>> {
        Pin::new(&mut self.body).poll_frame(cx)
    }

    fn is_end_stream(&self) -> bool {
        self.body.is_end_stream()
    }

    fn size_hint(&self) -> SizeHint {
        self.body.size_hint()
    }
}

/// Stream, kterému nevadí, že hostitel další data odmítl. Odpověď může být ještě na cestě
/// a ztracené spojení se pozná při čtení.
struct Lenient<S>(S);

impl<S: AsyncRead + Unpin> AsyncRead for Lenient<S> {
    fn poll_read(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buffer: &mut ReadBuf<'_>,
    ) -> Poll<io::Result<()>> {
        Pin::new(&mut self.0).poll_read(cx, buffer)
    }
}

impl<S: AsyncWrite + Unpin> AsyncWrite for Lenient<S> {
    fn poll_write(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        data: &[u8],
    ) -> Poll<io::Result<usize>> {
        Pin::new(&mut self.0).poll_write(cx, data).map(|sent| Ok(sent.unwrap_or(data.len())))
    }

    fn poll_flush(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut self.0).poll_flush(cx).map(|_| Ok(()))
    }

    fn poll_shutdown(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut self.0).poll_shutdown(cx).map(|_| Ok(()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn provider_never_sees_keys_of_other_services() {
        let request = Request::post("http://localhost:11435/v1/messages?beta=true")
            .header(HOST, "localhost:11435")
            .header(CONTENT_TYPE, "application/json")
            .header("authorization", "Bearer sk-cizi")
            .header("x-api-key", "sk-cizi")
            .header("cookie", "a=b")
            .header("user-agent", "agent/1.0")
            .body(())
            .unwrap();
        let sent = outgoing(request);
        assert_eq!(sent.uri(), "/v1/messages?beta=true");
        assert_eq!(sent.headers().len(), 2, "{:?}", sent.headers());
        assert_eq!(sent.headers()[HOST], "127.0.0.1");
        assert_eq!(sent.headers()[CONTENT_TYPE], "application/json");
    }

    #[test]
    fn provider_cannot_open_the_port_to_web_pages() {
        let answer = Response::builder()
            .status(429)
            .header(RETRY_AFTER, "5")
            .header("access-control-allow-origin", "*")
            .header("set-cookie", "a=b")
            .header(CONTENT_TYPE, "text/html")
            .body(())
            .unwrap();
        let answer = incoming(answer);
        assert_eq!((answer.status().as_u16(), answer.headers().len()), (429, 2));
        assert_eq!(answer.headers()[RETRY_AFTER], "5");
        assert_eq!(answer.headers()[CONTENT_TYPE], "application/json");
        for (sent, shown) in [
            ("text/event-stream; charset=utf-8", "text/event-stream"),
            ("application/json; charset=utf-8", "application/json"),
            ("image/svg+xml", "application/json"),
        ] {
            let answer = Response::builder().header(CONTENT_TYPE, sent).body(()).unwrap();
            assert_eq!(incoming(answer).headers()[CONTENT_TYPE], shown, "{sent}");
        }
    }
}
