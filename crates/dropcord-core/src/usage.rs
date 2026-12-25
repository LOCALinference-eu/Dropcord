//! Čtení spotřeby tokenů z odpovědí enginu.

use serde_json::Value;

use crate::{disclosure::Disclosure, limits::Spent};

/// Větší událost se propustí bez čtení, aby vadný engine nezaplnil paměť.
const MAX_EVENT: usize = 16 << 20;

impl Spent {
    /// Vezme spotřebu z odpovědi nebo události. Formáty OpenAI, Responses i Anthropic ji
    /// mají jinde a Anthropic ji posílá po částech.
    pub(crate) fn read(&mut self, value: &Value) -> bool {
        let usage = [&value["usage"], &value["response"]["usage"], &value["message"]["usage"]]
            .into_iter()
            .find(|usage| usage.is_object());
        let Some(usage) = usage else { return false };
        let number = |names: [&str; 2]| names.iter().find_map(|name| usage[*name].as_u64());
        // Anthropic počítá tokeny z vyrovnávací paměti zvlášť, OpenAI je má už v součtu.
        let cached = ["cache_read_input_tokens", "cache_creation_input_tokens"]
            .iter()
            .filter_map(|name| usage[*name].as_u64())
            .fold(0, u64::saturating_add);
        let input =
            number(["prompt_tokens", "input_tokens"]).map(|tokens| tokens.saturating_add(cached));
        self.input = input.max(self.input);
        self.output = number(["completion_tokens", "output_tokens"]).max(self.output);
        true
    }
}

/// Prochází stream událostí (SSE), počítá spotřebu a propouští ho po celých událostech.
pub(crate) struct EventStream {
    buffer: Vec<u8>,
    hide_usage: bool,
    disclosure: Disclosure,
}

impl EventStream {
    pub(crate) fn new(hide_usage: bool, disclosure: Disclosure) -> Self {
        Self { buffer: Vec::new(), hide_usage, disclosure }
    }

    /// Přidá data od enginu a vrátí ta, která se mají hned poslat klientovi.
    pub(crate) fn push(&mut self, data: &[u8], spent: &mut Spent) -> Vec<u8> {
        // Konec události může být rozdělený mezi dva kusy dat.
        let mut searched = self.buffer.len().saturating_sub(3);
        self.buffer.extend_from_slice(data);
        let mut output = Vec::new();
        let mut start = 0;
        while let Some(length) = event_end(&self.buffer[searched..]) {
            let end = searched + length;
            output.extend(self.shown(&self.buffer[start..end], spent));
            start = end;
            searched = end;
        }
        self.buffer.drain(..start);
        if self.buffer.len() > MAX_EVENT {
            output.append(&mut self.buffer);
        }
        output
    }

    /// Vrátí neukončený zbytek po konci odpovědi.
    pub(crate) fn finish(&mut self, spent: &mut Spent) -> Vec<u8> {
        let rest = std::mem::take(&mut self.buffer);
        self.shown(&rest, spent)
    }

    /// Událost, jak ji dostane klient. Prázdná se vynechá.
    fn shown(&self, event: &[u8], spent: &mut Spent) -> Vec<u8> {
        let data: Vec<&[u8]> = event
            .split(|byte| *byte == b'\n')
            .filter_map(|line| line.strip_prefix(b"data:"))
            .collect();
        let Ok(mut value) = serde_json::from_slice::<Value>(&data.join(&b'\n')) else {
            return event.to_vec();
        };
        let has_usage = spent.read(&value);
        // llama.cpp, Ollama i vLLM posílají zhruba jeden token na událost.
        spent.output_estimate += 1;
        let only_usage = has_usage && value["choices"].as_array().is_some_and(Vec::is_empty);
        if self.hide_usage && only_usage {
            return Vec::new();
        }
        let error = self.disclosure.hide_error(event, &mut value);
        self.disclosure.rename(error.unwrap_or_else(|| event.to_vec()))
    }
}

fn event_end(data: &[u8]) -> Option<usize> {
    (0..data.len()).find_map(|at| {
        [&b"\n\n"[..], b"\r\n\r\n"]
            .iter()
            .find(|end| data[at..].starts_with(end))
            .map(|end| at + end.len())
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn stream(hide_usage: bool) -> EventStream {
        let model = ("/home/petr/maly.gguf".to_owned(), serde_json::json!({}));
        EventStream::new(hide_usage, Disclosure::new(&model))
    }

    const CHAT: &str = "data: {\"choices\":[{\"delta\":{\"content\":\"a\"}}],\"usage\":null}\n\n\
        data: {\"choices\":[{\"delta\":{\"content\":\"b\"}}]}\n\n\
        data: {\"choices\":[],\"usage\":{\"prompt_tokens\":7,\"completion_tokens\":2}}\n\n\
        data: [DONE]\n\n";

    fn run(text: &str, step: usize, hide_usage: bool) -> (String, Spent) {
        let (mut stream, mut spent) = (stream(hide_usage), Spent::default());
        let mut output = Vec::new();
        for chunk in text.as_bytes().chunks(step) {
            output.extend(stream.push(chunk, &mut spent));
        }
        output.extend(stream.finish(&mut spent));
        (String::from_utf8(output).unwrap(), spent)
    }

    #[test]
    fn usage_is_read_and_hidden_however_the_data_is_split() {
        for ending in ["\n", "\r\n"] {
            let text = CHAT.replace('\n', ending);
            for step in 1..=text.len() {
                let (output, spent) = run(&text, step, true);
                assert_eq!((spent.input, spent.output), (Some(7), Some(2)), "po {step}");
                assert!(!output.contains("prompt_tokens"), "po {step}");
                assert!(output.contains("\"b\"") && output.contains("[DONE]"), "po {step}");
                assert_eq!(run(&text, step, false).0, text, "po {step}");
            }
        }
    }

    #[test]
    fn complete_events_are_not_held_back() {
        let (mut stream, mut spent) = (stream(true), Spent::default());
        let event = b"data: {\"choices\":[{}]}\n\n";
        assert_eq!(stream.push(event, &mut spent), event);
        assert_eq!(spent.output_estimate, 1);
    }

    #[test]
    fn other_formats_are_understood() {
        let responses = "event: response.completed\ndata: {\"response\":{\"usage\":\
            {\"input_tokens\":3,\"output_tokens\":4}}}\n\n";
        let (_, spent) = run(responses, 10, false);
        assert_eq!((spent.input, spent.output), (Some(3), Some(4)));

        let messages = "data: {\"message\":{\"usage\":{\"input_tokens\":5,\"output_tokens\":1}}}\n\n\
            data: {\"usage\":{\"output_tokens\":9}}\n\n";
        let (_, spent) = run(messages, 10, false);
        assert_eq!((spent.input, spent.output), (Some(5), Some(9)));

        let cached = "data: {\"usage\":{\"input_tokens\":1,\"cache_read_input_tokens\":280,\
            \"cache_creation_input_tokens\":9,\"output_tokens\":4}}\n\n";
        assert_eq!(run(cached, 10, false).1.input, Some(290));
    }

    #[test]
    fn details_of_the_engine_are_hidden_in_streams() {
        let text = "data: {\"model\":\"/home/petr/maly.gguf\",\"choices\":[{}],\"error\":null}\n\n\
            event: error\ndata: {\"type\":\"error\",\"error\":{\"message\":\"/home/petr/x: OOM\"}}\n\n\
            data: {\"type\":\"error\",\"message\":\"/home/petr/x\"}\n\n\
            data: {\"response\":{\"error\":{\"message\":\"context window /home/petr\"}}}\n\n";
        for step in [1, 7, text.len()] {
            let (output, _) = run(text, step, false);
            assert!(!output.contains("petr"), "{output}");
            assert!(
                output
                    .starts_with("data: {\"model\":\"maly.gguf\",\"choices\":[{}],\"error\":null}")
            );
            assert!(
                output.contains("\n\nevent: error\ndata: {\"type\":\"error\",\"error\":{"),
                "{output}"
            );
            assert!(output.contains("context_length_exceeded"), "{output}");
            assert_eq!(output.matches("\n\n").count(), 4, "{output}");
        }
    }

    #[test]
    fn unfinished_or_foreign_text_passes_through() {
        assert_eq!(run(": ping\n\nnedokončeno", 4, true).0, ": ping\n\nnedokončeno");
    }
}
