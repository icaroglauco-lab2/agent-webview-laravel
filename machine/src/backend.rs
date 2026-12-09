use serde::Serialize;
use std::sync::{Mutex, OnceLock};

pub static TOKEN: OnceLock<String> = OnceLock::new();
pub static STATE: Mutex<BrowserState> = Mutex::new(BrowserState {
    revision: 0,
    phase: Phase::Idle,
    url: None,
});

#[derive(Clone, Serialize)]
pub struct BrowserState {
    pub revision: u64,
    pub phase: Phase,
    pub url: Option<String>,
}

#[derive(Clone, Serialize)]
#[serde(tag = "phase", rename_all = "snake_case")]
pub enum Phase {
    Idle,
    Thinking,
    Loading,
    Opened,
    Failed { message: String },
}

impl BrowserState {
    pub fn busy(&self) -> bool {
        matches!(self.phase, Phase::Thinking | Phase::Loading)
    }
}
