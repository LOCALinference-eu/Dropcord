//! Které modely se nabízejí: jen ty, které má poskytovatel právě načtené.
//!
//! Požadavek na jiný model by engine přiměl vyměnit ten, se kterým poskytovatel pracuje,
//! a zatížil by mu počítač. Proto k enginu nikdy neprojde.

use hyper::StatusCode;
use serde_json::{Value, json};

use crate::{
    Models,
    disclosure::{shown_model, shown_name},
    gateway::Refusal,
};

/// Model, jak ho uvádí engine.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct EngineModel {
    pub name: String,
    /// `None`, když engine neříká, co má načtené, a poskytovatel tento model nevybral.
    /// Takový model se nenabízí.
    pub loaded: Option<bool>,
    /// Délka kontextu v tokenech, pokud ji engine uvádí.
    pub context: Option<u64>,
    /// Vlastník modelu podle enginu. U většiny enginů prozradí, který to je.
    pub owner: Option<String>,
}

impl EngineModel {
    /// Který z modelů počítač sdílí, viz [`shared`]. `chosen` je [`crate::Engine::model`].
    pub fn shared<'a>(models: &'a [Self], chosen: Option<&str>) -> Option<&'a Self> {
        let loaded = models.iter().filter(|model| model.loaded == Some(true));
        loaded.min_by_key(|model| Some(&*model.name) != chosen)
    }
}

/// Vlastník modelu u enginů, které načítají podle požadavku a stav v tomto seznamu nehlásí:
/// oMLX, Ollama a LM Studio.
const ON_DEMAND: [&str; 3] = ["omlx", "library", "organization_owner"];

/// oMLX hlásí stav modelů zvlášť, ne v běžném seznamu.
pub(crate) const OMLX_STATUS_PATH: &str = "/v1/models/status";

pub(crate) fn is_omlx(list: &[Value]) -> bool {
    list.iter().any(|model| model["owned_by"] == "omlx")
}

/// Doplní do seznamu oMLX stav a úrovně uvažování ve tvaru, jaký hlásí Basalt.
///
/// Tentýž model tam bývá pod několika názvy a vedle něj i modely na zvuk nebo vyhledávání.
/// Zůstane první název každého modelu, který umí psát.
pub(crate) fn add_omlx_status(list: Vec<Value>, status: &Value) -> Vec<Value> {
    let Some(known) = status["models"].as_array() else { return list };
    let mut seen = std::collections::HashSet::new();
    let models = list.into_iter().filter_map(|mut model| {
        let id = model["id"].as_str()?;
        let named = |entry: &&Value| {
            let more = entry["additional_aliases"].as_array().into_iter().flatten();
            entry["id"] == id || entry["model_alias"] == id || more.into_iter().any(|a| a == id)
        };
        let entry = known.iter().find(named)?;
        let source = entry["source_model_id"].as_str().or(entry["id"].as_str())?;
        if !matches!(entry["model_type"].as_str(), Some("llm" | "vlm")) || !seen.insert(source) {
            return None;
        }
        let value = match (&entry["loaded"], &entry["is_loading"]) {
            (_, Value::Bool(true)) => "loading",
            (Value::Bool(true), _) => "loaded",
            _ => "unloaded",
        };
        model["status"] = json!({"value": value});
        let levels = entry["reasoning_levels"].as_array().into_iter().flatten();
        let efforts: Vec<_> = levels
            .filter_map(Value::as_str)
            .filter(|level| *level != "on")
            .map(|level| if level == "off" { "none" } else { level })
            .collect();
        // Samotné vypnutí by z každé jiné úrovně udělalo vypnuté uvažování.
        if efforts.iter().any(|effort| *effort != "none") {
            model["reasoning"] = json!({"supported_efforts": efforts});
        }
        Some(model)
    });
    models.collect()
}

/// Když engine délku neuvádí, raději méně, stejně jako v `opencode.js`. Delší prompt by odmítl.
pub(crate) const UNKNOWN_CONTEXT: u64 = 32_768;

/// Délka kontextu. Každý engine ji uvádí jinde.
pub(crate) fn context(model: &Value) -> Option<u64> {
    [&model["context_length"], &model["meta"]["n_ctx"], &model["max_model_len"]]
        .into_iter()
        .find_map(Value::as_u64)
}

/// Zkrátí uvedenou délku kontextu, delší model se tak vydává za kratší.
pub(crate) fn limit_context(model: &mut Value, limit: u64) {
    if context(model).is_none() {
        model["context_length"] = limit.into();
    }
    for field in ["/context_length", "/meta/n_ctx", "/max_model_len"] {
        if let Some(length) = model.pointer_mut(field)
            && length.as_u64().is_some_and(|length| length > limit)
        {
            *length = limit.into();
        }
    }
}

/// Přečte seznam enginu. `chosen` je model vybraný poskytovatelem. U enginu, který svůj stav
/// hlásí, má přednost hlášený stav.
pub(crate) fn read(list: Vec<Value>, chosen: Option<&str>) -> Vec<(EngineModel, Value)> {
    // Engine spuštěný s jediným modelem nemá co přepínat, takže ho má načtený.
    let single = matches!(&list[..], [model]
        if !model["owned_by"].as_str().is_some_and(|owner| ON_DEMAND.contains(&owner)));
    let models = list.into_iter().filter_map(|model| {
        let name = model["id"].as_str()?.to_owned();
        let status = model["status"]["value"].as_str();
        // Uspaný model by první dotaz vrátil do paměti grafiky.
        let loaded = status.map(|status| status == "loaded" && model["asleep"] != true);
        let assumed = (single || chosen == Some(&*name)).then_some(true);
        let info = EngineModel {
            name,
            loaded: loaded.or(assumed),
            context: context(&model),
            owner: model["owned_by"].as_str().map(ToOwned::to_owned),
        };
        Some((info, model))
    });
    models.collect()
}

/// Model, který počítač sdílí. Je jen jeden, i když jich má engine načtených víc: ten vybraný,
/// jinak první. Má tak pro sebe celý výkon a jeho cache nikdo nevytlačí.
fn shared(list: Vec<Value>, chosen: Option<&str>) -> Option<(String, Value)> {
    let models = read(list, chosen).into_iter();
    let loaded = models.filter(|(model, _)| model.loaded == Some(true));
    // Z více stejných vrátí první.
    loaded.map(|(model, value)| (model.name, value)).min_by_key(|(name, _)| Some(&**name) != chosen)
}

/// Určí model pro požadavek, nebo ho odmítne, když by engine musel něco načíst.
pub(crate) fn choose(
    list: Vec<Value>,
    chosen: Option<&str>,
    requested: &str,
) -> Result<(String, Value), Refusal> {
    let silent = |model: &Value| model["status"]["value"].is_null();
    let unknown = !list.is_empty() && list.iter().all(silent);
    let shared = shared(list, chosen);
    let found = match requested {
        Models::AUTO => shared,
        // Zařízení zná jen zkrácený název, dříve ale dostávalo i celou cestu.
        name => shared.filter(|(model, _)| model == name || shown_name(model) == name),
    };
    found.ok_or_else(|| {
        let message = match requested {
            Models::AUTO if unknown => "the provider has not chosen a model to share yet".into(),
            Models::AUTO => "the provider has no model loaded right now".into(),
            name => format!("the provider does not share the model {name} right now"),
        };
        Refusal::new(StatusCode::SERVICE_UNAVAILABLE, "model_not_loaded", message)
    })
}

/// Seznam pro zařízení, jen s [vybranými údaji](shown_model). `auto` je první a má vlastnosti
/// modelu, který za ním právě je.
pub(crate) fn offer(list: Vec<Value>, chosen: Option<&str>, allowed: &Models) -> Vec<Value> {
    let shared = shared(list, chosen);
    let auto = shared.as_ref().filter(|_| allowed.allows(Models::AUTO));
    let auto = auto.map(|(name, model)| shown_model(Models::AUTO, shown_name(name), model));
    let named = shared.iter().filter(|(name, _)| name != Models::AUTO && allowed.allows(name));
    let named = named.map(|(name, model)| shown_model(shown_name(name), shown_name(name), model));
    auto.into_iter().chain(named).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn model(name: &str, status: &str) -> Value {
        json!({"id": name, "status": {"value": status}, "context_length": 1000})
    }

    fn name(chosen: Result<(String, Value), Refusal>) -> Option<String> {
        chosen.ok().map(|(name, _)| name)
    }

    fn chosen(list: &[Value], requested: &str) -> Option<String> {
        name(choose(list.to_vec(), None, requested))
    }

    #[test]
    fn auto_follows_the_loaded_model() {
        let before = [model("stary", "loaded"), model("novy", "unloaded")];
        let after = [model("stary", "unloaded"), model("novy", "loaded")];
        assert_eq!(chosen(&before, "auto").as_deref(), Some("stary"));
        assert_eq!(chosen(&after, "auto").as_deref(), Some("novy"));
        assert_eq!(chosen(&after, "novy").as_deref(), Some("novy"));
        assert_eq!(chosen(&after, "stary"), None);
    }

    #[test]
    fn model_named_by_a_path_works_under_its_short_name() {
        let path = "/home/petr/modely/maly.gguf";
        let list = || vec![model(path, "loaded"), model("velky", "loaded")];
        for requested in ["auto", "maly.gguf", path] {
            assert_eq!(chosen(&list(), requested).as_deref(), Some(path), "{requested}");
        }
        // Poskytovatel mohl povolit celou cestu, zařízení ji nevidí ani tak.
        for allowed in [Models::All, Models::Only([path.to_owned(), "auto".to_owned()].into())] {
            assert!(allowed.allows("maly.gguf"));
            let offered = json!(offer(list(), None, &allowed));
            assert_eq!(
                (&offered[0]["root"], &offered[1]["id"]),
                (&json!("maly.gguf"), &json!("maly.gguf"))
            );
            assert!(!offered.to_string().contains("petr"), "{offered}");
        }
        assert!(!Models::Only([path.to_owned()].into()).allows("velky"));
    }

    #[test]
    fn context_can_only_be_shortened() {
        let mut full = json!({"id": "a", "context_length": 200, "meta": {"n_ctx": 50}});
        limit_context(&mut full, 100);
        assert_eq!(full, json!({"id": "a", "context_length": 100, "meta": {"n_ctx": 50}}));
        let mut silent = json!({"id": "a"});
        limit_context(&mut silent, 100);
        assert_eq!(context(&silent), Some(100));
    }

    #[test]
    fn nothing_is_ever_loaded_for_a_client() {
        let mut asleep = model("a", "loaded");
        asleep["asleep"] = true.into();
        for state in [
            asleep,
            model("a", "loading"),
            model("a", "unloaded"),
            model("a", "failed"),
            json!({"id": "a", "owned_by": "omlx"}),
            json!({"id": "a", "owned_by": "library"}),
        ] {
            let list = [state];
            assert_eq!((chosen(&list, "auto"), chosen(&list, "a")), (None, None), "{list:?}");
            assert!(offer(list.to_vec(), None, &Models::All).is_empty(), "{list:?}");
        }
        assert_eq!(chosen(&[], "auto"), None);
    }

    #[test]
    fn only_one_loaded_model_is_shared() {
        let list = || vec![model("a", "unloaded"), model("b", "loaded"), model("c", "loaded")];
        let names = |allowed: &Models| {
            let offered = offer(list(), None, allowed);
            offered.iter().map(|m| m["id"].as_str().unwrap().to_owned()).collect::<Vec<_>>()
        };
        assert_eq!(names(&Models::All), ["auto", "b"]);
        assert_eq!(names(&Models::auto()), ["auto"]);
        assert!(names(&Models::Only(["a".to_owned(), "c".to_owned()].into())).is_empty());
        assert_eq!((chosen(&list(), "b").as_deref(), chosen(&list(), "c")), (Some("b"), None));
        assert_eq!(name(choose(list(), Some("c"), "c")).as_deref(), Some("c"));
        let auto = &offer(list(), None, &Models::auto())[0];
        assert_eq!((&auto["name"], &auto["context_length"]), (&json!("auto (b)"), &json!(1000)));
    }

    /// Gufo uvádí jen to, co běží, a stav modelu k tomu nehlásí.
    #[test]
    fn gufo_with_one_model_needs_no_choice() {
        let text = json!({"id": "qwen", "object": "model", "created": 1, "owned_by": "gufo",
            "context_length": 131_072, "architecture": {"input_modalities": ["text"]}});
        assert_eq!(chosen(std::slice::from_ref(&text), "auto").as_deref(), Some("qwen"));
        assert_eq!(context(&text), Some(131_072));
        let speech = json!({"id": "tts", "object": "model", "owned_by": "gufo"});
        let both = vec![text, speech];
        assert_eq!(chosen(&both, "auto"), None);
        assert_eq!(name(choose(both, Some("qwen"), "auto")).as_deref(), Some("qwen"));
    }

    /// Tvar podle zdrojového kódu oMLX z 24. 12. 2026.
    #[test]
    fn omlx_status_tells_which_model_is_loaded() {
        let item = |id: &str, kind: &str| json!({"id": id, "owned_by": "omlx", "model_type": kind, "max_model_len": 9000});
        let list = vec![
            item("hlas", "audio_tts"),
            item("prvni", "llm"),
            item("prezdivka", "vlm"),
            item("druha-prezdivka", "vlm"),
            item("druhy:profil", "vlm"),
            item("claude-uroven", "llm"),
        ];
        let entry = |id: &str, kind: &str, loaded: bool| json!({"id": id, "model_type": kind, "loaded": loaded, "is_loading": false});
        let mut second = entry("druhy", "vlm", true);
        second["model_alias"] = "prezdivka".into();
        second["additional_aliases"] = json!(["druha-prezdivka"]);
        second["reasoning_levels"] = json!(["off", "low", "high"]);
        let mut profile = entry("druhy:profil", "vlm", true);
        profile["source_model_id"] = "druhy".into();
        let mut first = entry("prvni", "llm", false);
        first["reasoning_levels"] = json!(["off", "on"]);
        let status = json!({"models": [entry("hlas", "audio_tts", true), first, second, profile]});

        let merged = add_omlx_status(list.clone(), &status);
        let names: Vec<_> = merged.iter().map(|model| model["id"].as_str().unwrap()).collect();
        assert_eq!(names, ["prvni", "prezdivka"]);
        assert_eq!(chosen(&merged, "auto").as_deref(), Some("prezdivka"));
        assert_eq!(chosen(&merged, "prvni"), None);
        assert_eq!(context(&merged[1]), Some(9000));
        assert_eq!(merged[1]["reasoning"]["supported_efforts"], json!(["none", "low", "high"]));
        assert!(merged[0]["reasoning"].is_null());

        // Bez stavu zůstává ruční výběr.
        assert_eq!(add_omlx_status(list.clone(), &json!({"error": "x"})), list);
        assert_eq!(chosen(&list, "auto"), None);
    }

    #[test]
    fn engine_with_a_single_model_needs_no_choice() {
        let list = [json!({"id": "a"})];
        assert_eq!((chosen(&list, "auto"), chosen(&list, "b")), (Some("a".into()), None));
        // Engine mohl být mezitím spuštěný s jiným modelem, než jaký poskytovatel vybral.
        assert_eq!(name(choose(list.to_vec(), Some("b"), "auto")).as_deref(), Some("a"));
    }

    #[test]
    fn provider_chooses_when_the_engine_does_not_say() {
        let list = || vec![json!({"id": "a"}), json!({"id": "b"})];
        assert!(choose(list(), None, "auto").is_err());
        assert_eq!(name(choose(list(), Some("b"), "auto")).as_deref(), Some("b"));
        assert!(choose(list(), Some("b"), "a").is_err());
        assert!(choose(list(), Some("neni"), "auto").is_err());
        assert_eq!(offer(list(), Some("b"), &Models::All).len(), 2);
    }

    #[test]
    fn choice_only_orders_models_of_an_engine_that_reports() {
        let list = |b: &str| vec![model("a", "loaded"), model("b", b)];
        let auto = |list| name(choose(list, Some("b"), "auto"));
        assert_eq!(auto(list("loaded")).as_deref(), Some("b"));
        assert_eq!(auto(list("unloaded")).as_deref(), Some("a"));
        assert!(choose(list("unloaded"), Some("b"), "b").is_err());
    }
}
