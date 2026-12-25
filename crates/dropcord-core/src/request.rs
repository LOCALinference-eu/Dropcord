//! Kontrola a úprava těla požadavku, než ho dostane engine.

use hyper::StatusCode;
use serde_json::{Map, Value, json};

use crate::{effort, gateway::Refusal, limits::Policy};

/// Cesty, které spouští model. Všechny ostatní kromě `/v1/models` jsou zakázané.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Endpoint {
    ChatCompletions,
    Completions,
    Responses,
    Messages,
    Embeddings,
}

impl Endpoint {
    pub(crate) fn from_path(path: &str) -> Option<Self> {
        Some(match path {
            "/v1/chat/completions" => Self::ChatCompletions,
            "/v1/completions" => Self::Completions,
            "/v1/responses" => Self::Responses,
            "/v1/messages" => Self::Messages,
            "/v1/embeddings" => Self::Embeddings,
            _ => return None,
        })
    }

    /// Pole s délkou odpovědi. První se doplní, když v požadavku žádné není.
    fn output_fields(self) -> &'static [&'static str] {
        match self {
            Self::ChatCompletions => &["max_tokens", "max_completion_tokens"],
            Self::Completions | Self::Messages => &["max_tokens"],
            Self::Responses => &["max_output_tokens"],
            Self::Embeddings => &[],
        }
    }
}

/// Rozšíření enginů, která by obešla délku odpovědi, znásobila práci nebo změnila
/// nastavení hostitele. Seznam vychází z gateway projektu Infercat (MIT).
const OVERRIDES: &[&str] = &[
    "n_predict",
    "max_new_tokens",
    "min_tokens",
    "num_predict",
    "ignore_eos",
    "n",
    "n_cmpl",
    "best_of",
    "use_beam_search",
    "n_probs",
    "id_slot",
    "slot_id",
    "n_keep",
    "num_keep",
    "n_discard",
    "n_ctx",
    "num_ctx",
    "priority",
    "lora",
    "options",
    "keep_alive",
    // Cizí šablona nebo kód by běžely v enginu poskytovatele.
    "chat_template",
    "logits_processors",
    "guided_decoding_backend",
    "kv_transfer_params",
    "web_search_options",
    // Výpočet na pozadí by běžel mimo frontu a počítání tokenů.
    "background",
    // Zásahy do vnitřku vLLM a SGLang, žádný agent je nepotřebuje.
    "request_id",
    "mm_processor_kwargs",
    "vllm_xargs",
    "prompt_logprobs",
];

/// Nástroje, které nespouští aplikace, ale engine, tedy počítač poskytovatele. Agenti je
/// posílají i bez vyžádání, proto se jen vynechají. Názvy mají na konci verzi.
const ENGINE_TOOLS: &[&str] = &[
    "web_search",
    "web_fetch",
    "code_interpreter",
    "code_execution",
    "file_search",
    "image_generation",
];

/// Kolik hodnot smí mít JSON. Krátká hodnota zabere v paměti i padesátkrát víc než v textu,
/// takže by i dovoleně velký požadavek zaplnil poskytovateli paměť.
const MAX_VALUES: usize = 1_000_000;

pub(crate) struct Prepared {
    /// Požadovaný název, může to být i [`crate::Models::AUTO`].
    pub(crate) model: String,
    /// Tělo bez modelu a effortu, ty se určí až těsně před odesláním.
    body: Vec<u8>,
    effort: Map<String, Value>,
    /// Klient si spotřebu ve streamu nevyžádal, takže ji z odpovědi odstraníme.
    pub(crate) hide_usage: bool,
}

impl Prepared {
    pub(crate) fn size(&self) -> usize {
        self.body.len()
    }

    /// Doplní skutečný model a jemu přizpůsobený effort na konec těla, takže se velký prompt
    /// nemusí kopírovat.
    pub(crate) fn for_model(mut self, (name, model): &(String, Value)) -> Vec<u8> {
        effort::adapt(&mut self.effort, model);
        self.effort.insert("model".to_owned(), name.as_str().into());
        let end = serde_json::to_string(&self.effort).expect("JSON hodnotu lze vždy zapsat");
        self.body.pop();
        if self.body.len() > 1 {
            self.body.push(b',');
        }
        self.body.extend_from_slice(&end.as_bytes()[1..]);
        self.body
    }
}

/// Ověří oprávnění k modelu a připraví tělo pro engine. Posílá se znovu zapsaný JSON, aby engine viděl
/// přesně to, co jsme zkontrolovali, například u zdvojených klíčů.
pub(crate) fn prepare(
    endpoint: Endpoint,
    body: &[u8],
    policy: &Policy,
) -> Result<Prepared, Refusal> {
    if count_values(body) > MAX_VALUES {
        return Err(Refusal::new(
            StatusCode::PAYLOAD_TOO_LARGE,
            "body_too_large",
            "the request has too many separate values",
        ));
    }
    let mut body: Map<String, Value> = serde_json::from_slice(body)
        .map_err(|err| Refusal::invalid(format!("the body is not a valid JSON object: {err}")))?;
    let Some(Value::String(model)) = body.shift_remove("model") else {
        return Err(Refusal::invalid("the field model is missing"));
    };
    if !policy.models.allows(&model) {
        return Err(Refusal::new(
            StatusCode::NOT_FOUND,
            "model_not_found",
            format!("the model {model} is not offered, see /v1/models for the list"),
        ));
    }
    // Definice nástrojů popisují jen podobu dat a odkaz v nich nikdo neotevře.
    let content = body.iter().filter(|(field, _)| *field != "tools");
    if content.into_iter().any(|(field, value)| is_link(field, value) || links_elsewhere(value)) {
        return Err(Refusal::invalid(
            "links to files are not allowed, send the content directly as data:",
        ));
    }
    if uses_remote_tools(&body) {
        return Err(Refusal::invalid("remote MCP servers are not allowed"));
    }
    if endpoint == Endpoint::Completions && has_more_prompts(&body) {
        return Err(Refusal::invalid("a request can contain only one prompt"));
    }

    drop_engine_tools(&mut body);
    for field in OVERRIDES {
        body.remove(*field);
    }
    if let Some(limit) = policy.max_output_tokens {
        limit_output(&mut body, endpoint.output_fields(), limit);
    }
    let streamed_usage = matches!(endpoint, Endpoint::ChatCompletions | Endpoint::Completions)
        && body.get("stream") == Some(&Value::Bool(true));
    let mut hide_usage = false;
    if streamed_usage {
        let options = body.entry("stream_options").or_insert(Value::Null);
        if !options.is_object() {
            *options = json!({});
        }
        hide_usage = options["include_usage"] != true;
        options["include_usage"] = true.into();
    }
    let effort = effort::FIELDS.into_iter();
    let effort =
        effort.filter_map(|field| Some((field.to_owned(), body.shift_remove(field)?))).collect();
    let body = serde_json::to_vec(&body).expect("JSON hodnotu lze vždy zapsat");
    Ok(Prepared { model, body, effort, hide_usage })
}

fn limit_output(body: &mut Map<String, Value>, fields: &[&str], limit: u64) {
    let mut present = false;
    for field in fields {
        let Some(value) = body.get_mut(*field) else { continue };
        present = true;
        // Nula, záporné číslo i text mohou v enginu znamenat „bez limitu“.
        if !value.as_u64().is_some_and(|tokens| (1..=limit).contains(&tokens)) {
            *value = limit.into();
        }
    }
    if let (false, Some(field)) = (present, fields.first()) {
        body.insert((*field).to_owned(), limit.into());
    }
}

/// Hodnoty se počítají podle oddělovačů mimo text, tedy ještě před čtením JSON.
fn count_values(body: &[u8]) -> usize {
    let (mut count, mut in_text, mut escaped) = (0, false, false);
    for byte in body {
        match byte {
            _ if escaped => escaped = false,
            b'\\' if in_text => escaped = true,
            b'"' => in_text = !in_text,
            b',' | b'[' | b'{' if !in_text => count += 1,
            _ => {}
        }
    }
    count
}

/// Najde obrázek, zvuk nebo soubor zadaný adresou. Engine by ji stáhl ze sítě hostitele,
/// a klient by se tak dostal k jeho místním službám.
fn links_elsewhere(value: &Value) -> bool {
    match value {
        Value::Array(items) => items.iter().any(links_elsewhere),
        Value::Object(object) => {
            let kind = object.get("type").and_then(Value::as_str);
            object.iter().any(|(key, value)| match (key.as_str(), kind) {
                // Vstup nástroje, který už aplikace spustila. Engine ho čte jen jako text.
                ("input", Some("tool_use")) => false,
                ("url", Some("url")) => is_outside(value),
                (key, _) => is_link(key, value) || links_elsewhere(value),
            })
        }
        _ => false,
    }
}

/// Obsah, který různé enginy přijímají pod různými názvy, vždy jako text, nebo objekt.
fn is_link(field: &str, value: &Value) -> bool {
    let media = [
        "image",
        "images",
        "image_url",
        "input_image",
        "audio",
        "audios",
        "audio_url",
        "video",
        "videos",
        "video_url",
        "input_video",
        "file_url",
    ];
    match field {
        // Zvuk se posílá i bez hlavičky `data:`, dvojtečku ale base64 nemá.
        "input_audio" => [value, &value["data"], &value["url"]].into_iter().any(|audio| {
            is_outside(audio) && audio.as_str().is_some_and(|text| text.contains(':'))
        }),
        // Textový zdroj bývá jen popis, odkud citace pochází.
        "source" | "file" => is_outside(&value["url"]),
        field if media.contains(&field) => {
            let listed = value.as_array().is_some_and(|items| items.iter().any(is_outside));
            is_outside(value) || is_outside(&value["url"]) || listed
        }
        _ => false,
    }
}

/// Text, který není přímo vložený obsah.
fn is_outside(value: &Value) -> bool {
    value.as_str().is_some_and(|link| {
        !link.get(..5).is_some_and(|scheme| scheme.eq_ignore_ascii_case("data:"))
    })
}

fn drop_engine_tools(body: &mut Map<String, Value>) {
    let Some(Value::Array(tools)) = body.get_mut("tools") else { return };
    let before = tools.len();
    tools.retain(|tool| {
        let kind = tool["type"].as_str().unwrap_or_default();
        !ENGINE_TOOLS.iter().any(|name| kind.starts_with(name))
    });
    // Prázdný seznam některé enginy odmítnou.
    if tools.is_empty() && before > 0 {
        body.shift_remove("tools");
        body.shift_remove("tool_choice");
    }
}

/// K MCP serveru by se připojoval engine, tedy opět ze sítě hostitele.
fn uses_remote_tools(body: &Map<String, Value>) -> bool {
    let tools = body.get("tools").and_then(Value::as_array);
    body.contains_key("mcp_servers")
        || tools.is_some_and(|tools| {
            tools.iter().any(|tool| tool["type"] == "mcp" || !tool["server_url"].is_null())
        })
}

/// Seznam promptů znásobí práci na jednom místě ve frontě. Seznam čísel je jeden prompt
/// zadaný tokeny.
fn has_more_prompts(body: &Map<String, Value>) -> bool {
    let prompts = body.get("prompt").and_then(Value::as_array);
    prompts.is_some_and(|prompts| prompts.len() > 1 && !prompts.iter().all(Value::is_number))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Models;

    fn policy() -> Policy {
        Policy {
            max_output_tokens: Some(100),
            ..Policy::new(Models::Only(["maly".to_owned()].into()))
        }
    }

    fn model(name: &str) -> (String, Value) {
        (name.to_owned(), json!({"reasoning": {"supported_efforts": ["low", "none"]}}))
    }

    fn run(endpoint: Endpoint, body: Value) -> Value {
        let Ok(prepared) = prepare(endpoint, body.to_string().as_bytes(), &policy()) else {
            panic!("odmítnuto: {body}");
        };
        serde_json::from_slice(&prepared.for_model(&model("maly"))).unwrap()
    }

    fn refused(body: &str) -> bool {
        prepare(Endpoint::ChatCompletions, body.as_bytes(), &policy()).is_err()
    }

    #[test]
    fn only_offered_models_pass() {
        assert!(!refused(r#"{"model":"maly"}"#));
        assert!(refused(r#"{"model":"velky"}"#));
        assert!(refused(r#"{"model":["maly"]}"#));
        assert!(refused(r#"{"messages":[]}"#));
        assert!(refused("[]"));
        assert!(refused("{"));
    }

    #[test]
    fn duplicate_model_cannot_smuggle_another_one() {
        assert!(refused(r#"{"model":"maly","model":"velky"}"#));
        let body = br#"{"model":"velky","model":"maly"}"#;
        let Ok(prepared) = prepare(Endpoint::ChatCompletions, body, &policy()) else { panic!() };
        let sent = String::from_utf8(prepared.for_model(&model("maly"))).unwrap();
        assert_eq!(sent, r#"{"max_tokens":100,"model":"maly"}"#);
    }

    #[test]
    fn output_length_is_limited_in_every_form() {
        let chat = |extra: Value| {
            let mut body = json!({"model": "maly"});
            body.as_object_mut().unwrap().extend(extra.as_object().unwrap().clone());
            run(Endpoint::ChatCompletions, body)
        };
        assert_eq!(chat(json!({}))["max_tokens"], 100);
        assert_eq!(chat(json!({"max_tokens": 5}))["max_tokens"], 5);
        for value in [json!(101), json!(-1), json!(0), json!("999"), json!(null)] {
            assert_eq!(chat(json!({"max_tokens": value}))["max_tokens"], 100);
        }
        let both = chat(json!({"max_tokens": 5, "max_completion_tokens": 999}));
        assert_eq!((&both["max_tokens"], &both["max_completion_tokens"]), (&json!(5), &json!(100)));
        let other = chat(json!({"n": 50, "n_predict": 9999, "options": {"num_predict": 9999}}));
        assert_eq!(other, json!({"model": "maly", "max_tokens": 100}));
        let responses = run(Endpoint::Responses, json!({"model": "maly"}));
        assert_eq!(responses["max_output_tokens"], 100);
        assert_eq!(run(Endpoint::Embeddings, json!({"model": "maly"})), json!({"model": "maly"}));
    }

    #[test]
    fn links_to_other_servers_are_refused() {
        let message = |part: Value| {
            json!({"model": "maly", "messages": [{"role": "user", "content": [part]}]}).to_string()
        };
        let image = |url: &str| message(json!({"type": "image_url", "image_url": {"url": url}}));
        assert!(refused(&image("http://192.168.1.1/")));
        assert!(refused(&image("file:///etc/passwd")));
        assert!(!refused(&image("data:image/png;base64,AAAA")));
        assert!(refused(&message(json!({"type": "input_image", "image_url": "http://x/"}))));
        let source = json!({"type": "image", "source": {"type": "url", "url": "http://x/"}});
        assert!(refused(&message(source)));
        assert!(refused(&message(json!({"source": {"url": "http://x/"}}))));
        assert!(refused(&message(json!({"type": "file", "file": {"url": "/etc/passwd"}}))));
        assert!(!refused(&message(json!({"source": {"url": "data:image/png;base64,AAAA"}}))));
        let cited = json!({"type": "search_result", "source": "https://x/", "title": "a"});
        assert!(!refused(&message(cited)));
        // Podoby, které přijímají jen některé enginy.
        assert!(refused(&message(json!({"type": "image", "image": "http://x/"}))));
        assert!(refused(&message(json!({"type": "video", "video": {"url": "/etc/passwd"}}))));
        assert!(refused(&message(json!({"type": "x", "images": ["http://x/"]}))));
        let audio = |data: &str| {
            message(json!({"type": "input_audio", "input_audio": {"data": data, "format": "wav"}}))
        };
        assert!(refused(&audio("file:///etc/passwd")) && !refused(&audio("/9j/4AAQ")));
        for body in [r#""input":[{"image":"http://x/"}]"#, r#""image":"http://x/""#] {
            assert!(refused(&format!(r#"{{"model":"maly",{body}}}"#)), "{body}");
        }
        // Agent si vlastními nástroji smí otevírat, co chce. Spouští je na svém počítači.
        let used = json!({"type": "tool_use", "name": "a", "input":
            {"image": "postgres:16", "source": {"url": "http://x/"}}});
        assert!(!refused(&message(used)));
        let schema = json!({"model": "maly", "tools": [{"type": "function", "x":
            {"image": "a", "source": {"url": "http://x/"}}}]});
        assert!(!refused(&schema.to_string()));
        // Odkaz v textu je v pořádku.
        assert!(!refused(&message(json!({"type": "text", "text": "http://x/"}))));
    }

    #[test]
    fn work_outside_the_queue_and_remote_tools_are_refused() {
        let tools = |tool: Value| json!({"model": "maly", "tools": [tool]}).to_string();
        assert!(refused(&tools(json!({"type": "mcp", "server_url": "http://x/"}))));
        assert!(!refused(&tools(json!({"type": "function", "name": "mcp"}))));
        assert!(refused(r#"{"model":"maly","mcp_servers":[{"url":"http://x/"}]}"#));

        let inside = json!({"model": "maly", "background": true, "request_id": "a",
            "mm_processor_kwargs": {}, "vllm_xargs": {}, "prompt_logprobs": 5});
        let sent = run(Endpoint::Responses, inside);
        assert_eq!(sent, json!({"model": "maly", "max_output_tokens": 100}));

        let completion = |prompt: Value| {
            let body = json!({"model": "maly", "prompt": prompt}).to_string();
            prepare(Endpoint::Completions, body.as_bytes(), &policy()).is_ok()
        };
        assert!(completion(json!("a")) && completion(json!(["a"])) && completion(json!([1, 2])));
        assert!(!completion(json!(["a", "b"])) && !completion(json!([[1], [2]])));
    }

    #[test]
    fn tools_run_by_the_engine_are_left_out() {
        let tools = |tools: Value| {
            let body = json!({"model": "maly", "tools": tools, "tool_choice": "auto"});
            run(Endpoint::Responses, body)
        };
        let own = json!({"type": "function", "name": "web_search"});
        let sent =
            tools(json!([{"type": "web_search_preview"}, own, {"type": "code_interpreter"}]));
        assert_eq!((&sent["tools"], &sent["tool_choice"]), (&json!([own]), &json!("auto")));
        let sent = tools(json!([{"type": "web_search_20250305", "name": "web_search"}]));
        assert!(sent.get("tools").is_none() && sent.get("tool_choice").is_none(), "{sent}");
    }

    #[test]
    fn small_request_cannot_fill_the_memory() {
        let values = |count| format!(r#"{{"model":"maly","messages":[{}0]}}"#, "0,".repeat(count));
        assert!(!refused(&values(1000)));
        assert!(refused(&values(MAX_VALUES)));
        // Čárky a závorky v textu se nepočítají, ani za uvozovkou v něm.
        let text = json!({"model": "maly", "messages": [format!("\"{}", ",[".repeat(MAX_VALUES))]});
        assert!(!refused(&text.to_string()));
    }

    #[test]
    fn usage_is_requested_and_hidden_only_when_needed() {
        let stream = |options: Value| {
            let body = json!({"model": "maly", "stream": true, "stream_options": options});
            let Ok(prepared) =
                prepare(Endpoint::ChatCompletions, body.to_string().as_bytes(), &policy())
            else {
                panic!()
            };
            let hidden = prepared.hide_usage;
            let sent: Value = serde_json::from_slice(&prepared.for_model(&model("maly"))).unwrap();
            assert_eq!(sent["stream_options"]["include_usage"], true);
            hidden
        };
        assert!(stream(Value::Null));
        assert!(stream(json!({"include_usage": false})));
        assert!(!stream(json!({"include_usage": true})));
    }

    #[test]
    fn effort_follows_the_loaded_model() {
        let sent =
            run(Endpoint::Responses, json!({"model": "maly", "reasoning": {"effort": "high"}}));
        assert_eq!(sent["reasoning"], json!({"effort": "low"}));
        // Bez effortu platí výchozí hodnota poskytovatele, nic se nedoplňuje.
        assert!(run(Endpoint::Responses, json!({"model": "maly"})).get("reasoning").is_none());
    }

    #[test]
    fn key_order_is_preserved() {
        let body = br#"{"model":"maly","x":[{"z":1,"a":2}],"max_tokens":1}"#;
        let Ok(prepared) = prepare(Endpoint::ChatCompletions, body, &policy()) else { panic!() };
        let sent = String::from_utf8(prepared.for_model(&model("a\"b"))).unwrap();
        assert_eq!(sent, r#"{"x":[{"z":1,"a":2}],"max_tokens":1,"model":"a\"b"}"#);
    }
}
