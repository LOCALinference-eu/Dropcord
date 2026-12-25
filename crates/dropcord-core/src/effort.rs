//! Převod hloubky uvažování na úroveň, kterou načtený model má.
//!
//! Aplikace klienta zůstane nastavená, i když poskytovatel vymění model za jiný s jinými
//! úrovněmi. Když úroveň nepošle, platí výchozí hodnota poskytovatele.

use serde_json::{Map, Value};

/// Od nejmenší.
const LEVELS: [&str; 7] = ["none", "minimal", "low", "medium", "high", "xhigh", "max"];

/// Pole požadavku, ve kterých může effort být: Chat Completions, Responses a Messages.
pub(crate) const FIELDS: [&str; 3] = ["reasoning_effort", "reasoning", "output_config"];

/// Upraví effort v těchto polích podle úrovní, které model uvádí. Bez nich nic nemění.
pub(crate) fn adapt(fields: &mut Map<String, Value>, model: &Value) {
    let supported = model["reasoning"]["supported_efforts"].as_array();
    let supported: Vec<_> = supported.into_iter().flatten().filter_map(Value::as_str).collect();
    for (name, value) in fields {
        let effort = match name.as_str() {
            "reasoning_effort" => Some(value),
            _ => value.get_mut("effort"),
        };
        if let Some(effort) = effort
            && let Some(better) = effort.as_str().and_then(|effort| nearest(effort, &supported))
        {
            *effort = better.into();
        }
    }
}

/// Nejbližší nižší úroveň, aby poskytovatel nedostal víc práce, než klient chtěl. Když
/// model nižší nemá, tak jeho nejnižší. `None` nechá hodnotu být.
fn nearest<'a>(wanted: &str, supported: &[&'a str]) -> Option<&'a str> {
    let rank = |effort: &str| LEVELS.iter().position(|level| *level == effort);
    let wanted = rank(wanted)?;
    let known = supported.iter().filter_map(|effort| Some((rank(effort)?, *effort)));
    let lower = known.clone().filter(|(rank, _)| *rank <= wanted).max();
    lower.or_else(|| known.min()).map(|(_, effort)| effort)
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn effort_moves_to_the_nearest_lower_level() {
        let flash = ["xhigh", "medium", "low", "none"];
        let nano = ["max", "high", "low"];
        for (wanted, supported, expected) in [
            ("high", &flash[..], Some("medium")),
            ("max", &flash, Some("xhigh")),
            ("minimal", &flash, Some("none")),
            ("medium", &flash, Some("medium")),
            ("medium", &nano, Some("low")),
            ("none", &nano, Some("low")),
            ("nesmysl", &nano, None),
            ("high", &[], None),
        ] {
            assert_eq!(nearest(wanted, supported), expected, "{wanted} z {supported:?}");
        }
    }

    #[test]
    fn every_api_is_covered() {
        let model = json!({"reasoning": {"supported_efforts": ["low", "none"]}});
        let mut fields = json!({
            "reasoning_effort": "high",
            "reasoning": {"effort": "high", "summary": "auto"},
            "output_config": {"effort": "max"},
        });
        let expected = json!({
            "reasoning_effort": "low",
            "reasoning": {"effort": "low", "summary": "auto"},
            "output_config": {"effort": "low"},
        });
        adapt(fields.as_object_mut().unwrap(), &model);
        assert_eq!(fields, expected);

        let mut odd = json!({"reasoning_effort": null, "reasoning": "high", "output_config": {}});
        let before = odd.clone();
        adapt(odd.as_object_mut().unwrap(), &model);
        assert_eq!(odd, before);
    }
}
