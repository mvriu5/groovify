#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod api;
mod auth;
mod backend;
mod cache;
mod color;
mod demo;
mod input;
mod library;
mod model;
mod place;
mod platform;
mod playback;
mod soloist;
mod theme;
mod ui;

use std::{borrow::Cow, sync::Arc};

use futures::{FutureExt, channel::mpsc, future::BoxFuture};
use gpui::{
    AppContext as _, AssetSource, TaskExt as _, SharedString, TitlebarOptions, WindowOptions,
    http_client::{AsyncBody, HttpClient, Request, Response, Url, http::HeaderValue},
    px, size,
};

macro_rules! icons {
    ($($name:literal),* $(,)?) => {
        fn icon(path: &str) -> Option<&'static [u8]> {
            match path {
                $($name => Some(include_bytes!(concat!("../assets/icons/", $name, ".svg"))),)*
                _ => None,
            }
        }
    };
}

icons!(
    "mini",
    "search", "heart", "heart-filled", "play", "pause", "next", "prev", "shuffle", "repeat",
    "repeat-one", "volume", "mute", "minimize", "maximize", "close", "home", "settings", "plus", "check", "more", "trash", "edit", "queue", "devices", "computer", "phone", "speaker", "tv", "expand", "collapse", "timer", "logout", "playlist", "liked", "liked-small", "back", "forward",
);

#[cfg(target_os = "macos")]
gpui::actions!(groovify, [Quit]);

struct Assets;

impl AssetSource for Assets {
    fn load(&self, path: &str) -> anyhow::Result<Option<Cow<'static, [u8]>>> {
        Ok(icon(path).map(Cow::Borrowed))
    }

    fn list(&self, _: &str) -> anyhow::Result<Vec<SharedString>> {
        Ok(Vec::new())
    }
}

/// Lädt Cover für GPUI über denselben Speicher wie das Backend.
struct CoverClient {
    covers: Arc<cache::Covers>,
    runtime: tokio::runtime::Handle,
}

impl HttpClient for CoverClient {
    fn user_agent(&self) -> Option<&HeaderValue> {
        None
    }

    fn proxy(&self) -> Option<&Url> {
        None
    }

    fn send(&self, request: Request<AsyncBody>) -> BoxFuture<'static, anyhow::Result<Response<AsyncBody>>> {
        let covers = self.covers.clone();
        // GPUI ruft von eigenen Threads auf, reqwest braucht aber die Tokio-Laufzeit.
        let task = self.runtime.spawn(async move {
            let (status, body) = covers.get(&request.uri().to_string()).await?;
            Ok(Response::builder().status(status).body(AsyncBody::from(body))?)
        });
        async move { task.await? }.boxed()
    }
}

fn main() {
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()
        .expect("Tokio-Laufzeit");
    let http = reqwest::Client::builder()
        .connect_timeout(std::time::Duration::from_secs(10))
        .timeout(std::time::Duration::from_secs(30))
        .build()
        .expect("HTTP-Client");

    let covers = Arc::new(cache::Covers::new(http.clone(), cache::root()));
    if let Some(root) = cache::root() {
        runtime.spawn_blocking(move || cache::trim_all(&root));
    }

    let (commands, command_receiver) = tokio::sync::mpsc::unbounded_channel();
    let (event_sender, events) = mpsc::unbounded();
    let demo = std::env::args().any(|arg| arg == "--demo");
    if demo {
        runtime.spawn(demo::run(command_receiver, event_sender));
    } else {
        runtime.spawn(backend::run(http, covers.clone(), command_receiver, event_sender));
    }

    let covers = Arc::new(CoverClient { covers, runtime: runtime.handle().clone() });
    gpui_platform::application().with_assets(Assets).with_http_client(covers).run(move |cx| {
        input::bind_keys(cx);
        // Auf dem Mac gehören ⌘Q und der Eintrag zum Beenden in die Menüleiste.
        #[cfg(target_os = "macos")]
        {
            cx.on_action(|_: &Quit, cx| cx.quit());
            cx.bind_keys([gpui::KeyBinding::new("cmd-q", Quit, None)]);
            cx.set_menus([gpui::Menu::new("Groovify").items([gpui::MenuItem::action("Groovify beenden", Quit)])]);
        }
        cx.on_window_closed(|cx, _| {
            if cx.windows().is_empty() {
                cx.quit();
            }
        })
        .detach();
        let file = place::file(demo);
        let (display_id, bounds) = place::restore(&file, cx);
        let options = WindowOptions {
            display_id,
            window_bounds: Some(bounds),
            window_min_size: Some(size(px(place::MIN_WIDTH), px(place::MIN_HEIGHT))),
            titlebar: Some(TitlebarOptions {
                title: Some("Groovify".into()),
                appears_transparent: true,
                traffic_light_position: Some(gpui::point(px(16.), px(12.))),
            }),
            ..Default::default()
        };
        cx.open_window(options, move |window, cx| {
            cx.new(|cx| {
                place::remember(file, window, cx);
                ui::Root::new(commands, events, window, cx)
            })
        })
        .detach_and_log_err(cx);
        cx.activate(true);
    });
}
