use crate::{
    DesktopEvent,
    backend::{Phase, STATE},
    model::{STATUS, Status},
};
use std::time::{Duration, Instant};
use tao::{event_loop::EventLoopProxy, window::Window};
use wry::{WebView, WebViewExtWindows};

pub struct Verification {
    pub external_title: String,
    events: EventLoopProxy<DesktopEvent>,
    step: usize,
    pending: bool,
    callback_check: Option<tokio::sync::oneshot::Receiver<Result<(), String>>>,
    started: Instant,
    next_probe: Instant,
}

impl Verification {
    pub fn new(events: EventLoopProxy<DesktopEvent>) -> Self {
        Self {
            external_title: String::new(),
            events,
            step: 0,
            pending: false,
            callback_check: None,
            started: Instant::now(),
            next_probe: Instant::now(),
        }
    }

    pub fn response(&mut self, value: String) {
        self.pending = false;
        if value == "true" {
            self.step += 1;
        }
    }

    pub fn poll(
        &mut self,
        host: &WebView,
        external: &WebView,
        window: &Window,
        runtime: &tokio::runtime::Runtime,
    ) -> Result<bool, String> {
        if self.started.elapsed() > Duration::from_secs(1250) {
            return Err(format!("timed out at step {}", self.step));
        }
        if self.pending || self.next_probe > Instant::now() {
            return Ok(false);
        }
        let bounds_probe;
        let action = match self.step {
            0 => {
                "const input = document.querySelector('#url'); if (!input) return false; input.value = 'https://example.com/'; document.querySelector('#open').click(); return true;"
            }
            1 => {
                if self.external_title != "Example Domain" {
                    return Ok(false);
                }
                if external.url().map_err(|e| e.to_string())? != "https://example.com/" {
                    return Err("The browser opened a different URL".into());
                }
                println!("Verified: direct navigation in WebView2");
                self.step = 2;
                return Ok(false);
            }
            2 => {
                if let Status::Failed { message } = &*STATUS.lock().unwrap() {
                    return Err(message.clone());
                }
                "const pane = document.querySelector('#agent-panel')?.contentDocument; const input = pane?.querySelector('#goal'); if (!input || input.disabled) return false; input.value = 'https://example.com/?source=agent'; pane.querySelector('#run').click(); return true;"
            }
            3 => {
                let state = STATE.lock().unwrap();
                if let Phase::Failed { message } = &state.phase {
                    return Err(message.clone());
                }
                if state.url.as_deref() != Some("https://example.com/?source=agent") {
                    return Ok(false);
                }
                if external.url().map_err(|error| error.to_string())?
                    != "https://example.com/?source=agent"
                {
                    return Err("The agent opened a different URL".into());
                }
                println!("Verified: local Rig agent navigation in WebView2");
                window.set_inner_size(tao::dpi::LogicalSize::new(850, 580));
                self.step = 4;
                return Ok(false);
            }
            4 => {
                let mut visible = Default::default();
                unsafe { external.controller().IsVisible(&mut visible) }
                    .map_err(|error| error.to_string())?;
                if !visible.as_bool() {
                    return Ok(false);
                }
                let bounds = external.bounds().map_err(|error| error.to_string())?;
                let position = bounds.position.to_logical::<f64>(window.scale_factor());
                let size = bounds.size.to_logical::<f64>(window.scale_factor());
                let actual = serde_json::json!([position.x, position.y, size.width, size.height]);
                bounds_probe = format!(
                    "const el = document.querySelector('[data-native-webview=browser]'); if (!el || innerWidth > 880) return false; const b = el.getBoundingClientRect(); const expected = [b.left + el.clientLeft, b.top + el.clientTop, el.clientWidth, el.clientHeight]; return {actual}.every((n, index) => Math.abs(n - expected[index]) < 2);"
                );
                &bounds_probe
            }
            5 => {
                use crate::components::native_webview::callbacks::{
                    CallbackError, current_url, evaluate_script,
                };
                println!("Verified: native WebView2 followed the resized Laravel viewport");
                let (reply, receiver) = tokio::sync::oneshot::channel();
                runtime.spawn(async move {
                    let result = async {
                        let token = crate::backend::TOKEN
                            .get()
                            .expect("verification form token");
                        let client = reqwest::Client::new();
                        let response = client
                            .post(format!("{}/api/browser/inspect", crate::ORIGIN))
                            .timeout(Duration::from_secs(12))
                            .form(&[("token", token.as_str()), ("value", "unused")])
                            .send()
                            .await
                            .and_then(|response| response.error_for_status())
                            .map_err(|error| error.to_string())?;
                        let page: serde_json::Value =
                            response.json().await.map_err(|error| error.to_string())?;
                        let expected = "https://example.com/?source=agent";
                        if page["title"] != "Example Domain" || page["url"] != expected {
                            return Err("Laravel inspection did not return the loaded page".into());
                        }
                        let url = current_url().await.map_err(|error| error.to_string())?;
                        if url != expected {
                            return Err("The native URL callback returned a different page".into());
                        }
                        match evaluate_script("throw new Error('callback verification')").await {
                            Err(CallbackError::JavaScript(message))
                                if message.contains("callback verification") =>
                            {
                                Ok(())
                            }
                            Err(error) => Err(format!("Unexpected callback error: {error}")),
                            Ok(_) => Err("JavaScript exception was reported as success".into()),
                        }
                    }
                    .await;
                    let _ = reply.send(result);
                });
                self.callback_check = Some(receiver);
                self.step = 6;
                return Ok(false);
            }
            6 => {
                use tokio::sync::oneshot::error::TryRecvError;
                match self.callback_check.as_mut().unwrap().try_recv() {
                    Err(TryRecvError::Empty) => return Ok(false),
                    Err(TryRecvError::Closed) => {
                        return Err("The callback verification stopped".into());
                    }
                    Ok(result) => result?,
                }
                println!(
                    "Verified: Laravel inspection, native URL callback, and JavaScript exception handling"
                );
                return Ok(true);
            }
            _ => unreachable!(),
        };
        self.next_probe = Instant::now() + Duration::from_millis(180);
        let events = self.events.clone();
        host.evaluate_script_with_callback(&format!("(() => {{ {action} }})()"), move |value| {
            let _ = events.send_event(DesktopEvent::Probe(value));
        })
        .map_err(|error| error.to_string())?;
        self.pending = true;
        Ok(false)
    }
}
