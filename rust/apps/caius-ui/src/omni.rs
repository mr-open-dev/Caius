//! OmniRoute with one tap: Caius Link looks at the device, installs and starts it. Then its own
//! page opens inside Caius, with a guide beside it.
use crate::account::{Full, LinkSetup, add_local};
use crate::cloud;
use crate::icons::Icon;
use crate::*;
use gloo_timers::future::TimeoutFuture;

/// OmniRoute's dashboard, passed on by Caius Link so that this page may show it.
const VIEW: &str = "http://127.0.0.1:20130";

/// (stage of the helper, words)
const STAGES: [(&str, &str); 4] = [
    ("check", "Look at this device"),
    ("node", "Get Node.js"),
    ("install", "Download OmniRoute"),
    ("start", "Start it safely"),
];

fn copy(app: App, text: String) {
    let done = window().navigator().clipboard().write_text(&text);
    spawn_local(async move {
        if wasm_bindgen_futures::JsFuture::from(done).await.is_ok() {
            app.toast("Copied.");
        }
    });
}

#[component]
pub fn Setup() -> impl IntoView {
    let app = expect_context::<App>();
    let cloud = app.cloud;
    let up = Memo::new(move |_| cloud.link.with(Option::is_some));
    let omni = Memo::new(move |_| cloud.link.with(|l| l.as_ref().map(|l| l["omniroute"].clone())).unwrap_or_default());
    let ready = Memo::new(move |_| omni.with(|o| o["running"] == true && o["stage"] == "ready"));
    let begun = StoredValue::new(false);
    let start = move || {
        spawn_local(async move {
            if let Err(e) = cloud::link("POST", "omniroute/setup").await {
                app.toast(e.unwrap_or_else(|| "Caius Link does not answer.".into()));
            }
            cloud.look().await;
        });
    };
    // As soon as the helper is there it begins. The tap that opened this sheet asked for it.
    Effect::new(move |_| {
        if up.get() && !ready.get() && !begun.get_value() {
            begun.set_value(true);
            start();
        }
    });
    spawn_local(async move {
        if bridge::recall("linked").is_some() {
            cloud.look().await;
        }
        while let Some(done) = ready.try_get_untracked() {
            if up.get_untracked() && !done {
                cloud.look().await;
            }
            TimeoutFuture::new(1000).await;
        }
    });
    move || {
        if ready.get() {
            return view! { <Dashboard/> }.into_any();
        }
        view! {
            <Full title="Set up OmniRoute".into()>
                <p class="soft lead">"OmniRoute is a free program that puts models from many companies behind one address on your own device. Caius downloads it, chooses settings that fit the device, and starts it. You do not need to know how any of this works."</p>
                {move || if !up.get() { view! { <h2>"Start here"</h2><LinkSetup/> }.into_any() } else { view! { <Progress/> }.into_any() }}
            </Full>
        }
        .into_any()
    }
}

#[component]
fn Progress() -> impl IntoView {
    let app = expect_context::<App>();
    let cloud = app.cloud;
    let get = move || cloud.link.get().unwrap_or_default();
    view! {
        {move || {
            let l = get();
            let (o, gb) = (&l["omniroute"], |k: &str| l[k].as_f64().unwrap_or(0.0) / 1024.0);
            let stage = o["stage"].as_str().unwrap_or("").to_string();
            let at = STAGES.iter().position(|s| s.0 == stage).unwrap_or(if stage == "ready" { STAGES.len() } else { 0 });
            let percent = o["percent"].as_u64().unwrap_or(0);
            let error = o["error"].as_str().map(str::to_string);
            let again = move |_| spawn_local(async move { let _ = cloud::link("POST", "omniroute/setup").await; cloud.look().await; });
            view! {
                <section class="rows-card device"><Icon name="system"/><span><strong>{l["os"].as_str().unwrap_or("").to_string()}</strong>
                    <small>{format!("{} \u{b7} {} cores \u{b7} {:.0} GB memory \u{b7} {:.0} GB free", l["arch"].as_str().unwrap_or(""), l["cores"], gb("ram_mb").ceil(), gb("disk_mb").floor())}</small></span></section>
                <ol class="stages">{STAGES.iter().enumerate().map(|(i, (_, words))| view! {
                    <li class:done=i < at class:now={i == at && error.is_none()}><span class="tick">{(i < at).then(|| view! { <Icon name="check"/> })}</span>{*words}</li>
                }).collect_view()}</ol>
                <div class="meter" role="progressbar" aria-valuemin="0" aria-valuemax="100" aria-valuenow=percent.to_string()><i style=format!("width:{percent}%")></i></div>
                <p class="soft" role="status">{o["note"].as_str().unwrap_or("Starting\u{2026}").to_string()}</p>
                {error.map(|e| view! { <p class="bad" role="alert">{e}</p><button class="wide-pill" on:click=again>"Try again"</button> })}
                <p class="soft fine">"You can close this window. The setup goes on, and you can look again under Account."</p>
            }
        }}
    }
}

/// The local address inside Caius, and what to do there.
#[component]
fn Dashboard() -> impl IntoView {
    let app = expect_context::<App>();
    let cloud = app.cloud;
    let o = cloud.link.get_untracked().map(|l| l["omniroute"].clone()).unwrap_or_default();
    let (password, key) = (o["password"].as_str().map(str::to_string), o["key"].as_str().unwrap_or("").to_string());
    let (told, busy, open) = (RwSignal::new(None::<Result<(), String>>), RwSignal::new(false), RwSignal::new(true));
    let connect = move |_| {
        let key = key.clone();
        busy.set(true);
        spawn_local(async move {
            let r = add_local(app, "OmniRoute", 20128, key, true).await;
            busy.set(false);
            if r.is_ok() {
                app.toast("OmniRoute answers your chats now.");
            }
            told.set(Some(r));
        });
    };
    let pw = password.clone();
    view! {
        <div class="omni-pop" role="dialog" aria-modal="true" aria-label="OmniRoute on this device">
            <header class="bar"><span class="live"></span><h1>"OmniRoute"</h1><code>"localhost:20128"</code>
                <button class="btn small" on:click=move |_| open.update(|o| *o = !*o)>{move || if open.get() { "Hide guide" } else { "Show guide" }}</button>
                <a class="ib" href="http://127.0.0.1:20128/dashboard" target="_blank" rel="noopener" aria-label="Open in a new tab" title="Open in a new tab"><Icon name="out"/></a>
                <button class="ib" aria-label="Close" on:click=move |_| app.sheet.set(None)><Icon name="close"/></button></header>
            <div class="omni-in">
                {move || open.get().then(|| view! { <aside class="guide">
                    <h2>"OmniRoute is running"</h2><p class="soft">"This is its own page, from this device. Three steps are left:"</p>
                    <ol class="how">
                        <li><span><b>"Choose where models come from."</b>" On the page, open Providers. Some are free and need no account: choose one and press Connect."</span></li>
                        <li><span><b>"Try it."</b>" Press Test connection there. A green mark means it works."</span></li>
                        <li><span><b>"Use it in Caius."</b>" OmniRoute then picks a working model by itself."</span>
                            <button class="wide-pill" disabled=busy on:click=connect.clone()>{move || if busy.get() { "Connecting\u{2026}" } else { "Use OmniRoute in Caius" }}</button></li>
                    </ol>
                    {move || told.get().map(|r| match r {
                        Ok(()) => view! { <p class="good" role="status"><Icon name="check"/>"Connected. Close this window and write a message."</p> }.into_any(),
                        Err(e) => view! { <p class="bad" role="alert">{e}</p> }.into_any(),
                    })}
                    {pw.clone().map(|p| { let p2 = p.clone(); view! { <details><summary>"Password for a normal browser window"</summary><div class="copyline"><code>{p}</code><button class="btn" on:click=move |_| copy(app, p2.clone())>"Copy"</button></div></details> } })}
                    <p class="soft fine">"Providers you connect in OmniRoute receive your chats. Their own terms apply, also for plans: Anthropic, for example, does not allow Claude plans in other programs."</p>
                </aside> })}
                <iframe title="OmniRoute dashboard" allow="local-network-access; loopback-network; clipboard-write" src=format!("{VIEW}/caius-open?code={}", cloud::code())></iframe>
            </div>
        </div>
    }
}

/// OmniRoute on Android, run on this phone in Termux or alongside other local servers.
#[component]
pub fn AndroidOmni() -> impl IntoView {
    let app = expect_context::<App>();
    let (running, busy, told) = (RwSignal::new(false), RwSignal::new(false), RwSignal::new(None::<String>));
    let (models, chosen, key) =
        (RwSignal::new(Vec::<String>::new()), RwSignal::new("auto".to_string()), RwSignal::new(String::new()));
    let commands = "pkg install -y nodejs python build-essential\nnpm install -g omniroute\nomniroute";

    let refresh = move || {
        spawn_local(async move {
            if let Ok(v) = cloud::call("local/omniroute", Some(json!({}))).await {
                running.set(v["running"] == true);
            }
            if let Ok(m) =
                cloud::call("local/models", Some(json!({"base": "http://127.0.0.1:20128/v1", "key": ""}))).await
            {
                let mut list: Vec<String> = m
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(|x| x["id"].as_str().map(str::to_string))
                    .filter(|s| s != "auto")
                    .collect();
                list.insert(0, "auto".to_string());
                if !list.is_empty() {
                    models.set(list);
                }
            }
        });
    };
    refresh();

    let connect = move |_| {
        let (m, k) = (chosen.get_untracked(), key.get_untracked());
        busy.set(true);
        told.set(None);
        spawn_local(async move {
            let v = cloud::call("ai/add", Some(json!({"name": "OmniRoute", "format": "openai_chat", "base": "http://127.0.0.1:20128/v1", "key": k, "local": true, "model": m, "context": 128000}))).await;
            busy.set(false);
            match v {
                Ok(p) => {
                    app.cloud.load().await;
                    app.settle_model();
                    app.use_model(p["id"].as_str().unwrap_or("").to_string(), chosen.get_untracked());
                    app.toast("OmniRoute on this phone answers your chats now.");
                    app.sheet.set(None);
                }
                Err(e) => told.set(Some(e)),
            }
        });
    };
    let copy = move |_| {
        let done = window().navigator().clipboard().write_text(commands);
        spawn_local(async move {
            if wasm_bindgen_futures::JsFuture::from(done).await.is_ok() {
                app.toast("Copied.");
            }
        });
    };

    view! {
        <Full title="OmniRoute on this phone".into()>
            <p class="soft lead">"OmniRoute puts free and paid models from many companies behind one address on this phone. When it runs in Termux on this device, Caius talks straight to it."</p>
            {move || if running.get() { view! {
                <section class="rows-card" style="padding:16px">
                    <p><span class="state on"><Icon name="check"/>"Running at 127.0.0.1:20128"</span></p>
                    <p class="soft" style="font-size:13.5px">"If you have not connected providers yet, open OmniRoute's dashboard in your browser and connect at least one (several are free)."</p>
                    <div class="row" style="margin-bottom:12px"><button class="btn small" on:click=move |_| bridge::open_page("http://127.0.0.1:20128/dashboard")>"Open dashboard"</button><button class="btn small" on:click=move |_| refresh()>"Refresh models"</button></div>
                    <label>"Model"<select on:change=move |e| chosen.set(event_target_value(&e))>{move || models.get().into_iter().map(|id| { let sel = id == chosen.get(); view! { <option value=id.clone() selected=sel>{id.clone()}</option> } }).collect_view()}</select></label>
                    <label style="margin-top:8px">"OmniRoute API key (if it requires one)"<input type="password" placeholder="Paste only if your OmniRoute asks for one" prop:value=key on:input=move |e| key.set(event_target_value(&e))/></label>
                    <button class="wide-pill" style="margin-top:14px" disabled=busy on:click=connect>{move || if busy.get() { "Connecting\u{2026}" } else { "Use OmniRoute in Caius" }}</button>
                </section>
            }.into_any() } else { view! {
                <section class="rows-card" style="padding:16px">
                    <h2 style="margin-top:0">"Start OmniRoute on this phone"</h2>
                    <ol class="how">
                        <li><span>"Install Termux from F-Droid."</span><button class="btn small" on:click=move |_| bridge::open_page("https://f-droid.org/packages/com.termux/")>"Open F-Droid"</button></li>
                        <li><span>"Paste these lines in Termux (it takes a few minutes the first time). Leave Termux open."</span>
                            <div class="copyline"><code style="white-space:pre">{commands}</code><button class="btn small" on:click=copy>"Copy"</button></div></li>
                        <li><span>"Open OmniRoute in your browser and connect a free provider (or sign in to a plan)."</span>
                            <button class="btn small" on:click=move |_| bridge::open_page("http://127.0.0.1:20128/dashboard")>"Open http://127.0.0.1:20128"</button></li>
                    </ol>
                    <button class="wide-pill" on:click=move |_| refresh()>"Check again"</button>
                </section>
            }.into_any() }}
            {move || told.get().map(|e| view! { <p class="bad" role="alert">{e}</p> })}
            <p class="soft fine">"OmniRoute can also connect your own subscriptions in Termux. What each provider allows is up to that provider's terms."</p>
        </Full>
    }
}
