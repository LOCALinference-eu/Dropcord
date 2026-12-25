//! Co se zařízení dozví o enginu: jen to, co potřebuje k práci s modelem.
//!
//! Engine o sobě říká víc. U llama.cpp a vLLM bývá názvem modelu cesta k souboru, tedy i jméno
//! uživatele, a chyby popisují nastavení serveru.

use hyper::StatusCode;
use serde_json::{Map, Value, json};

use crate::{gateway::Refusal, models::context};

/// Název modelu pro zařízení. Z cesty k souboru zůstane jen poslední část.
pub(crate) fn shown_name(name: &str) -> &str {
    let bytes = name.as_bytes();
    let drive = bytes.len() > 2 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':';
    // Názvy z Hugging Face, například `autor/model`, cesty nejsou.
    let is_path = name.starts_with(['/', '\\', '~'])
        || ["./", "../", "file:"].iter().any(|start| name.starts_with(start))
        || drive && matches!(bytes[2], b'/' | b'\\')
        || name.contains('\\')
        || name.to_ascii_lowercase().ends_with(".gguf");
    let last = name.trim_end_matches(['/', '\\']).rsplit(['/', '\\']).next();
    last.filter(|last| is_path && !last.is_empty()).unwrap_or(name)
}

/// Údaje o modelu, které čtou klient, plugin pro OpenCode a běžné knihovny.
pub(crate) fn shown_model(id: &str, name: &str, model: &Value) -> Value {
    let mut shown = json!({"id": id, "object": "model"});
    for field in ["created", "owned_by", "context_length", "max_model_len"] {
        if model[field].is_u64() || field == "owned_by" && model[field].is_string() {
            shown[field] = model[field].clone();
        }
    }
    if id != name {
        shown["name"] = format!("{id} ({name})").into();
    } else if let Some(title) = model["name"].as_str() {
        shown["name"] = shown_name(title).into();
    }
    shown["root"] = name.into();
    for (group, fields) in [
        ("meta", &["n_ctx"][..]),
        ("architecture", &["input_modalities", "output_modalities"]),
        ("reasoning", &["supported_efforts", "default_effort"]),
    ] {
        let known = fields.iter().filter(|field| !model[group][**field].is_null());
        let known: Map<_, _> =
            known.map(|field| ((*field).to_owned(), model[group][*field].clone())).collect();
        if !known.is_empty() {
            shown[group] = known.into();
        }
    }
    shown
}

/// Úprava odpovědí jednoho modelu.
pub(crate) struct Disclosure {
    /// Skutečný a ukazovaný název zapsané v JSON, když se liší.
    names: Option<(Vec<u8>, Vec<u8>)>,
    context: Option<u64>,
}

impl Disclosure {
    pub(crate) fn new((name, model): &(String, Value)) -> Self {
        let json = |name: &str| Value::from(name).to_string().into_bytes();
        let shown = shown_name(name);
        let names = (shown != name).then(|| (json(name), json(shown)));
        Self { names, context: context(model) }
    }

    /// Odmítnutí od enginu bez jeho vlastních slov, stav zůstává.
    pub(crate) fn refusal(&self, status: StatusCode, body: &[u8]) -> Refusal {
        let (code, message) = self.explain(status, &String::from_utf8_lossy(body));
        Refusal::new(status, code, message)
    }

    fn explain(&self, status: StatusCode, text: &str) -> (&'static str, String) {
        if is_context_overflow(text) {
            return ("context_length_exceeded", self.overflow(text));
        }
        let message = match status {
            StatusCode::TOO_MANY_REQUESTS | StatusCode::SERVICE_UNAVAILABLE => {
                "the provider's engine is busy, try again later"
            }
            status if status.is_server_error() => "the provider's engine failed to answer",
            _ => {
                "the provider's engine refused the request, \
                 it may not support something the app sent"
            }
        };
        ("engine_error", message.to_owned())
    }

    /// Podle těchto slov a čísel agenti poznají, že mají konverzaci zkrátit a o kolik.
    fn overflow(&self, text: &str) -> String {
        let numbers = || text.split(|c: char| !c.is_ascii_digit()).filter_map(|n| n.parse().ok());
        match self.context {
            Some(limit) => match numbers().filter(|number: &u64| *number > limit).max() {
                Some(size) => format!(
                    "prompt is too long: {size} tokens > {limit} maximum, \
                     it exceeds the context window"
                ),
                None => format!(
                    "prompt is too long: with max_tokens it exceeds the context window, \
                     maximum context length is {limit} tokens"
                ),
            },
            None => "prompt is too long: it exceeds the context window".to_owned(),
        }
    }

    /// V celé odpovědi nebo události nahradí cestu k modelu jeho názvem.
    pub(crate) fn rename(&self, data: Vec<u8>) -> Vec<u8> {
        const KEY: &[u8] = b"\"model\":";
        let Some((real, shown)) = &self.names else { return data };
        let mut output = Vec::with_capacity(data.len());
        let mut rest = &data[..];
        // Uvozovky uvnitř textu mají před sebou zpětné lomítko, takže se text odpovědi nezmění.
        while let Some(at) = rest.windows(KEY.len()).position(|part| part == KEY) {
            let value = at + KEY.len();
            let spaces = rest[value..].iter().take_while(|byte| **byte == b' ').count();
            output.extend_from_slice(&rest[..value + spaces]);
            rest = &rest[value + spaces..];
            if let Some(after) = rest.strip_prefix(&real[..]) {
                output.extend_from_slice(shown);
                rest = after;
            }
        }
        output.extend_from_slice(rest);
        output
    }

    /// Chyba, kterou engine ohlásil až v běžící odpovědi. `None`, když to chyba není.
    pub(crate) fn hide_error(&self, event: &[u8], value: &mut Value) -> Option<Vec<u8>> {
        let mut found = false;
        for path in ["/error", "/response/error"] {
            if let Some(error) = value.pointer_mut(path).filter(|error| !error.is_null()) {
                let status = StatusCode::INTERNAL_SERVER_ERROR;
                let (code, message) = self.explain(status, &error.to_string());
                *error = json!({"message": message, "type": "api_error", "code": code});
                found = true;
            }
        }
        // Responses mají u samostatné chyby text přímo v události.
        if value["type"] == "error" && value["message"].is_string() {
            let (code, message) =
                self.explain(StatusCode::INTERNAL_SERVER_ERROR, &value.to_string());
            *value = json!({"type": "error", "code": code, "message": message});
            found = true;
        }
        found.then(|| {
            let lines = event.split(|byte| *byte == b'\n');
            let kept = lines.filter(|line| line.starts_with(b"event:"));
            let mut output: Vec<u8> = kept.flat_map(|line| [line, b"\n"].concat()).collect();
            output.extend_from_slice(format!("data: {value}\n\n").as_bytes());
            output
        })
    }
}

/// Slova, kterými příliš dlouhou konverzaci hlásí Basalt, llama.cpp, vLLM, Ollama, LM Studio
/// a rozhraní OpenAI a Anthropic.
fn is_context_overflow(text: &str) -> bool {
    let text = text.to_ascii_lowercase();
    let words = [
        "context_length_exceeded",
        "exceed_context_size",
        "context window",
        "context length",
        "context size",
        "context_length",
        "exceeds the context",
        "exceed the context",
        "exceeds context",
        "prompt is too long",
        "prompt too long",
        "input is too long",
        "input too long",
    ];
    words.iter().any(|word| text.contains(word))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn disclosure(name: &str) -> Disclosure {
        Disclosure::new(&(name.to_owned(), json!({"context_length": 262_144})))
    }

    fn message(body: &str) -> String {
        disclosure("maly").explain(StatusCode::BAD_REQUEST, body).1
    }

    #[test]
    fn paths_are_shortened_and_names_kept() {
        for (name, shown) in [
            ("/home/petr/modely/maly.gguf", "maly.gguf"),
            ("C:\\Users\\petr\\maly.gguf", "maly.gguf"),
            ("D:/modely/maly.gguf", "maly.gguf"),
            ("modely/maly.GGUF", "maly.GGUF"),
            ("../maly", "maly"),
            ("~/modely/maly/", "maly"),
            ("autor/model", "autor/model"),
            ("autor/model:Q4_K_M", "autor/model:Q4_K_M"),
            ("qwen4:35b", "qwen4:35b"),
            ("flash-next", "flash-next"),
            ("/", "/"),
            ("", ""),
        ] {
            assert_eq!(shown_name(name), shown, "{name}");
        }
    }

    #[test]
    fn list_has_only_known_fields() {
        let model = json!({
            "id": "/home/petr/maly.gguf", "object": "model", "owned_by": "llamacpp", "created": 1,
            "root": "/home/petr/maly.gguf", "name": "/home/petr/maly.gguf", "permission": [{}],
            "status": {"value": "loaded", "args": ["--api-key", "tajny"]},
            "meta": {"n_ctx": 5, "path": "/home/petr"}, "gpus": 2,
            "architecture": {"input_modalities": ["text", "image"], "tokenizer": "x"},
            "reasoning": {"supported_efforts": ["low"], "default_effort": "low", "x": 1},
        });
        let shown = shown_model("maly.gguf", "maly.gguf", &model);
        let expected = json!({
            "id": "maly.gguf", "object": "model", "created": 1, "owned_by": "llamacpp",
            "name": "maly.gguf", "root": "maly.gguf", "meta": {"n_ctx": 5},
            "architecture": {"input_modalities": ["text", "image"]},
            "reasoning": {"supported_efforts": ["low"], "default_effort": "low"},
        });
        assert_eq!(shown, expected);
        assert_eq!(shown_model("auto", "maly", &json!({}))["name"], "auto (maly)");
    }

    /// První text je skutečný z Basaltu, další podle dokumentace a zdrojového kódu enginů.
    #[test]
    fn agents_still_learn_that_the_prompt_is_too_long() {
        for body in [
            "request exceeds the context window: prompt (600013 tokens) + max tokens (1) exceeds \
             the context (262144); start the server with --fit-max-tokens",
            r#"{"error":{"code":400,"message":"request (600013 tokens) exceeds the available
                context size (262144 tokens), try increasing it","type":"exceed_context_size_error"}}"#,
            "This model's maximum context length is 262144 tokens. However, you requested 600013 \
             tokens (600012 in the messages, 1 in the completion).",
        ] {
            let text = message(body);
            assert!(
                text.starts_with("prompt is too long: 600013 tokens > 262144 maximum"),
                "{text}"
            );
            assert!(text.contains("exceeds the context window"), "{text}");
        }
        let together = message("prompt (262000 tokens) + max tokens (32000) exceeds the context");
        assert!(together.contains("maximum context length is 262144 tokens"), "{together}");
        let (code, _) = disclosure("maly").explain(StatusCode::BAD_REQUEST, "context window");
        assert_eq!(code, "context_length_exceeded");
    }

    #[test]
    fn other_errors_do_not_reveal_the_engine() {
        let engine = disclosure("maly");
        for status in [400, 422, 429, 500, 503] {
            let status = StatusCode::from_u16(status).unwrap();
            let (code, text) = engine.explain(status, "cannot open /home/petr/templates/x.jinja");
            assert!(code == "engine_error" && !text.contains("petr"), "{text}");
        }
    }

    #[test]
    fn path_disappears_from_answers_but_not_from_text() {
        let engine = disclosure("C:\\modely\\maly.gguf");
        let event = r#"data: {"model": "C:\\modely\\maly.gguf","x":{"model":"C:\\modely\\maly.gguf"},"t":"\"model\":\"C:\\modely\\maly.gguf\""}"#;
        let expected = r#"data: {"model": "maly.gguf","x":{"model":"maly.gguf"},"t":"\"model\":\"C:\\modely\\maly.gguf\""}"#;
        assert_eq!(String::from_utf8(engine.rename(event.into())).unwrap(), expected);
        assert_eq!(disclosure("maly").rename(event.into()), event.as_bytes());
    }
}
