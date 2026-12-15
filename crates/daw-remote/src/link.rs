//! Talking to daw with the browser's `fetch`, polling as the HTML page does.

use crate::State;
use crate::protocol::POLL;
use rune::AppHandle;
use wasm_bindgen::JsCast;
use wasm_bindgen_futures::{JsFuture, spawn_local};

async fn fetch(cmds: &str) -> Option<String> {
    let window = web_sys::window()?;
    let init = web_sys::RequestInit::new();
    init.set_cache(web_sys::RequestCache::NoStore);
    let url = format!("/_/{}", String::from(js_sys::encode_uri(cmds)));
    let resp: web_sys::Response = JsFuture::from(window.fetch_with_str_and_init(&url, &init)).await.ok()?.dyn_into().ok()?;
    if !resp.ok() {
        return None;
    }
    JsFuture::from(resp.text().ok()?).await.ok()?.as_string()
}

async fn sleep(ms: i32) {
    let wait = js_sys::Promise::new(&mut |done, _| {
        if let Some(w) = web_sys::window() {
            let _ = w.set_timeout_with_callback_and_timeout_and_arguments_0(&done, ms);
        }
    });
    let _ = JsFuture::from(wait).await;
}

fn hidden() -> bool {
    web_sys::window().and_then(|w| w.document()).is_some_and(|d| d.hidden())
}

/// Send `cmd`, asking for what's polled after it so its effect shows at once.
pub fn send(handle: &AppHandle<State>, cmd: String) {
    let handle = handle.clone();
    spawn_local(async move {
        let answer = fetch(&format!("{cmd};{POLL}")).await;
        handle.update_if(move |s, _| s.take(answer.as_deref()));
    });
}

/// Ask daw how things are ten times a second, once a second while the page is hidden.
pub fn poll(handle: AppHandle<State>) {
    spawn_local(async move {
        loop {
            let answer = fetch(POLL).await;
            handle.update_if(move |s, _| s.take(answer.as_deref()));
            sleep(if hidden() { 1000 } else { 100 }).await;
        }
    });
}
