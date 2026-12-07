//! The browser entry point: the real app, launched into gpui's web platform. `scripts/web.sh`
//! builds and serves it; `docs/dev/web-support-plan.md` says what the browser cannot do yet.
#![cfg(target_family = "wasm")]

use std::borrow::Cow;

use gpui::ApplicationHandle;
use wasm_bindgen::prelude::*;

/// A tab has no system fonts to fall back on, so the UI face ships in the bundle.
const FONTS: [&[u8]; 2] = [
    include_bytes!("../fonts/IBMPlexSans-Regular.ttf"),
    include_bytes!("../fonts/IBMPlexSans-SemiBold.ttf"),
];

thread_local! {
    static APP: std::cell::OnceCell<ApplicationHandle> = const { std::cell::OnceCell::new() };
}

#[wasm_bindgen(start)]
pub fn start() {
    gpui_platform::web_init();
    // The browser never hands qrate a file to open, so nothing sends on this channel.
    let (_, open_requests) = async_channel::unbounded();
    // gpui-component fetches its icons from `<origin>/assets/icons`, and needs the origin spelled out.
    let origin = web_sys::window()
        .and_then(|window| window.location().origin().ok())
        .unwrap_or_default();
    let handle = gpui_platform::application()
        .with_assets(app::assets::Assets(gpui_component_assets::Assets::new(
            origin,
        )))
        .run_embedded(move |cx| {
            let fonts = FONTS.iter().map(|bytes| Cow::Borrowed(*bytes)).collect();
            if let Err(error) = cx.text_system().add_fonts(fonts) {
                log::error!("web: could not register the bundled fonts: {error:#}");
            }
            let launch = app::Launch {
                initial_target: None,
                onboarding_preview: false,
                open_requests,
            };
            app::launch(launch, cx);
        });
    APP.with(|app| app.set(handle).ok());
}
