pub mod callbacks;
mod layout;
mod navigation;

use tao::{event_loop::EventLoopProxy, window::Window};
use tokio::sync::oneshot;
use wry::{NewWindowResponse, Rect, WebContext, WebView, WebViewBuilder};

use crate::{DesktopEvent, external_url};

pub struct NativeWebView {
    view: WebView,
    navigation: navigation::WebsiteNavigation,
    events: EventLoopProxy<DesktopEvent>,
    revision: u64,
    viewport_ready: bool,
    active: bool,
}

impl NativeWebView {
    pub fn new(window: &Window, events: EventLoopProxy<DesktopEvent>) -> wry::Result<Self> {
        let title_events = events.clone();
        let mut context = WebContext::new(Some(
            std::env::current_dir()?.join(".runtime/webview/inner"),
        ));
        let view = WebViewBuilder::new_with_web_context(&mut context)
            .with_incognito(true)
            .with_visible(false)
            .with_navigation_handler(|url| url == "about:blank" || external_url(&url).is_some())
            .with_new_window_req_handler(|_, _| NewWindowResponse::Deny)
            .with_download_started_handler(|_, _| false)
            .with_document_title_changed_handler(move |title| {
                let _ = title_events.send_event(DesktopEvent::ExternalTitle(title));
            })
            .build_as_child(window)?;
        let navigation = navigation::WebsiteNavigation::default();
        navigation.attach(&view)?;
        Ok(Self {
            view,
            navigation,
            events,
            revision: 0,
            viewport_ready: false,
            active: false,
        })
    }

    pub fn measure(&mut self, host: &WebView) {
        self.revision += 1;
        layout::measure(host, self.revision, self.events.clone());
    }

    pub fn apply_bounds(&mut self, revision: u64, bounds: Rect) {
        if revision == self.revision {
            self.viewport_ready = self.view.set_bounds(bounds).is_ok();
            let _ = self.view.set_visible(self.active && self.viewport_ready);
        }
    }

    pub fn open(
        &mut self,
        url: &str,
        reply: Option<oneshot::Sender<Result<(), String>>>,
    ) -> wry::Result<()> {
        if let Err(error) = self.navigation.open(&self.view, url, reply) {
            self.hide();
            return Err(error);
        }
        self.active = true;
        let _ = self.view.set_visible(self.viewport_ready);
        Ok(())
    }

    pub fn hide(&mut self) {
        self.navigation.cancel();
        self.active = false;
        let _ = self.view.set_visible(false);
    }

    pub fn serve_callback(&self, callback: callbacks::BrowserCallback) {
        callbacks::serve(
            &self.view,
            self.active && !self.navigation.is_pending(),
            callback,
        );
    }

    pub(crate) fn view(&self) -> &WebView {
        &self.view
    }
}
