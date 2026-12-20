//! i18next's log and warning lines, written when debug is on.

use std::collections::HashSet;
use std::sync::{Arc, Mutex};

/// Receives log lines: `(level, message)` with level "log", "warn" or "error".
pub type LogFn = Arc<dyn Fn(&str, &str) + Send + Sync>;

#[derive(Clone)]
pub(crate) struct Logger {
    pub debug: bool,
    prefix: String,
    output: Option<LogFn>,
    seen: Arc<Mutex<HashSet<String>>>,
}

impl Logger {
    pub fn new(output: Option<LogFn>, debug: bool) -> Self {
        Logger { debug, prefix: "i18next:".into(), output, seen: Arc::new(Mutex::new(HashSet::new())) }
    }

    pub fn create(&self, name: &str) -> Logger {
        Logger { prefix: format!("{}:{}:", self.prefix, name), ..self.clone() }
    }

    pub fn log(&self, msg: &str) {
        self.forward("log", msg, true);
    }

    pub fn warn(&self, msg: &str) {
        self.forward("warn", msg, true);
    }

    pub fn error(&self, msg: &str) {
        self.forward("error", msg, false);
    }

    /// Writes a warning once per key (at most 1000 keys).
    pub fn warn_once(&self, key: &str, msg: &str) {
        if !self.debug {
            return;
        }
        {
            let mut seen = self.seen.lock().unwrap();
            if seen.contains(key) || seen.len() >= 1000 {
                return;
            }
            seen.insert(key.to_string());
        }
        self.warn(msg);
    }

    fn forward(&self, level: &str, msg: &str, debug_only: bool) {
        if debug_only && !self.debug {
            return;
        }
        let clean: String = msg.chars().map(|c| if c.is_control() { ' ' } else { c }).collect();
        let line = format!("{} {}", self.prefix, clean);
        match &self.output {
            Some(f) => f(level, &line),
            None => eprintln!("{line}"),
        }
    }
}
