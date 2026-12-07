use std::collections::HashMap;

use gpui::{AnyView, AnyWindowHandle, App, AppContext as _, Global, Window, WindowOptions};
use gpui_component::Root;

/// Generic focus-existing-or-open-new registry, keyed by a window-kind string
/// (e.g. "settings", "project-creation"), so each kind only ever has one live
/// window: a second request to open it focuses the existing instance instead
/// of spawning a duplicate.
///
/// A browser tab has exactly one window, which can never be reopened once closed, so on the web
/// every kind is a page of [`Stage`] inside that window and the frontmost one is shown.
#[derive(Clone, Default)]
pub struct WindowRegistry {
    handles: HashMap<&'static str, AnyWindowHandle>,
    #[cfg(target_family = "wasm")]
    stage: Option<gpui::Entity<Stage>>,
}

impl Global for WindowRegistry {}

impl WindowRegistry {
    /// If a live window is registered under `kind`, focus it and hand back its handle — the
    /// caller usually has something to say to the window it just raised. If the registered
    /// handle is stale (window already closed), clears it and returns `None` so the caller
    /// can open a fresh window.
    pub fn focus_or_clear(kind: &'static str, cx: &mut App) -> Option<AnyWindowHandle> {
        let handle = cx.global::<Self>().handles.get(kind).copied()?;
        #[cfg(target_family = "wasm")]
        if let Some(stage) = cx.global::<Self>().stage.clone() {
            stage.update(cx, |stage, cx| stage.raise(kind, cx));
        }
        if handle
            .update(cx, |_, window, _| window.activate_window())
            .is_ok()
        {
            return Some(handle);
        }
        cx.global_mut::<Self>().handles.remove(kind);
        None
    }

    /// Opens a window of `kind` around the view `build` returns, wrapped in a `Root`.
    pub fn open(
        kind: &'static str,
        options: WindowOptions,
        build: impl FnOnce(&mut Window, &mut App) -> AnyView + 'static,
        cx: &mut App,
    ) -> Option<AnyWindowHandle> {
        #[cfg(not(target_family = "wasm"))]
        let handle = cx
            .open_window(options, |window, cx| {
                let view = build(window, cx);
                cx.new(|cx| Root::new(view, window, cx))
            })
            .map(AnyWindowHandle::from);
        #[cfg(target_family = "wasm")]
        let handle = Stage::push(kind, options, build, cx);
        match handle {
            Ok(handle) => {
                cx.global_mut::<Self>().handles.insert(kind, handle);
                Some(handle)
            }
            Err(error) => {
                log::error!("could not open the {kind} window: {error:#}");
                None
            }
        }
    }

    /// Closes the window of `kind`, which is `window` everywhere but the web.
    pub fn close(kind: &'static str, window: &mut Window, cx: &mut App) {
        #[cfg(not(target_family = "wasm"))]
        {
            let _ = (kind, cx);
            window.remove_window();
        }
        #[cfg(target_family = "wasm")]
        {
            let _ = window;
            cx.global_mut::<Self>().handles.remove(kind);
            if let Some(stage) = cx.global::<Self>().stage.clone() {
                stage.update(cx, |stage, cx| stage.remove(kind, cx));
            }
        }
    }

    /// The view `open` was given for `kind`, if that window is open.
    pub fn view(kind: &'static str, cx: &App) -> Option<AnyView> {
        #[cfg(not(target_family = "wasm"))]
        let view = cx
            .global::<Self>()
            .handles
            .get(kind)?
            .downcast::<Root>()?
            .read(cx)
            .ok()
            .map(|root| root.view().clone());
        #[cfg(target_family = "wasm")]
        let view = cx.global::<Self>().stage.as_ref().and_then(|stage| {
            stage
                .read(cx)
                .pages
                .iter()
                .find(|(page, _)| *page == kind)
                .map(|(_, view)| view.clone())
        });
        view
    }
}

/// The browser's one window: every open kind, back to front.
#[cfg(target_family = "wasm")]
pub struct Stage {
    pages: Vec<(&'static str, AnyView)>,
}

#[cfg(target_family = "wasm")]
impl Stage {
    /// The page is built on the next effect cycle, because callers are usually inside an update of
    /// the very window it lands in, and gpui refuses to enter a window twice.
    fn push(
        kind: &'static str,
        options: WindowOptions,
        build: impl FnOnce(&mut Window, &mut App) -> AnyView + 'static,
        cx: &mut App,
    ) -> anyhow::Result<AnyWindowHandle> {
        let stage = match cx.global::<WindowRegistry>().stage.clone() {
            Some(stage) => stage,
            None => {
                let stage = cx.new(|_| Stage { pages: Vec::new() });
                let view = stage.clone();
                cx.open_window(options, |window, cx| {
                    cx.new(|cx| Root::new(view, window, cx))
                })?;
                cx.global_mut::<WindowRegistry>().stage = Some(stage.clone());
                stage
            }
        };
        let handle = cx
            .windows()
            .first()
            .copied()
            .ok_or_else(|| anyhow::anyhow!("the browser window is gone"))?;
        cx.defer(move |cx| {
            let built = handle.update(cx, |_, window, cx| {
                let view = build(window, cx);
                stage.update(cx, |stage, cx| {
                    stage.pages.retain(|(page, _)| *page != kind);
                    stage.pages.push((kind, view));
                    cx.notify();
                });
            });
            if let Err(error) = built {
                log::error!("could not show the {kind} page: {error:#}");
            }
        });
        Ok(handle)
    }

    fn raise(&mut self, kind: &'static str, cx: &mut gpui::Context<Self>) {
        if let Some(at) = self.pages.iter().position(|(page, _)| *page == kind) {
            let page = self.pages.remove(at);
            self.pages.push(page);
            cx.notify();
        }
    }

    fn remove(&mut self, kind: &'static str, cx: &mut gpui::Context<Self>) {
        self.pages.retain(|(page, _)| *page != kind);
        cx.notify();
    }
}

#[cfg(target_family = "wasm")]
impl gpui::Render for Stage {
    fn render(
        &mut self,
        _window: &mut Window,
        _cx: &mut gpui::Context<Self>,
    ) -> impl gpui::IntoElement {
        use gpui::{ParentElement as _, Styled as _};
        gpui::div()
            .size_full()
            .children(self.pages.last().map(|(_, view)| view.clone()))
    }
}
