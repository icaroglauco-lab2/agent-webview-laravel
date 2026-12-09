use serde_json::{Value, json};
use tao::{
    dpi::{LogicalPosition, LogicalSize},
    event_loop::EventLoopProxy,
};
use webview2_com::{
    CallDevToolsProtocolMethodCompletedHandler, Microsoft::Web::WebView2::Win32::ICoreWebView2,
};
use windows_core::HSTRING;
use wry::{Rect, WebView, WebViewExtWindows};

use crate::DesktopEvent;

pub fn measure(host: &WebView, revision: u64, events: EventLoopProxy<DesktopEvent>) {
    let core = host.webview();
    let document = core.clone();
    let selector = "[data-native-webview=browser]";
    call(
        &core,
        "DOM.getDocument",
        json!({"depth":0}),
        move |response| {
            let Some(root) = response["root"]["nodeId"].as_u64() else {
                return;
            };
            let model = document.clone();
            call(
                &document,
                "DOM.querySelector",
                json!({"nodeId":root, "selector":selector}),
                move |response| {
                    let Some(id) = response["nodeId"].as_u64().filter(|id| *id > 0) else {
                        return;
                    };
                    call(
                        &model,
                        "DOM.getBoxModel",
                        json!({"nodeId":id}),
                        move |response| {
                            let Some(quad) = response["model"]["padding"].as_array() else {
                                return;
                            };
                            let values: Option<Vec<_>> = quad.iter().map(Value::as_f64).collect();
                            if let Some([left, top, right, _, _, bottom, _, _]) = values.as_deref()
                            {
                                let (width, height) = (right - left, bottom - top);
                                if *left >= 0.0 && *top >= 0.0 && width > 0.0 && height > 0.0 {
                                    let bounds = Rect {
                                        position: LogicalPosition::new(*left, *top).into(),
                                        size: LogicalSize::new(width, height).into(),
                                    };
                                    let _ = events
                                        .send_event(DesktopEvent::BrowserBounds(revision, bounds));
                                }
                            }
                        },
                    );
                },
            );
        },
    );
}

fn call(core: &ICoreWebView2, method: &str, parameters: Value, done: impl FnOnce(Value) + 'static) {
    let handler =
        CallDevToolsProtocolMethodCompletedHandler::create(Box::new(move |status, json| {
            status?;
            if let Ok(value) = serde_json::from_str(&json) {
                done(value);
            }
            Ok(())
        }));
    // The controller and its callbacks are used exclusively on the WebView2 UI thread.
    let result = unsafe {
        core.CallDevToolsProtocolMethod(
            &HSTRING::from(method),
            &HSTRING::from(parameters.to_string()),
            &handler,
        )
    };
    if let Err(error) = result {
        eprintln!("Measuring the Laravel browser component: {error}");
    }
}
