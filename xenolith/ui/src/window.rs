//! Shared lifecycle for the browser and the tray WebView.
use crate::{
    markdown::esc,
    stone,
    views::{self, arr, e, s},
};
use serde_json::{Value as V, json};
use std::{
    cell::{Cell, RefCell},
    rc::Rc,
};
use wasm_bindgen::{JsCast, prelude::*};
use wasm_bindgen_futures::{JsFuture, spawn_local};
use web_sys::{Document, Element, Event, EventTarget, HtmlInputElement, HtmlTextAreaElement, KeyboardEvent, Request, RequestInit, Response};

pub fn win() -> web_sys::Window {
    web_sys::window().unwrap()
}
pub fn doc() -> Document {
    win().document().unwrap()
}
pub fn el(id: &str) -> Element {
    doc().get_element_by_id(id).unwrap()
}
pub fn listen(t: &EventTarget, name: &str, cb: impl FnMut(Event) + 'static) {
    let f = Closure::<dyn FnMut(Event)>::new(cb);
    t.add_event_listener_with_callback(name, f.as_ref().unchecked_ref()).unwrap();
    f.forget();
}
fn input(id: &str) -> String {
    doc().get_element_by_id(id).and_then(|x| js_sys::Reflect::get(&x, &"value".into()).ok()).and_then(|x| x.as_string()).unwrap_or_default()
}
fn search() -> HtmlInputElement {
    el("search").unchecked_into()
}
fn enc(s: &str) -> String {
    js_sys::encode_uri_component(s).into()
}
fn route() -> (String, String) {
    let hash = win().location().hash().unwrap_or_default();
    let path = hash.trim_start_matches("#/");
    let (k, v) = path.split_once('/').unwrap_or((path, ""));
    let k = match k {
        "settings" => "status",
        "library" => "pages",
        "history" => "activity",
        "" => "pages",
        other => other,
    };
    (k.into(), js_sys::decode_uri_component(v).map(String::from).unwrap_or_default())
}
fn go(path: &str) {
    let path = match path {
        "status" => "settings",
        "pages" => "library",
        "activity" => "history",
        "status/models" => "settings/models",
        other => other,
    };
    search().set_value("");
    if win().location().hash().unwrap_or_default() == format!("#/{path}") {
        reset()
    } else {
        let _ = win().location().set_hash(&format!("/{path}"));
    }
}
fn back() {
    if let Ok(h) = win().history()
        && h.length().unwrap_or(0) > 1
    {
        let _ = h.back();
    } else {
        go("pages")
    }
}
fn once(ms: i32, cb: impl FnOnce() + 'static) {
    let f = Closure::once_into_js(cb);
    let _ = win().set_timeout_with_callback_and_timeout_and_arguments_0(f.unchecked_ref(), ms);
}
fn notice(msg: &str) {
    let n = el("notice");
    n.set_text_content(Some(msg));
    let id = TOAST.get() + 1;
    TOAST.set(id);
    once(5200, move || {
        if TOAST.get() == id {
            n.set_text_content(None)
        }
    });
}
fn confirm(msg: &str) -> bool {
    win().confirm_with_message(msg).unwrap_or(false)
}
thread_local! {
 static LOCKED:Cell<bool>=const{Cell::new(false)};
 static OWNER:Option<String>=owner_key();
 // The index can contain thousands of pages. Reuse it while navigating and
 // polling an Ask thread. A service write or a new session invalidates it.
 static INDEX:RefCell<Option<Rc<V>>>=const{RefCell::new(None)};
 static STATUS:RefCell<V>=const{RefCell::new(V::Null)};
 static SESSION_QUERY:RefCell<String>=const {RefCell::new(String::new())};
 static FILTER:RefCell<String>=RefCell::new("all".into());
 static GENERATION:Cell<u64>=const{Cell::new(0)};
 static TOAST:Cell<u64>=const{Cell::new(0)};
 static BUSY:Cell<bool>=const{Cell::new(false)};
 static HIT:Cell<i32>=const{Cell::new(-1)};
}
fn owner_key() -> Option<String> {
    // The local tray is the only place that uses an owner fragment.
    if win().location().protocol().ok().as_deref() != Some("http:") {
        return None;
    }
    let storage = win().session_storage().ok().flatten();
    let name = "xenolith-owner";
    let hash = win().location().hash().unwrap_or_default();
    if let Some(key) = hash.trim_start_matches('#').split('&').find_map(|p| p.strip_prefix("owner=")) {
        if let Ok(h) = win().history() {
            let _ = h.replace_state_with_url(&JsValue::NULL, "", Some("#/library"));
        }
        if key.len() == 64 && key.bytes().all(|b| b.is_ascii_hexdigit()) {
            if let Some(st) = storage {
                let _ = st.set_item(name, key);
            }
            return Some(key.to_owned());
        }
    }
    storage?.get_item(name).ok().flatten()
}
fn browser_session() -> Option<String> {
    win().session_storage().ok().flatten()?.get_item("xenolith-session").ok().flatten()
}
fn https() -> bool {
    win().location().protocol().ok().as_deref() == Some("https:")
}
fn duration(settings: &V) -> String {
    match settings["browserSessionHours"].as_u64().unwrap_or(12) {
        1 => "1 hour".into(),
        24 => "1 day".into(),
        n if n % 24 == 0 => format!("{} days", n / 24),
        n => format!("{n} hours"),
    }
}
fn lock_window(settings: &V) {
    if LOCKED.replace(true) {
        return;
    }
    GENERATION.set(GENERATION.get() + 1);
    INDEX.replace(None);
    STATUS.replace(V::Null);
    search().set_value("");
    el("root").set_attribute("data-locked", "").ok();
    el("brand").set_attribute("disabled", "").ok();
    el("brand").remove_attribute("title").ok();
    el("sub").set_text_content(Some("Sign in"));
    el("tabs").set_inner_html("");
    el("notice").set_text_content(None);
    el("view").set_inner_html(&views::sign_in(&duration(settings), https()));
    el("view").set_scroll_top(0);
    if let Ok(field) = el("pair-code").dyn_into::<HtmlInputElement>() {
        let _ = field.focus();
    }
}
type ResultV = Result<V, String>;
async fn request(path: &str, body: Option<&V>) -> ResultV {
    let err = |_: JsValue| "Cannot reach Xenolith. Check the local service.".to_owned();
    let opt = RequestInit::new();
    opt.set_cache(web_sys::RequestCache::NoStore);
    if let Some(data) = body {
        opt.set_method("POST");
        opt.set_body(&data.to_string().into());
    }
    let req = Request::new_with_str_and_init(&format!("/api/{path}"), &opt).map_err(err)?;
    let headers = req.headers();
    headers.set("Accept", "application/json").map_err(err)?;
    if body.is_some() {
        headers.set("Content-Type", "application/json").map_err(err)?;
    }
    headers.set("X-Xenolith", "ui").map_err(err)?;
    OWNER.with(|o| if let Some(key) = o { headers.set("X-Xenolith-Owner", key) } else { Ok(()) }).map_err(err)?;
    if OWNER.with(Option::is_none)
        && let Some(session) = browser_session()
    {
        headers.set("X-Xenolith-Session", &session).map_err(err)?;
    }
    let res: Response = JsFuture::from(win().fetch_with_request(&req)).await.map_err(err)?.unchecked_into();
    let text = JsFuture::from(res.text().map_err(err)?).await.map_err(err)?.as_string().unwrap_or_default();
    let value: V = serde_json::from_str(&text).map_err(|_| format!("Invalid response (HTTP {})", res.status()))?;
    if res.status() == 401 && path != "connect" {
        if let Some(storage) = win().session_storage().ok().flatten() {
            storage.remove_item("xenolith-session").ok();
        }
        lock_window(&value);
        return Err("Sign in to Xenolith".into());
    }
    if res.ok() { Ok(value) } else { Err(format!("{} · {}", res.status(), value["error"].as_str().unwrap_or("Request failed"))) }
}
async fn get(path: &str) -> ResultV {
    request(path, None).await
}
async fn post(path: &str, data: &V) -> ResultV {
    request(path, Some(data)).await
}

fn reset() {
    // A locked view has no pending page request to replace a loading indicator.
    if LOCKED.get() {
        return;
    }
    search().set_value("");
    FILTER.replace("all".into());
    HIT.set(-1);
    el("view").set_scroll_top(0);
    el("view").set_inner_html(views::SIGNAL);
    refresh(false);
}
fn header(status: &V, route: &str) {
    let (kind, label) = match s(&status["health"]) {
        "ok" => ("ok", "Connected"),
        "" => ("down", "Offline"),
        _ if status["curator"]["paused"] == true => ("warn", "Filing paused"),
        _ if status["curator"]["running"] == false => ("warn", "Filing stopped"),
        _ => ("warn", "Needs attention"),
    };
    let health = el("health");
    health.set_attribute("aria-label", &format!("Connection settings · {label}")).ok();
    health.set_class_name(&format!("pill pill-{kind}"));
    health.set_inner_html(&format!("<span class=\"dot\"></span>{label}"));
    let sub = if status.is_null() { "Offline" } else { "Shared memory" };
    el("sub").set_text_content(Some(sub));
    health.set_attribute("title", "Open settings and diagnostics").ok();
    let nav = views::tabs(route, status);
    let tabs = el("tabs");
    if tabs.get_attribute("data-key").as_deref() != Some(nav.as_str()) {
        tabs.set_inner_html(&nav);
        let _ = tabs.set_attribute("data-key", &nav);
    }
}
fn refresh(quiet: bool) {
    if LOCKED.get() {
        return;
    }
    let generation = GENERATION.get() + 1;
    GENERATION.set(generation);
    let (route, arg) = route();
    STATUS.with_borrow(|st| header(st, &route));
    let query = input("search").trim().to_owned();
    let filter = if route == "activity" && query.is_empty() && !arg.is_empty() { arg.split('/').next().unwrap_or("all").to_owned() } else { FILTER.with_borrow(Clone::clone) };
    // A client-authenticated gateway can keep the owner key on the server.
    // This hint only controls visibility. The API authorizes every operation.
    let owner = https()
        || browser_session().is_some()
        || OWNER.with(Option::is_some)
        || doc().document_element().and_then(|root| root.get_attribute("data-xenolith-role")).as_deref() == Some("owner");
    spawn_local(async move {
        let result = load(&route, &arg, &query, &filter, owner).await;
        if generation != GENERATION.get() {
            return;
        }
        let view = el("view");
        let html = match result {
            Ok(h) => h,
            Err(err) if quiet => {
                notice(&err);
                return;
            }
            Err(err) => format!("<p role=\"alert\">{}</p><button class=\"btn\" data-action=\"refresh\">Retry</button>", esc(&err)),
        };
        let trace_open = view.query_selector(".trace[open]").ok().flatten().is_some();
        if quiet
            && route != "ask"
            && (doc().active_element().is_some_and(|a| view.contains(Some(&a))) || view.query_selector("details[open]").ok().flatten().is_some() || !input("question").is_empty())
        {
            return;
        }
        if quiet && route == "ask" && (!input("question").is_empty() || doc().active_element().is_some_and(|e| e.id() == "question")) {
            return;
        }
        if quiet && view.query_selector(".role[data-edited]").ok().flatten().is_some() {
            return;
        }
        let pos = view.scroll_top();
        if quiet {
            view.remove_attribute("data-enter").ok();
        } else {
            view.set_attribute("data-enter", "").ok();
        }
        view.set_inner_html(&html);
        if let Some(field) = doc().get_element_by_id("session-filter") {
            let query = SESSION_QUERY.with_borrow(Clone::clone);
            field.unchecked_into::<HtmlInputElement>().set_value(&query);
            filter_sessions(&query);
        }
        if trace_open && let Ok(Some(trace)) = view.query_selector(".trace") {
            let _ = trace.set_attribute("open", "");
        }
        if !query.is_empty() {
            let i = if query.starts_with("xenolith:") || views::question(&query) || view.query_selector("a.hit").ok().flatten().is_none() { 0 } else { 1 };
            HIT.set(i);
            if let Some(hit) = view.query_selector_all(".hit").unwrap().item(i as u32) {
                let _ = hit.unchecked_into::<Element>().class_list().add_1("selected");
            }
        }
        if quiet {
            view.set_scroll_top(pos)
        } else {
            view.set_scroll_top(0);
            if route == "status"
                && arg == "models"
                && let Some(m) = doc().get_element_by_id("models")
            {
                m.scroll_into_view();
            }
        }
        if route == "ask" && doc().get_element_by_id("question").is_none() && query.is_empty() && view.query_selector("[data-action=cancel]").ok().flatten().is_some() {
            once(900, move || {
                if generation == GENERATION.get() {
                    refresh(true)
                }
            });
        }
    });
}
async fn load(route: &str, arg: &str, query: &str, filter: &str, owner: bool) -> Result<String, String> {
    if !query.is_empty() {
        if query.starts_with("xenolith:") {
            return Ok(if let Some(slug) = crate::markdown::page_slug(query) {
                format!(r##"<a class="card hit" href="#/page/{slug}">Open page · {slug}</a>"##)
            } else {
                "<p>Use a page address such as <code>xenolith://page/weekend-studio</code>.</p>".into()
            });
        }
        let hits = get(&format!("search?q={}&scope={}&limit=30", enc(query), enc(filter))).await?;
        let mut html = views::search(&hits, query, filter);
        if STATUS.with_borrow(|st| st["curator"]["running"] == false || st["curator"]["paused"] == true) {
            html += &format!(r#"<button class="ghost waiting-link" data-action="inbox">{} Check the inbox for recent notes</button>"#, crate::icons::icon("inbox"));
        }
        if let [hit] = arr(&hits["results"])
            && hit["kind"] == "page"
            && query.chars().count() >= 3
            && let Some(slug) = s(&hit["target"]).split('#').next().filter(|id| !id.is_empty())
            && let Ok(page) = get(&format!("page?slug={}", enc(slug))).await
        {
            html += &views::preview(&page);
        }
        return Ok(html);
    }
    if route == "activity" && matches!(filter, "sessions" | "review") {
        if let Some(id) = arg.strip_prefix("sessions/") {
            let detail = get(&format!("reflection?session={}", enc(id))).await?;
            return Ok(views::session_detail(&detail));
        }
        return Ok(views::reflect(&get("reflection").await?, filter));
    }
    let status = STATUS.with_borrow(Clone::clone);
    let cached = INDEX.with_borrow(Clone::clone);
    let pages = if route == "status" {
        Rc::new(V::Null)
    } else if let Some(index) = cached {
        index
    } else {
        let generation = GENERATION.get();
        let index = Rc::new(get("pages").await?);
        if generation == GENERATION.get() {
            INDEX.replace(Some(index.clone()));
        }
        index
    };
    let list = arr(&pages["pages"]);
    let id = enc(arg);
    Ok(match route {
        "page" => views::detail(&get(&format!("page?slug={id}")).await?, list, false),
        "note" => views::detail(&get(&format!("note?id={id}")).await?, list, true),
        "activity" => views::activity(&get("activity?days=14&max=300").await?, list, "", filter),
        "day" => views::activity(&json!({"days":[get(&format!("log?date={id}")).await?]}), list, arg, "all"),
        "ask" => {
            let path = if arg.is_empty() { "asks".into() } else { format!("ask?id={id}&thread=1") };
            views::ask(&get(&path).await?, list, &status, arg)
        }
        "inbox" => views::inbox(&get("inbox").await?, &get("held").await?, &status, owner, list),
        "status" => {
            let mut html = views::status(&status, &get("models").await.unwrap_or_default(), owner);
            if owner {
                html += &views::workers(&get("worker-projects").await.unwrap_or_default());
                html += r#"<section class="card pair-card"><h3>Connect an app</h3>"#;
                html += &views::pairing_address(&status, false);
                html += r#"<p>Choose access to this server’s own memory for up to 30 days. Paste the code at the prompt within five minutes.</p><button class="btn" data-action="link-reader">Read only</button> <button class="btn" data-action="link-writer">Read and save notes</button><p>For Claude Code or Codex, allow this trusted client to save personal notes and manage automatic Git project spaces. Workers can read the current project only. Use separate operating system accounts for untrusted workers.</p><button class="btn" data-action="link-projects">Pair with automatic projects</button><output id="app-output"></output></section>"#;
            }
            if (https() || browser_session().is_some()) && OWNER.with(Option::is_none) {
                html += &views::browser_access(&status, browser_session().is_some(), &duration(&status));
            } else if owner {
                html += r#"<section class="card pair-card"><h3>Connect a browser</h3>"#;
                html += &views::pairing_address(&status, true);
                html += &format!(
                    r#"<p>Owner access for up to {}. Only the latest code works, and it expires in five minutes.</p><button class="btn" data-action="pair">Create one-time code</button><output id="pair-output"></output></section>"#,
                    duration(&status)
                );
            }
            if status["persistentBrowsers"] == true {
                html += r#"<details class="card pair-card"><summary>Lost a device?</summary><p>End browser access everywhere and cancel any unused browser code. Connected apps and hooks keep working.</p><button class="btn" data-action="sign-out-all">Sign out all browsers</button></details>"#;
            }
            html
        }
        _ => {
            if pages.is_null() {
                return Err("Cannot load the page index.".into());
            }
            views::pages(list, filter)
        }
    })
}
async fn poll(force: bool) {
    let st = get("status").await.unwrap_or_default();
    if LOCKED.get() {
        return;
    }
    let old = STATUS.replace(st.clone());
    let current = route().0;
    header(&st, &current);
    let changed = ["lastWrite", "held", "queue", "approvals", "cleanup", "attention", "health"].iter().any(|k| old[*k] != st[*k])
        || old["curator"]["lastRun"] != st["curator"]["lastRun"]
        || old["ask"]["running"] != st["ask"]["running"]
        || old["ask"]["active"] != st["ask"]["active"]
        || old["curator"]["state"] != st["curator"]["state"];
    if changed || force {
        INDEX.replace(None);
    }
    if force || (!st.is_null() && changed && input("search").is_empty()) {
        refresh(!force)
    }
    if !force {
        once(4000, || spawn_local(poll(false)));
    }
}

fn schedule() -> String {
    let time = input("clock");
    let (hour, min) = time.split_once(':').unwrap_or(("03", "00"));
    match input("preset").as_str() {
        "off" => "off".into(),
        "daily" => format!("{min} {hour} * * *"),
        "weekly" => format!("{min} {hour} * * {}", input("weekday")),
        _ => input("cron").trim().into(),
    }
}
async fn ask(data: &V) -> Result<(), String> {
    if s(&data["question"]).trim().is_empty() {
        return Err("Enter a question first.".into());
    }
    let r = post("ask", data).await?;
    go(&format!("ask/{}", s(&r["id"])));
    Ok(())
}
async fn copy(text: &str) -> Result<(), String> {
    JsFuture::from(win().navigator().clipboard().write_text(text)).await.map_err(|_| "Clipboard unavailable")?;
    notice("Copied");
    Ok(())
}
fn forget_data() -> V {
    json!({"text":input("forget"),"ignoreCase":el("case").unchecked_into::<HtmlInputElement>().checked()})
}
async fn act(action: &str, mut data: V) -> Result<(), String> {
    match action {
        "connect" => {
            let remember = https() && el("remember").unchecked_into::<HtmlInputElement>().checked();
            let code = input("pair-code");
            if code.trim().is_empty() {
                return Err("Enter a browser code.".into());
            }
            if code.trim().starts_with("xl_app_") {
                return Err("That code connects an app. Request a browser code instead.".into());
            }
            let response = post("connect", &json!({"code":code.trim(),"remember":remember})).await?;
            if response["remembered"] != true {
                let session = response["session"].as_str().filter(|s| s.len() == 64).ok_or("Invalid session")?;
                let storage = win().session_storage().ok().flatten().ok_or("Allow tab storage to connect")?;
                storage.remove_item("xenolith-owner").ok();
                storage.set_item("xenolith-session", session).map_err(|_| "Allow tab storage to connect")?;
            }
            win().location().reload().ok();
            return Ok(());
        }
        "guidance" => {
            post("reflection", &data).await?;
            notice(if data["enable"] == true { "Guidance enabled for future batches" } else { "Guidance disabled" });
            refresh(false);
            return Ok(());
        }
        "link-worker" => {
            let response = post("pair-client", &json!({"access":"worker","project":input("worker-project")})).await?;
            if let Some(out) = doc().get_element_by_id("worker-output") {
                out.set_text_content(Some(s(&response["code"])));
                once(300000, move || out.set_text_content(None));
            }
            return Ok(());
        }
        "link-reader" | "link-writer" | "link-projects" => {
            let level = if action == "link-projects" {
                "projects"
            } else if action == "link-reader" {
                "read"
            } else {
                "append"
            };
            let response = post("pair-client", &json!({"access":level})).await?;
            if let Some(out) = doc().get_element_by_id("app-output") {
                out.set_text_content(Some(s(&response["code"])));
                once(300000, move || out.set_text_content(None));
            }
            return Ok(());
        }
        "pair" => {
            let response = post("pair", &json!({})).await?;
            if let Some(out) = doc().get_element_by_id("pair-output") {
                out.set_text_content(Some(s(&response["code"])));
                once(300000, move || out.set_text_content(None));
            }
            return Ok(());
        }
        "sign-out" | "sign-out-all" => {
            let all = action == "sign-out-all";
            if all && !confirm("Sign out every browser and cancel any unused browser code? Each browser will need to pair again.") {
                return Ok(());
            }
            post(if all { "disconnect-all" } else { "disconnect" }, &json!({})).await?;
            if OWNER.with(Option::is_some) {
                notice("All browser sessions ended.");
                refresh(false);
                return Ok(());
            }
            if let Some(st) = win().session_storage().ok().flatten() {
                st.remove_item("xenolith-session").ok();
            }
            lock_window(&STATUS.with_borrow(Clone::clone));
            return Ok(());
        }
        "copy" => return copy(s(&data)).await,
        "send" => {
            let id = route().1;
            let mut body = json!({"question":input("question").trim()});
            if !id.is_empty() {
                body["parent"] = json!(id);
            }
            return ask(&body).await;
        }
        "ask-search" => return ask(&json!({"question":input("search").trim()})).await,
        "retry-ask" => return ask(&data).await,
        "cancel" => {
            post("ask/cancel", &data).await?;
        }
        "agents" | "curator" | "settings" | "held" | "forget" => {
            if action == "settings" && data["approvals"] == "auto" && !confirm("Switch to automatic approvals and apply eligible waiting changes?") {
                return Ok(());
            }
            if action == "held" && data["action"] == "undo" && !confirm("Undo this change? A grouped cleanup may affect multiple pages.") {
                return Ok(());
            }
            if action == "forget" && data["action"] == "approve" && !confirm("Permanently redact all copies of this text? This cannot be undone.") {
                return Ok(());
            }
            post(action, &data).await?;
        }
        "bulk" => {
            if !confirm(&format!("Apply all {} proposed cleanups?", arr(&data).len())) {
                return Ok(());
            }
            for item in arr(&data) {
                post("held", item).await?;
            }
        }
        "revert" => {
            if !confirm("Restore the page as it was before this edit?") {
                return Ok(());
            }
            if let Err(err) = post("revert", &data).await {
                if !err.starts_with("409") || !confirm(&format!("{err}\nAsk the curator to undo this change on the current page?")) {
                    return Err(err);
                }
                data["action"] = json!("ask");
                post("revert", &data).await?;
            }
        }
        "model" => {
            let role = s(&data);
            let val = |id: &str| {
                let v = input(&format!("{id}-{role}"));
                if v.trim().is_empty() { V::Null } else { json!(v.trim()) }
            };
            let model = val("model");
            let effort = val("effort");
            post("models", &json!({"role":role,"model":model,"reasoningEffort":effort})).await?;
            if let Some(panel) = doc().get_element_by_id(&format!("role-{role}"))
                && model == val("model")
                && effort == val("effort")
            {
                panel.remove_attribute("data-edited").ok();
                el(&format!("feedback-{role}")).set_text_content(Some("Saved"));
            }
            return Ok(());
        }
        "fix" => match s(&data["do"]) {
            "go" => {
                let path = s(&data["to"]);
                if let Some(target) = path.strip_prefix("#/") {
                    go(target);
                }
                return Ok(());
            }
            "copy" => return copy(s(&data["text"])).await,
            "model" => {
                post("models", &json!({"role":data["role"],"model":data["model"],"reasoningEffort":null})).await?;
            }
            "look" => {
                post("agents", &json!({})).await?;
            }
            "retry" => {
                post("curator", &json!({"retry":true})).await?;
            }
            "resume" => {
                post("curator", &json!({"paused":false})).await?;
            }
            _ => return Ok(()),
        },
        "preview" => {
            let r = get(&format!("cleanup-preview?schedule={}", enc(&schedule()))).await?;
            if let Some(p) = doc().get_element_by_id("preview") {
                p.set_text_content(Some(&format!("{} · {}", s(&r["description"]), arr(&r["next"]).iter().map(s).collect::<Vec<_>>().join(", "))));
            }
            return Ok(());
        }
        "schedule" => {
            post("settings", &json!({"cleanupSchedule":schedule()})).await?;
        }
        "find" => {
            let mut body = forget_data();
            if s(&body["text"]).trim().chars().count() < 4 {
                return Err("Enter at least four characters.".into());
            }
            body["apply"] = json!(false);
            let r = post("forget", &body).await?;
            let Some(target) = doc().get_element_by_id("matches") else { return Ok(()) };
            let mut html = format!("<p>{} matches</p>", e(&r["matches"]));
            for m in arr(&r["found"]) {
                html += &format!("<p>{} × {} · {}</p>", e(&m["count"]), e(&m["rel"]), e(&m["sample"]));
            }
            if r["matches"].as_u64().unwrap_or(0) > 0 && body["text"] == input("forget") && body["ignoreCase"] == forget_data()["ignoreCase"] {
                html += "<button class=\"btn\" data-action=\"redact\">Redact all copies</button>";
                target.set_attribute("data-preview", &body.to_string()).ok();
            }
            target.set_inner_html(&html);
            return Ok(());
        }
        "redact" => {
            let mut body = forget_data();
            body["apply"] = json!(false);
            if el("matches").get_attribute("data-preview") != Some(body.to_string()) || !confirm("Permanently redact the matching text in all files? This cannot be undone.") {
                return Ok(());
            }
            body["apply"] = json!(true);
            let r = post("forget", &body).await?;
            if !arr(&r["failed"]).is_empty() {
                return Err(format!("Some copies remain. {}", arr(&r["failed"]).iter().map(s).collect::<Vec<_>>().join(", ")));
            }
        }
        _ => return Ok(()),
    }
    notice("Updated");
    poll(true).await;
    Ok(())
}
fn filter_sessions(query: &str) {
    let needle = query.trim().to_lowercase();
    let rows = el("view").query_selector_all("[data-session]").unwrap();
    let mut count = 0;
    for i in 0..rows.length() {
        let row = rows.item(i).unwrap().unchecked_into::<Element>();
        if row.get_attribute("data-session").unwrap_or_default().contains(&needle) {
            row.remove_attribute("hidden").ok();
            count += 1;
        } else {
            row.set_attribute("hidden", "").ok();
        }
    }
    el("session-count").set_text_content(Some(&count.to_string()));
    if count == 0 {
        el("session-empty").remove_attribute("hidden").ok();
    } else {
        el("session-empty").set_attribute("hidden", "").ok();
    }
}
fn click(ev: Event) {
    let Some(target) = ev.target().and_then(|t| t.dyn_into::<Element>().ok()) else { return };
    if let Some(link) = target.closest("a.page-address").ok().flatten()
        && let Some(address) = link.get_attribute("href")
        && let Some(slug) = crate::markdown::page_slug(&address)
    {
        ev.prevent_default();
        go(&format!("page/{slug}"));
        return;
    }
    if let Some(a) = target.closest("a.hit").ok().flatten()
        && let Some(href) = a.get_attribute("href")
        && let Some(path) = href.strip_prefix("#/")
    {
        ev.prevent_default();
        go(path);
        return;
    }
    let Some(b) = target.closest("[data-action]").ok().flatten() else { return };
    let action = b.get_attribute("data-action").unwrap_or_default();
    let data: V = b.get_attribute("data-value").and_then(|v| serde_json::from_str(&v).ok()).unwrap_or_default();
    match action.as_str() {
        "pages" | "ask" | "inbox" | "activity" | "status" => go(&action),
        "back" => back(),
        "zone-auto" | "zone-save" => {
            let value = input("zone");
            if action == "zone-save" && value.trim().is_empty() {
                el("zone-result").set_text_content(Some("Choose a time zone or use the device setting."));
                return;
            }
            match crate::zone::choose(if action == "zone-auto" { "" } else { value.trim() }) {
                Ok(()) => {
                    notice(&format!("Times shown in {}", crate::zone::name()));
                    refresh(false);
                }
                Err(message) => el("zone-result").set_text_content(Some(message)),
            }
        }
        "refresh" => {
            INDEX.replace(None);
            refresh(false);
        }
        "filter" if route().0 == "activity" && input("search").trim().is_empty() => go(&format!("history/{}", s(&data))),
        "filter" => {
            FILTER.replace(s(&data).to_owned());
            refresh(false);
        }
        "suggest" => {
            let t = el("question").unchecked_into::<HtmlTextAreaElement>();
            t.set_value(s(&data));
            let _ = t.focus();
        }
        _ => {
            if BUSY.replace(true) {
                return;
            }
            let _ = b.set_attribute("disabled", "");
            let _ = b.set_attribute("aria-busy", "true");
            spawn_local(async move {
                if let Err(msg) = act(&action, data).await {
                    notice(&msg);
                }
                b.remove_attribute("aria-busy").ok();
                if !b.class_list().contains("save-model") || b.closest("[data-edited]").ok().flatten().is_some() {
                    let _ = b.remove_attribute("disabled");
                }
                BUSY.set(false);
            });
        }
    }
}
fn keys(ev: Event) {
    let ev = ev.unchecked_into::<KeyboardEvent>();
    let key = ev.key();
    let active = doc().active_element();
    let id = active.as_ref().map(Element::id).unwrap_or_default();
    let editing = active.is_some_and(|a| matches!(a.tag_name().as_str(), "INPUT" | "TEXTAREA" | "SELECT"));
    let ctrl = ev.ctrl_key() || ev.meta_key();
    if ev.is_composing() {
        return;
    }
    if LOCKED.get() {
        if key == "Enter"
            && id == "pair-code"
            && let Ok(Some(b)) = doc().query_selector("[data-action=connect]")
        {
            b.unchecked_into::<web_sys::HtmlElement>().click()
        }
        return;
    }
    if (key == "/" && !editing) || (ctrl && key.eq_ignore_ascii_case("k")) {
        ev.prevent_default();
        let _ = search().focus();
        search().select();
    } else if key == "Escape" {
        if !input("search").is_empty() {
            reset();
        } else if editing {
            let _ = search().blur();
        } else if !route().1.is_empty() {
            back()
        }
    } else if key == "BrowserBack" || (ev.alt_key() && key == "ArrowLeft") {
        ev.prevent_default();
        back();
    } else if id == "zone" && key == "Enter" {
        ev.prevent_default();
        if let Ok(Some(b)) = doc().query_selector("[data-action=zone-save]") {
            b.unchecked_into::<web_sys::HtmlElement>().click();
        }
    } else if id == "question" && key == "Enter" && !ev.shift_key() {
        ev.prevent_default();
        if let Ok(Some(btn)) = doc().query_selector("[data-action=send]") {
            btn.unchecked_into::<web_sys::HtmlElement>().click();
        }
    } else if id == "search" && !input("search").trim().is_empty() && matches!(key.as_str(), "ArrowDown" | "ArrowUp" | "Enter") {
        ev.prevent_default();
        let query = input("search");
        if key == "Enter" && query.trim().starts_with("xenolith:") {
            if let Some(slug) = crate::markdown::page_slug(query.trim()) {
                go(&format!("page/{slug}"));
            }
            return;
        }
        let items = doc().query_selector_all(".hit").unwrap();
        let n = items.length() as i32;
        if n == 0 {
            return;
        }
        let mut index = HIT.get();
        if index < 0 && key == "Enter" && !ctrl {
            return;
        }
        if key == "Enter" {
            if ctrl || index < 0 {
                index = 0
            }
        } else {
            index = (index + if key == "ArrowDown" { 1 } else { -1 }).clamp(0, n - 1);
        }
        HIT.set(index);
        for i in 0..n {
            let a = items.item(i as u32).unwrap().unchecked_into::<web_sys::HtmlElement>();
            let _ = a.class_list().toggle_with_force("selected", i == index);
            if i == index {
                if key == "Enter" {
                    a.click();
                } else {
                    a.scroll_into_view_with_bool(false);
                }
            }
        }
    }
}
#[wasm_bindgen(start)]
pub fn start() {
    OWNER.with(|_| {});
    el("root").set_inner_html(&views::chrome());
    listen(&win(), "hashchange", |_| {
        if !LOCKED.get() {
            reset()
        }
    });
    listen(&doc(), "click", click);
    listen(&doc(), "keydown", keys);
    listen(&doc(), "input", |ev| {
        let Some(t) = ev.target().and_then(|t| t.dyn_into::<Element>().ok()) else { return };
        match t.id().as_str() {
            "session-filter" => {
                let query = input("session-filter");
                filter_sessions(&query);
                SESSION_QUERY.replace(query);
            }
            "search" => {
                FILTER.replace("all".into());
                HIT.set(-1);
                let n = GENERATION.get() + 1;
                GENERATION.set(n);
                once(145, move || {
                    if GENERATION.get() == n {
                        refresh(false)
                    }
                });
            }
            "model-curator" | "model-ask" | "effort-curator" | "effort-ask" => {
                if let Ok(Some(panel)) = t.closest(".role") {
                    panel.set_attribute("data-edited", "").ok();
                    if let Ok(Some(save)) = panel.query_selector(".save-model") {
                        save.remove_attribute("disabled").ok();
                    }
                    if let Ok(Some(feedback)) = panel.query_selector("[role=status]") {
                        feedback.set_text_content(Some("Unsaved"));
                    }
                }
            }
            "forget" | "case" => {
                el("matches").set_inner_html("");
            }
            _ => {}
        }
    });
    spawn_local(async {
        poll(true).await;
        once(4000, || spawn_local(poll(false)));
    });
    spawn_local(async {
        let _ = stone::mount().await;
    });
}
