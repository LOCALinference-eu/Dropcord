//! Výměna sdíleného modelu na přání poskytovatele.
//!
//! Načíst model smí jen poskytovatel na svém počítači, požadavek zařízení k tomu nikdy nevede.

use std::time::Duration;

use hyper::{Method, StatusCode, body::Bytes};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use tokio::time::{MissedTickBehavior, interval, sleep, timeout};

use crate::{
    Engine, Error, HostStore, Result,
    gateway::collect,
    host_store::now,
    models::{is_omlx, read},
};

/// Velký model se z pomalého disku načítá i několik minut.
const LOAD_TIMEOUT: Duration = Duration::from_secs(15 * 60);
const CHECK_INTERVAL: Duration = Duration::from_millis(500);
/// Jak dlouho výměna platí bez obnovení, v sekundách. Po pádu programu tak nikoho nezdrží.
const HOLD: u64 = 30;
const HOLD_INTERVAL: Duration = Duration::from_secs(10);
/// Než běžící hostitel výměnu převezme a dojdou požadavky, které už pustil k enginu.
const TAKE_OVER: Duration = Duration::from_millis(1500);
/// Z hlášky enginu stačí začátek.
const LONGEST_REASON: usize = 300;

/// Probíhající výměna. Požadavky zařízení na ni počkají, jinak by engine po výměně hned
/// načetl zpátky ten předchozí.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Switching {
    pub model: String,
    /// Dokdy platí, v sekundách od roku 1970.
    pub(crate) until: u64,
}

impl HostStore {
    /// Nechá engine načíst jiný model a sdílí ho místo dosavadního. Zařízení, jejich odkazy
    /// ani limity se nemění.
    pub async fn switch_model(&self, model: &str) -> Result<()> {
        let settings = self.load()?.ok_or(Error::NotConfigured)?;
        let engine = settings.engine();
        let hold = || {
            let switching = Switching { model: model.to_owned(), until: now() + HOLD };
            self.update(|settings| {
                settings.switching = Some(switching);
                Ok(())
            })
        };
        hold()?;
        let load = async {
            if self.is_running() {
                sleep(TAKE_OVER).await;
            }
            engine.load(model).await
        };
        tokio::pin!(load);
        let mut holds = interval(HOLD_INTERVAL);
        holds.set_missed_tick_behavior(MissedTickBehavior::Delay);
        let loaded = loop {
            tokio::select! {
                loaded = &mut load => break loaded,
                // Neuložené prodloužení výměnu nezastaví, další pokus přijde za chvíli.
                _ = holds.tick() => drop(hold()),
            }
        };
        self.update(|settings| {
            settings.switching = None;
            if loaded.is_ok() {
                settings.model = Some(model.to_owned());
            }
            Ok(())
        })?;
        loaded
    }
}

impl Engine {
    /// Nechá engine načíst model a počká, až bude připravený. Umí to Basalt, llama.cpp a oMLX.
    async fn load(&self, model: &str) -> Result<()> {
        let list = self.list().await.map_err(|_| Error::Engine(self.addr))?;
        let omlx = is_omlx(&list);
        match state(list, model) {
            State::Loaded => return Ok(()),
            State::Missing => return Err(Error::UnknownName(model.to_owned())),
            State::Failed | State::Waiting => {}
        }
        let (path, body) = match omlx {
            true => (format!("/v1/models/{}/load", escaped(model)), json!({})),
            false => ("/models/load".to_owned(), json!({ "model": model })),
        };
        let loaded = timeout(LOAD_TIMEOUT, async {
            self.ask_to_load(&path, &body).await?;
            // llama.cpp odpoví hned a načítá až potom.
            loop {
                let list = self.list().await.map_err(|_| Error::Engine(self.addr))?;
                match state(list, model) {
                    State::Loaded => return Ok(()),
                    State::Waiting => sleep(CHECK_INTERVAL).await,
                    State::Missing | State::Failed => {
                        return Err(Error::ModelNotLoaded("it did not start".into()));
                    }
                }
            }
        });
        loaded.await.unwrap_or_else(|_| Err(Error::ModelNotLoaded("it takes too long".into())))
    }

    async fn ask_to_load(&self, path: &str, body: &Value) -> Result<()> {
        let unreachable = |_| Error::Engine(self.addr);
        let body = Bytes::from(body.to_string());
        let sent = self.send(Method::POST, path, Some(body)).await;
        let (response, _connection) = sent.map_err(unreachable)?;
        let status = response.status();
        let answer = collect(response).await.map_err(unreachable)?;
        match status {
            status if status.is_success() => Ok(()),
            StatusCode::NOT_FOUND
            | StatusCode::METHOD_NOT_ALLOWED
            | StatusCode::NOT_IMPLEMENTED => Err(Error::CannotLoad),
            status => Err(Error::ModelNotLoaded(reason(&answer).unwrap_or(status.to_string()))),
        }
    }
}

enum State {
    Loaded,
    Waiting,
    Failed,
    Missing,
}

fn state(list: Vec<Value>, model: &str) -> State {
    let found = read(list, None).into_iter().find(|(info, _)| info.name == model);
    match found {
        None => State::Missing,
        Some((info, _)) if info.loaded == Some(true) => State::Loaded,
        Some((_, entry)) => match &entry["status"] {
            status if status["value"] == "failed" || status["failed"] == true => State::Failed,
            _ => State::Waiting,
        },
    }
}

/// Důvod z odpovědi enginu. Uvidí ho jen poskytovatel.
fn reason(answer: &[u8]) -> Option<String> {
    let answer: Value = serde_json::from_slice(answer).ok()?;
    let places = [&answer["error"]["message"], &answer["error"], &answer["detail"]];
    let text = places.into_iter().find_map(Value::as_str)?.trim().trim_end_matches('.');
    let text: String = text.chars().filter(|c| !c.is_control()).take(LONGEST_REASON).collect();
    Some(text).filter(|text| !text.is_empty())
}

/// Název modelu do adresy. Lomítko v něm oMLX přijímá.
fn escaped(model: &str) -> String {
    let mut text = String::new();
    for byte in model.bytes() {
        match byte {
            b'a'..=b'z' | b'A'..=b'Z' | b'0'..=b'9' | b'-' | b'.' | b'_' | b'~' | b'/' => {
                text.push(byte.into());
            }
            _ => text += &format!("%{byte:02X}"),
        }
    }
    text
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn model_name_cannot_change_the_address() {
        assert_eq!(escaped("org/Model-1.5_a"), "org/Model-1.5_a");
        assert_eq!(escaped("a b?c#d%\r\n"), "a%20b%3Fc%23d%25%0D%0A");
    }

    #[test]
    fn engine_says_why_it_did_not_load() {
        for answer in [
            r#"{"error": {"message": "not enough memory."}}"#,
            r#"{"error": "not enough memory"}"#,
            r#"{"detail": "not enough memory"}"#,
        ] {
            assert_eq!(reason(answer.as_bytes()).as_deref(), Some("not enough memory"));
        }
        assert_eq!(reason(b"<html>"), None);
        assert_eq!(reason(br#"{"error": {"message": ""}}"#), None);
    }
}
