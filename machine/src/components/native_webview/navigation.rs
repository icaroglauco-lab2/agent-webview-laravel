use std::{cell::RefCell, rc::Rc};
use tokio::sync::oneshot;
use webview2_com::{NavigationCompletedEventHandler, NavigationStartingEventHandler};
use wry::{WebView, WebViewExtWindows};

type Reply = oneshot::Sender<Result<(), String>>;

struct Pending {
    navigation: Option<u64>,
    reply: Reply,
}

#[derive(Default)]
pub struct WebsiteNavigation(Rc<RefCell<Option<Pending>>>);

impl WebsiteNavigation {
    pub fn attach(&self, view: &WebView) -> wry::Result<()> {
        let started = self.0.clone();
        let completed = self.0.clone();
        let core = view.webview();
        // The handlers are scoped to this WebView2 controller and run on its UI thread.
        unsafe {
            core.add_NavigationStarting(
                &NavigationStartingEventHandler::create(Box::new(move |_, args| {
                    if let (Some(args), Some(pending)) = (args, started.borrow_mut().as_mut()) {
                        if pending.navigation.is_none() {
                            let mut id = 0;
                            args.NavigationId(&mut id)?;
                            pending.navigation = Some(id);
                        }
                    }
                    Ok(())
                })),
                &mut 0,
            )?;
            core.add_NavigationCompleted(&NavigationCompletedEventHandler::create(Box::new(move |_, args| {
                if let Some(args) = args {
                    let mut id = 0;
                    args.NavigationId(&mut id)?;
                    let mut current = completed.borrow_mut();
                    if current.as_ref().and_then(|pending| pending.navigation) == Some(id) {
                        let pending = current.take().unwrap();
                        let mut success = Default::default();
                        let result = args.IsSuccess(&mut success).map_err(|error| error.to_string()).and_then(|()| {
                            if success.as_bool() { Ok(()) } else { Err("The internal browser could not load the requested website.".into()) }
                        });
                        let _ = pending.reply.send(result);
                    }
                }
                Ok(())
            })), &mut 0)?;
        }
        Ok(())
    }

    pub fn open(&self, view: &WebView, url: &str, reply: Option<Reply>) -> wry::Result<()> {
        self.cancel();
        *self.0.borrow_mut() = reply.map(|reply| Pending {
            navigation: None,
            reply,
        });
        match view.load_url(url) {
            Ok(()) => Ok(()),
            Err(error) => {
                if let Some(pending) = self.0.borrow_mut().take() {
                    let _ = pending.reply.send(Err(error.to_string()));
                }
                Err(error)
            }
        }
    }

    pub fn is_pending(&self) -> bool {
        self.0.borrow().is_some()
    }

    pub fn cancel(&self) {
        if let Some(pending) = self.0.borrow_mut().take() {
            let _ = pending
                .reply
                .send(Err("Website navigation was canceled.".into()));
        }
    }
}
