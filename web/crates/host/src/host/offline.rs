use crate::dom::DomEventListener;
use crate::offline::{ADOPT_ACCEPTED, ADOPT_DECLINED, ADOPT_WAITING_MESSAGE};
use futures_channel::oneshot;
use futures_util::future::{Either, select};
use gloo_timers::future::TimeoutFuture;
use std::rc::Rc;
use wasm_bindgen::{JsCast, JsValue};
use wasm_bindgen_futures::JsFuture;
use web_sys::{
    MessageChannel, MessageEvent, MessagePort, RegistrationOptions, ServiceWorker,
    ServiceWorkerContainer, ServiceWorkerRegistration, ServiceWorkerState, Window,
};

fn browser_window() -> Result<Window, JsValue> {
    web_sys::window().ok_or_else(|| JsValue::from_str("window is unavailable"))
}

/// Registers the Rust-owned service worker for a root or slash-terminated deployment prefix.
/// The release build stages its generated worker at `{scope}service-worker.js`.
pub async fn register_offline(scope: &str) -> Result<ServiceWorkerRegistration, JsValue> {
    validate_scope(scope)?;
    let window = browser_window()?;
    let container = window.navigator().service_worker();
    let script_url = format!("{scope}service-worker.js");
    let options = RegistrationOptions::new();
    options.set_scope(scope);
    options.set_type("module");
    let registration =
        JsFuture::from(container.register_with_options(&script_url, &options)).await?;
    registration.dyn_into::<ServiceWorkerRegistration>()
}

/// Owns the listeners for a page's service worker registration.
pub struct OfflineWatch {
    registration: ServiceWorkerRegistration,
    container: ServiceWorkerContainer,
    _update_found: DomEventListener,
    _controller_change: DomEventListener,
}

impl OfflineWatch {
    pub fn new(
        registration: ServiceWorkerRegistration,
        on_change: impl Fn() + 'static,
    ) -> Result<Self, JsValue> {
        let container = browser_window()?.navigator().service_worker();
        let on_change = Rc::new(on_change);
        let mut track_worker = {
            let registration = registration.clone();
            let on_change = on_change.clone();
            let mut listener = None;
            move || {
                drop(listener.take());
                listener = registration
                    .installing()
                    .or_else(|| registration.waiting())
                    .and_then(|worker| {
                        let on_change = on_change.clone();
                        DomEventListener::listen(&worker, "statechange", false, move |_| {
                            on_change();
                        })
                    });
            }
        };
        track_worker();
        let notify = on_change.clone();
        let update_found =
            DomEventListener::listen(&registration, "updatefound", false, move |_| {
                track_worker();
                notify();
            })
            .ok_or_else(|| JsValue::from_str("could not watch for service worker updates"))?;
        let controller_change =
            DomEventListener::listen(&container, "controllerchange", false, move |_| on_change())
                .ok_or_else(|| JsValue::from_str("could not watch the service worker controller"))?;
        Ok(Self {
            registration,
            container,
            _update_found: update_found,
            _controller_change: controller_change,
        })
    }

    pub fn waiting_worker(&self) -> Option<ServiceWorker> {
        self.container.controller()?;
        self.registration
            .waiting()
            .filter(|worker| worker.state() == ServiceWorkerState::Installed)
    }
}

pub enum AdoptionOutcome {
    Reloading,
    OtherTabsOpen,
}

struct ReplyPort(MessagePort);

impl Drop for ReplyPort {
    fn drop(&mut self) {
        self.0.close();
    }
}

/// Request opt-in adoption and reload once the accepted worker controls this page.
pub async fn adopt_waiting(worker: ServiceWorker) -> Result<AdoptionOutcome, JsValue> {
    match select(
        std::pin::pin!(adopt_and_reload(worker)),
        TimeoutFuture::new(15_000),
    )
    .await
    {
        Either::Left((result, _)) => result,
        Either::Right(_) => Err(JsValue::from_str("service worker update timed out")),
    }
}

async fn adopt_and_reload(worker: ServiceWorker) -> Result<AdoptionOutcome, JsValue> {
    let window = browser_window()?;
    match request_adoption(&worker).await?.as_str() {
        ADOPT_DECLINED => return Ok(AdoptionOutcome::OtherTabsOpen),
        ADOPT_ACCEPTED => {}
        _ => return Err(JsValue::from_str("unexpected service worker update reply")),
    }
    // Acceptance precedes skipWaiting and clients.claim. Reloading earlier can load the old shell.
    let container = window.navigator().service_worker();
    if container.controller().as_ref() != Some(&worker) {
        let (send, receive) = oneshot::channel();
        let mut send = Some(send);
        let current = container.clone();
        let _listener =
            DomEventListener::listen(&container, "controllerchange", false, move |_| {
                if current.controller().as_ref() == Some(&worker)
                    && let Some(send) = send.take()
                {
                    let _ = send.send(());
                }
            })
            .ok_or_else(|| JsValue::from_str("could not watch for service worker activation"))?;
        receive
            .await
            .map_err(|_| JsValue::from_str("service worker activation listener closed"))?;
    }
    window.location().reload()?;
    Ok(AdoptionOutcome::Reloading)
}

async fn request_adoption(worker: &ServiceWorker) -> Result<String, JsValue> {
    let channel = MessageChannel::new()?;
    let reply = ReplyPort(channel.port1());
    let (send, receive) = oneshot::channel();
    let mut send = Some(send);
    let _listener = DomEventListener::listen(&reply.0, "message", false, move |event| {
        if let Some(send) = send.take() {
            let _ = send.send(
                event
                    .dyn_into::<MessageEvent>()
                    .ok()
                    .and_then(|event| event.data().as_string()),
            );
        }
    })
    .ok_or_else(|| JsValue::from_str("could not listen for a service worker update reply"))?;
    reply.0.start();
    let transfer = js_sys::Array::new();
    transfer.push(&channel.port2());
    worker.post_message_with_transferable(&JsValue::from_str(ADOPT_WAITING_MESSAGE), &transfer)?;
    receive
        .await
        .ok()
        .flatten()
        .ok_or_else(|| JsValue::from_str("missing service worker update reply"))
}

fn validate_scope(scope: &str) -> Result<(), JsValue> {
    if !scope.starts_with('/')
        || !scope.ends_with('/')
        || scope
            .chars()
            .any(|character| matches!(character, '?' | '#' | '\\'))
        || scope.split('/').any(|segment| segment == "..")
    {
        return Err(JsValue::from_str(
            "service worker scope must be a normalized same-origin slash-terminated path",
        ));
    }
    Ok(())
}
