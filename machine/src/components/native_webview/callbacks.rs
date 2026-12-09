use std::{cell::RefCell, fmt, rc::Rc, time::Duration};

use serde_json::Value;
use tokio::sync::oneshot;
use webview2_com::{
    ExecuteScriptWithResultCompletedHandler,
    Microsoft::Web::WebView2::Win32::{ICoreWebView2_21, ICoreWebView2ExecuteScriptResult},
    take_pwstr,
};
use windows_core::{HSTRING, Interface, PWSTR};
use wry::{WebView, WebViewExtWindows};

use crate::{DESKTOP, DesktopEvent};

type Reply<T> = oneshot::Sender<Result<T, CallbackError>>;

pub enum BrowserCallback {
    Evaluate { script: String, reply: Reply<Value> },
    Location { reply: Reply<String> },
}

#[derive(Debug)]
pub enum CallbackError {
    Inactive,
    Unavailable,
    Timeout,
    JavaScript(String),
    Engine(String),
}

impl fmt::Display for CallbackError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Inactive => write!(formatter, "Open a website before calling the browser."),
            Self::Unavailable => write!(formatter, "The browser is unavailable."),
            Self::Timeout => write!(formatter, "The browser callback timed out."),
            Self::JavaScript(message) | Self::Engine(message) => formatter.write_str(message),
        }
    }
}

impl std::error::Error for CallbackError {}

/// Runs trusted application code in the inner WebView and returns its JSON result.
pub async fn evaluate_script(script: impl Into<String>) -> Result<Value, CallbackError> {
    let script = script.into();
    request(|reply| BrowserCallback::Evaluate { script, reply }).await
}

/// Reads the actual WebView location, including redirects and page navigation.
pub async fn current_url() -> Result<String, CallbackError> {
    request(|reply| BrowserCallback::Location { reply }).await
}

async fn request<T>(
    callback: impl FnOnce(Reply<T>) -> BrowserCallback,
) -> Result<T, CallbackError> {
    let (reply, receiver) = oneshot::channel();
    DESKTOP
        .get()
        .ok_or(CallbackError::Unavailable)?
        .send_event(DesktopEvent::BrowserCallback(callback(reply)))
        .map_err(|_| CallbackError::Unavailable)?;
    tokio::time::timeout(Duration::from_secs(8), receiver)
        .await
        .map_err(|_| CallbackError::Timeout)?
        .map_err(|_| CallbackError::Unavailable)?
}

pub(super) fn serve(view: &WebView, active: bool, callback: BrowserCallback) {
    match callback {
        BrowserCallback::Evaluate { script, reply } => {
            if active {
                evaluate(view, script, reply);
            } else {
                let _ = reply.send(Err(CallbackError::Inactive));
            }
        }
        BrowserCallback::Location { reply } => {
            let result = if active {
                view.url()
                    .map_err(|err| CallbackError::Engine(err.to_string()))
            } else {
                Err(CallbackError::Inactive)
            };
            let _ = reply.send(result);
        }
    }
}

fn evaluate(view: &WebView, script: String, reply: Reply<Value>) {
    let core = match view.webview().cast::<ICoreWebView2_21>() {
        Ok(core) => core,
        Err(error) => {
            let _ = reply.send(Err(CallbackError::Engine(error.to_string())));
            return;
        }
    };
    let reply = Rc::new(RefCell::new(Some(reply)));
    let completion = reply.clone();
    let handler =
        ExecuteScriptWithResultCompletedHandler::create(Box::new(move |status, result| {
            let value = status
                .map_err(|error| CallbackError::Engine(error.to_string()))
                .and_then(|()| result.ok_or(CallbackError::Unavailable))
                .and_then(decode_result);
            if let Some(reply) = completion.borrow_mut().take() {
                let _ = reply.send(value);
            }
            Ok(())
        }));
    // WebView2 executes on its controller's UI thread and invokes the completion once.
    let emitted = unsafe { core.ExecuteScriptWithResult(&HSTRING::from(script), &handler) };
    if let Err(error) = emitted {
        if let Some(reply) = reply.borrow_mut().take() {
            let _ = reply.send(Err(CallbackError::Engine(error.to_string())));
        }
    }
}

fn decode_result(result: ICoreWebView2ExecuteScriptResult) -> Result<Value, CallbackError> {
    let mut succeeded = Default::default();
    // WebView2 allocates the returned strings. take_pwstr copies and frees them.
    unsafe {
        result
            .Succeeded(&mut succeeded)
            .map_err(|error| CallbackError::Engine(error.to_string()))?;
        if !succeeded.as_bool() {
            let mut message = PWSTR::null();
            if let Ok(exception) = result.Exception() {
                if exception.Message(&mut message).is_ok() && !message.is_null() {
                    return Err(CallbackError::JavaScript(take_pwstr(message)));
                }
            }
            return Err(CallbackError::JavaScript(
                "JavaScript execution failed.".into(),
            ));
        }
        let mut json = PWSTR::null();
        result
            .ResultAsJson(&mut json)
            .map_err(|error| CallbackError::Engine(error.to_string()))?;
        let json = take_pwstr(json);
        serde_json::from_str(&json).map_err(|error| CallbackError::Engine(error.to_string()))
    }
}
