//! Merkt sich, wo das Fenster zuletzt stand.

use std::{cell::RefCell, path::PathBuf, rc::Rc, time::Duration};

use gpui::{App, Bounds, Context, DisplayId, Pixels, Window, WindowBounds, point, px, size};
use serde::{Deserialize, Serialize};

const WIDTH: f32 = 1120.;
const HEIGHT: f32 = 760.;
pub const MIN_WIDTH: f32 = 680.;
pub const MIN_HEIGHT: f32 = 480.;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
struct Place {
    /// Kennung des Bildschirms. Sie bleibt über Neustarts gleich.
    display: Option<String>,
    x: f32,
    y: f32,
    width: f32,
    height: f32,
    maximized: bool,
}

impl Place {
    fn load(file: &Option<PathBuf>) -> Option<Self> {
        serde_json::from_slice(&std::fs::read(file.as_ref()?).ok()?).ok()
    }

    fn save(&self, file: &Option<PathBuf>) {
        let Some(file) = file else { return };
        if let (Some(folder), Ok(json)) = (file.parent(), serde_json::to_vec_pretty(self)) {
            let _ = std::fs::create_dir_all(folder);
            let _ = std::fs::write(file, json);
        }
    }

    /// Die gemerkte Stelle, solange ihre Mitte auf dem Bildschirm liegt.
    fn bounds(&self, screen: Bounds<Pixels>) -> Option<Bounds<Pixels>> {
        let bounds = Bounds {
            origin: point(px(self.x), px(self.y)),
            size: size(px(self.width.max(MIN_WIDTH)), px(self.height.max(MIN_HEIGHT))),
        };
        screen.contains(&bounds.center()).then_some(bounds)
    }
}

/// Der Demo-Modus lässt die Stelle des echten Fensters in Ruhe.
pub fn file(demo: bool) -> Option<PathBuf> {
    if demo {
        return Some(std::env::temp_dir().join("groovify-demo-window.json"));
    }
    Some(std::env::home_dir()?.join(".groovify").join("window.json"))
}

/// Wo sich das Fenster öffnet. Fehlt der Bildschirm inzwischen, dann mittig auf dem Hauptbildschirm.
pub fn restore(file: &Option<PathBuf>, cx: &App) -> (Option<DisplayId>, WindowBounds) {
    let place = Place::load(file);
    let display = place.as_ref().and_then(|place| {
        let name = place.display.as_ref()?;
        cx.displays().into_iter().find(|display| display.uuid().is_ok_and(|uuid| uuid.to_string() == *name))
    });
    let id = display.as_ref().map(|display| display.id());
    let bounds = place
        .as_ref()
        .and_then(|place| place.bounds(display?.visible_bounds()))
        .unwrap_or_else(|| Bounds::centered(id, size(px(WIDTH), px(HEIGHT)), cx));
    let maximized = place.is_some_and(|place| place.maximized);
    (id, if maximized { WindowBounds::Maximized(bounds) } else { WindowBounds::Windowed(bounds) })
}

/// `normal` passt genau zum Öffnen, nennt bei angedockten Fenstern aber die Stelle vor dem Andocken.
fn visible(normal: Bounds<Pixels>, mut now: Bounds<Pixels>) -> Bounds<Pixels> {
    let same = |a: Pixels, b: Pixels| (a - b).abs() < px(2.);
    if same(normal.origin.x, now.origin.x)
        && same(normal.size.width, now.size.width)
        && same(normal.size.height, now.size.height)
        && (normal.origin.y - now.origin.y).abs() < px(8.)
    {
        return normal;
    }
    if cfg!(windows) {
        // GPUI zieht beim Öffnen den halben unteren Rand ab, obwohl oben keiner ist.
        now.origin.y += px(4.);
    }
    now
}

fn current(window: &Window, cx: &App) -> Option<Place> {
    let (bounds, maximized) = match window.window_bounds() {
        WindowBounds::Windowed(normal) => (visible(normal, window.bounds()), false),
        WindowBounds::Maximized(bounds) => (bounds, true),
        // Nach dem Vollbild steht das Fenster wieder wie vorher.
        WindowBounds::Fullscreen(_) => return None,
    };
    let center = bounds.center();
    // Auf dem Mac zählen die Koordinaten je Bildschirm, unter Windows über alle hinweg. Dort nennt
    // `window.display` direkt nach einem Wechsel noch den alten.
    let under = cx.displays().into_iter().find(|display| display.bounds().contains(&center));
    let display = if cfg!(windows) && !maximized { under? } else { window.display(cx)? };
    let place = Place {
        display: display.uuid().ok().map(|uuid| uuid.to_string()),
        x: bounds.origin.x.into(),
        y: bounds.origin.y.into(),
        width: bounds.size.width.into(),
        height: bounds.size.height.into(),
        maximized,
    };
    // Minimierte Fenster liegen weit außerhalb.
    (maximized || display.bounds().contains(&center)).then_some(place)
}

/// Speichert jede neue Stelle, kurz nachdem das Fenster zur Ruhe kommt, und beim Beenden.
pub fn remember<T: 'static>(file: Option<PathBuf>, window: &mut Window, cx: &mut Context<T>) {
    let unsaved = Rc::new(RefCell::new(None::<Place>));
    let (path, pending) = (file.clone(), unsaved.clone());
    cx.observe_window_bounds(window, move |_, window, cx| {
        let Some(place) = current(window, cx) else { return };
        *pending.borrow_mut() = Some(place.clone());
        let (path, pending) = (path.clone(), pending.clone());
        cx.spawn(async move |_, cx| {
            cx.background_executor().timer(Duration::from_millis(400)).await;
            if pending.borrow().as_ref() == Some(&place) {
                place.save(&path);
                *pending.borrow_mut() = None;
            }
        })
        .detach();
    })
    .detach();
    let app: &App = cx;
    app.on_app_quit(move |_| {
        if let Some(place) = unsaved.borrow_mut().take() {
            place.save(&file);
        }
        async {}
    })
    .detach();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ignores_places_off_screen() {
        let screen = Bounds { origin: point(px(-1920.), px(0.)), size: size(px(1920.), px(1080.)) };
        let place = Place { display: None, x: -1800., y: 40., width: 900., height: 10., maximized: false };
        let bounds = place.bounds(screen).unwrap();
        assert_eq!((bounds.origin.x, bounds.size.height), (px(-1800.), px(MIN_HEIGHT)));
        assert_eq!(Place { x: 200., ..place }.bounds(screen), None);
    }
}
