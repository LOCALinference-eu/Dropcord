//! Výsledek příkazu: text pro člověka a zároveň údaje pro programy a agenty.

use std::io::Write;

use serde::Serialize;
use serde_json::{Map, Value};

#[derive(Default)]
pub struct Report {
    lines: Vec<String>,
    data: Map<String, Value>,
}

impl Report {
    /// Řádek pro člověka.
    pub fn line(&mut self, line: impl Into<String>) {
        self.lines.push(line.into());
    }

    pub fn lines(&mut self, lines: impl IntoIterator<Item = String>) {
        self.lines.extend(lines);
    }

    /// Údaj pro program.
    pub fn set(&mut self, key: &str, value: impl Serialize) {
        let value = serde_json::to_value(value).expect("údaje mají jen textové klíče");
        self.data.insert(key.to_owned(), value);
    }

    /// Upozornění, že příkaz sice uspěl, ale něco ještě chybí.
    pub fn warn(&mut self, warning: impl Into<String>) {
        let warning = warning.into();
        self.lines.push(format!("warning: {warning}"));
        let warnings = self.data.entry("warnings").or_insert_with(|| Value::Array(Vec::new()));
        warnings.as_array_mut().expect("seznam").push(warning.into());
    }

    pub fn print(self, json: bool) {
        let text = match json {
            true => format!("{:#}", Value::Object(self.data)),
            false => self.lines.join("\n"),
        };
        // Příkaz jako `head` může výstup zavřít dřív, to není chyba.
        let _ = writeln!(std::io::stdout(), "{text}");
    }
}
