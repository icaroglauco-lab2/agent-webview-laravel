use crate::{
    DESKTOP, DesktopEvent,
    backend::{Phase, STATE, TOKEN},
    model::{STATUS, Status},
};
use laravel::prelude::*;

pub fn routes(route: &mut Router) {
    route.get("/state", state);
    route.get("/model", model);
    route.post("/browser/open", browse);
    route.post("/browser/clear", clear);
    route.post("/browser/inspect", inspect_browser);
    route.post("/agent/run", agent);
}

async fn state() -> Json<crate::backend::BrowserState> {
    Json(STATE.lock().unwrap().clone())
}
async fn model() -> Json<Status> {
    Json(STATUS.lock().unwrap().clone())
}

#[laravel::input]
struct Action {
    token: String,
    value: Option<String>,
}

fn command(request: &Request) -> Result<Action, StatusCode> {
    let action = request
        .parse::<Action>()
        .map_err(|_| StatusCode::BAD_REQUEST)?;
    if TOKEN.get() != Some(&action.token) {
        return Err(StatusCode::FORBIDDEN);
    }
    Ok(action)
}

fn console() -> Redirect {
    Redirect::to("/").status(StatusCode::SEE_OTHER)
}

async fn browse(request: Request) -> Result<Redirect, StatusCode> {
    start(request, false)
}
async fn agent(request: Request) -> Result<Redirect, StatusCode> {
    start(request, true)
}

fn start(request: Request, use_agent: bool) -> Result<Redirect, StatusCode> {
    let action = command(&request)?;
    if use_agent && !matches!(*STATUS.lock().unwrap(), Status::Ready) {
        return Ok(console());
    }
    let mut state = STATE.lock().unwrap();
    if state.busy() {
        return Ok(console());
    }
    let Some(url) = action
        .value
        .as_deref()
        .filter(|url| url.len() <= 4096)
        .and_then(crate::external_url)
    else {
        state.phase = Phase::Failed {
            message: "Enter a valid HTTP or HTTPS URL.".into(),
        };
        return Ok(console());
    };
    state.revision += 1;
    state.phase = if use_agent {
        Phase::Thinking
    } else {
        Phase::Loading
    };
    tokio::spawn(navigate(state.revision, url.into(), use_agent));
    Ok(console())
}

async fn clear(request: Request) -> Result<Redirect, StatusCode> {
    command(&request)?;
    let mut state = STATE.lock().unwrap();
    if !state.busy() {
        desktop(DesktopEvent::ClearBrowser)?;
        state.url = None;
        state.phase = Phase::Idle;
    }
    Ok(console())
}

async fn inspect_browser(request: Request) -> Result<Json<serde_json::Value>, StatusCode> {
    use crate::components::native_webview::callbacks::{self, CallbackError};

    command(&request)?;
    let result =
        callbacks::evaluate_script("({ title: document.title, url: location.href })").await;
    match result {
        Ok(value) => Ok(Json(value)),
        Err(CallbackError::Inactive) => Err(StatusCode::CONFLICT),
        Err(CallbackError::Timeout) => Err(StatusCode::GATEWAY_TIMEOUT),
        Err(_) => Err(StatusCode::SERVICE_UNAVAILABLE),
    }
}

fn desktop(event: DesktopEvent) -> Result<(), StatusCode> {
    DESKTOP
        .get()
        .expect("desktop configured")
        .send_event(event)
        .map_err(|_| StatusCode::SERVICE_UNAVAILABLE)
}

async fn navigate(revision: u64, url: String, use_agent: bool) {
    if use_agent {
        if let Err(message) = crate::agent::approve(&url).await {
            let mut state = STATE.lock().unwrap();
            if state.revision == revision {
                state.phase = Phase::Failed { message };
            }
            return;
        }
    }
    STATE.lock().unwrap().phase = Phase::Loading;
    let (reply, result) = tokio::sync::oneshot::channel();
    let outcome = if desktop(DesktopEvent::Browse(url.clone(), Some(reply))).is_ok() {
        match tokio::time::timeout(std::time::Duration::from_secs(25), result).await {
            Ok(Ok(result)) => result,
            _ => Err("The browser did not finish loading the website.".into()),
        }
    } else {
        Err("The browser is unavailable.".into())
    };
    let mut state = STATE.lock().unwrap();
    if state.revision != revision {
        return;
    }
    match outcome {
        Ok(()) => {
            state.url = Some(url);
            state.phase = Phase::Opened;
        }
        Err(message) => {
            let _ = desktop(DesktopEvent::ClearBrowser);
            state.url = None;
            state.phase = Phase::Failed { message };
        }
    }
}
