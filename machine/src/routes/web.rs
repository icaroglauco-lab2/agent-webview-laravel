use crate::{
    backend::{Phase, STATE, TOKEN},
    model::{MODEL_NAME, STATUS, Status},
};
use laravel::{prelude::*, view::View};

pub fn routes(route: &mut Router) {
    route.get("/", console);
    route.get("/agent-panel", agent_panel);
}

async fn console() -> View {
    let state = STATE.lock().unwrap().clone();
    let busy = state.busy();
    let status_error = matches!(state.phase, Phase::Failed { .. });
    let status = match state.phase {
        Phase::Idle => String::new(),
        Phase::Thinking => "Waiting for the agent…".into(),
        Phase::Loading => "Opening the website…".into(),
        Phase::Opened => "Website opened.".into(),
        Phase::Failed { message } => message,
    };
    view(
        "agent-webview::console",
        data! {
            refresh => busy,
            busy,
            status,
            status_error,
            token => TOKEN.get().expect("desktop form token"),
            external => state.url.is_some(),
            url => state.url.unwrap_or_default(),
        },
    )
}

async fn agent_panel() -> View {
    let busy = STATE.lock().unwrap().busy();
    let model = STATUS.lock().unwrap().clone();
    let ready = matches!(model, Status::Ready);
    let model_busy = !ready && !matches!(model, Status::Failed { .. });
    let (model_message, percent) = match model {
        Status::Checking => ("Checking the local model…".to_owned(), None),
        Status::Downloading { received, total } => (
            format!(
                "Downloading {MODEL_NAME} · {} of {} MiB",
                received / 1_048_576,
                total / 1_048_576
            ),
            Some(received * 100 / total),
        ),
        Status::Starting => ("Starting the local model…".into(), None),
        Status::Ready => (format!("{MODEL_NAME} ready"), None),
        Status::Failed { message } => (message, None),
    };
    view(
        "agent-webview::components.agent-panel",
        data! {
            model_busy,
            model_message,
            percent,
            ready,
            busy,
            token => TOKEN.get().expect("desktop form token"),
        },
    )
}
