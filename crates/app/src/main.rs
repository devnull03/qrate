#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use app::{Launch, assets, logging, open_target::OpenTarget, site};

fn main() {
    // First, so failures in GPUI platform construction and startup still reach the log file.
    logging::init();
    log::info!("site origin: {}", site::url("/"));
    let launch_args = std::env::args_os().skip(1).collect::<Vec<_>>();
    let onboarding_preview = cfg!(debug_assertions)
        && launch_args
            .iter()
            .any(|argument| argument == "--onboarding");
    let initial_target = launch_args
        .iter()
        .find_map(|argument| OpenTarget::parse(argument));
    let initial_request = match &initial_target {
        Some(OpenTarget::Plugin(link)) => Some(link.clone()),
        Some(OpenTarget::Project(path) | OpenTarget::Folder(path)) => std::path::absolute(path)
            .ok()
            .and_then(|path| url::Url::from_file_path(path).ok())
            .map(String::from),
        None => None,
    };
    let (url_sender, open_requests) = async_channel::unbounded();
    if !app::instance_handoff::start(initial_request.as_deref(), url_sender.clone()) {
        return;
    }
    let application = gpui_platform::application()
        .with_assets(assets::Assets(gpui_component_assets::Assets::new("")));
    #[cfg(target_os = "macos")]
    app::macos_services::register(url_sender.clone());
    application.on_open_urls(move |urls| {
        for url in urls {
            log::info!("received an open request from the operating system");
            let _ = url_sender.try_send(url);
        }
    });
    application.run(move |cx| {
        let launch = Launch {
            initial_target,
            onboarding_preview,
            open_requests,
        };
        app::launch(launch, cx)
    });
}

#[cfg(test)]
mod tests {
    /// `components::init` sweeps away every component folder without a receipt, including one a
    /// running qrate is installing into, so it must follow the single-instance hand-off. It must
    /// also come before anything that loads a component.
    #[test]
    fn components_are_swept_after_the_hand_off_and_before_any_tier_loads() {
        let main = include_str!("main.rs");
        let main = &main[..main.rfind("#[cfg(test)]").unwrap()];
        let lib = include_str!("lib.rs");
        let launch = &lib[lib.find("pub fn launch(").unwrap()..];
        assert!(
            main.find("instance_handoff::start(").unwrap() < main.find("app::launch(").unwrap()
        );
        let at = |call: &str| {
            launch
                .find(call)
                .unwrap_or_else(|| panic!("launch() no longer calls {call}"))
        };
        let init = at("components::init(cx)");
        assert_eq!(
            lib.matches("components::init(").count(),
            1,
            "once per process"
        );
        for later in ["preview::", "agent_runtime::init(", "plugin_host::reload("] {
            assert!(init < at(later), "{later} runs before the sweep");
        }
    }
}
