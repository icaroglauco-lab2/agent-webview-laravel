mod agent;
mod backend;
mod bootstrap;
mod components;
mod model;
mod routes;
mod verify;

use components::native_webview::NativeWebView;
use std::{
    error::Error,
    sync::OnceLock,
    time::{Duration, Instant},
};
use tao::{
    dpi::{LogicalSize, PhysicalPosition, PhysicalSize},
    event::{Event, WindowEvent},
    event_loop::{ControlFlow, EventLoopBuilder, EventLoopProxy},
    window::WindowBuilder,
};
use wry::{NewWindowResponse, PageLoadEvent, Rect, WebContext, WebViewBuilder};

const ORIGIN: &str = "http://127.0.0.1:18771";
pub static DESKTOP: OnceLock<EventLoopProxy<DesktopEvent>> = OnceLock::new();

pub enum DesktopEvent {
    Browse(
        String,
        Option<tokio::sync::oneshot::Sender<Result<(), String>>>,
    ),
    ClearBrowser,
    ExternalTitle(String),
    Probe(String),
    HostLoaded,
    BrowserBounds(u64, Rect),
    BrowserCallback(components::native_webview::callbacks::BrowserCallback),
}

pub fn external_url(value: &str) -> Option<url::Url> {
    let url = url::Url::parse(value.trim()).ok()?;
    if !matches!(url.scheme(), "http" | "https")
        || !url.username().is_empty()
        || url.password().is_some()
        || matches!(url.port(), Some(18081 | 18771))
    {
        return None;
    }
    Some(url)
}

fn main() -> std::process::ExitCode {
    if std::env::args().nth(1).as_deref() == Some("route:list") {
        return bootstrap::configure().run();
    }
    match run_desktop() {
        Ok(()) => std::process::ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("Agent WebView: {error}");
            std::process::ExitCode::FAILURE
        }
    }
}

fn run_desktop() -> Result<(), Box<dyn Error>> {
    let verify = std::env::args().any(|arg| arg == "--verify");
    let event_loop = EventLoopBuilder::<DesktopEvent>::with_user_event().build();
    let events = event_loop.create_proxy();
    assert!(DESKTOP.set(events.clone()).is_ok());
    let window = WindowBuilder::new()
        .with_title("Agent WebView")
        .with_inner_size(LogicalSize::new(1120, 740))
        .with_min_inner_size(LogicalSize::new(740, 520))
        .with_visible(false)
        .build(&event_loop)?;
    let runtime = tokio::runtime::Runtime::new()?;
    bootstrap::serve(&runtime)?;

    let mut model = Some(model::ManagedModel::start());

    let home = format!("{ORIGIN}/");
    let host_events = events.clone();
    let mut host_context =
        WebContext::new(Some(std::env::current_dir()?.join(".runtime/webview/host")));
    let host = WebViewBuilder::new_with_web_context(&mut host_context)
        .with_url(&home)
        .with_on_page_load_handler(move |event, url| {
            if matches!(event, PageLoadEvent::Finished) && url == format!("{ORIGIN}/") {
                let _ = host_events.send_event(DesktopEvent::HostLoaded);
            }
        })
        .with_hotkeys_zoom(false)
        .with_navigation_handler(|url| url.starts_with(&format!("{ORIGIN}/")))
        .with_new_window_req_handler(|_, _| NewWindowResponse::Deny)
        .build_as_child(&window)?;
    let mut browser = NativeWebView::new(&window, events.clone())?;
    let resize_host = |host: &wry::WebView, size: PhysicalSize<u32>| {
        let _ = host.set_bounds(Rect {
            position: PhysicalPosition::new(0, 0).into(),
            size: size.into(),
        });
    };
    resize_host(&host, window.inner_size());
    window.set_visible(true);
    let mut check = verify.then(|| verify::Verification::new(events.clone()));
    let mut exit_code = None;
    event_loop.run(move |event, _, flow| {
        let _keep_server_running = &runtime;
        if let Some(code) = exit_code {
            *flow = ControlFlow::ExitWithCode(code);
            return;
        }
        *flow = if check.is_some() {
            ControlFlow::WaitUntil(Instant::now() + Duration::from_millis(120))
        } else {
            ControlFlow::Wait
        };
        match event {
            Event::WindowEvent {
                event: WindowEvent::CloseRequested,
                ..
            } => {
                model.take();
                *flow = ControlFlow::Exit;
                return;
            }
            Event::WindowEvent {
                event: WindowEvent::Resized(size),
                ..
            } => {
                resize_host(&host, size);
                browser.measure(&host);
            }
            Event::UserEvent(DesktopEvent::HostLoaded) => {
                browser.measure(&host);
            }
            Event::UserEvent(DesktopEvent::BrowserBounds(revision, bounds)) => {
                browser.apply_bounds(revision, bounds);
            }
            Event::UserEvent(DesktopEvent::Browse(url, reply)) => {
                if let Err(error) = browser.open(&url, reply) {
                    eprintln!("Could not start browser navigation: {error}");
                    let _ = host.load_url(&home);
                }
            }
            Event::UserEvent(DesktopEvent::ClearBrowser) => browser.hide(),
            Event::UserEvent(DesktopEvent::BrowserCallback(callback)) => {
                browser.serve_callback(callback)
            }
            Event::UserEvent(DesktopEvent::ExternalTitle(title)) => {
                if let Some(check) = &mut check {
                    check.external_title = title;
                }
            }
            Event::UserEvent(DesktopEvent::Probe(value)) => {
                if let Some(check) = &mut check {
                    check.response(value);
                }
            }
            _ => {}
        }
        if let Some(check) = &mut check {
            match check.poll(&host, browser.view(), &window, &runtime) {
                Ok(false) => {}
                Ok(true) => {
                    model.take();
                    exit_code = Some(0);
                    *flow = ControlFlow::Exit;
                }
                Err(error) => {
                    eprintln!("Verification failed: {error}");
                    model.take();
                    exit_code = Some(1);
                    *flow = ControlFlow::ExitWithCode(1);
                }
            }
        }
    });
}
