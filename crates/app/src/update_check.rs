//! Signed background updates and the GPUI-facing updater state.

use std::{fs, path::PathBuf, sync::Arc, time::Duration};

use anyhow::{Context as _, Result};
use gpui::{App, AppContext as _, Context, Entity, Global, Task};
use semver::Version;
use settings::AppSettings;
use updater::{InstallKind, Installation, JOB_NAME, StagedUpdate, UpdateJob};

const POLL_INTERVAL: Duration = Duration::from_secs(60 * 60);

#[derive(Clone, Debug)]
pub enum UpdateStatus {
    Disabled(Arc<str>),
    Idle,
    Checking,
    UpToDate,
    Downloading {
        version: Version,
        received: u64,
        total: u64,
    },
    Ready {
        version: Version,
        release_notes_url: String,
    },
    Restarting,
    Error {
        stage: &'static str,
        message: Arc<str>,
        manual: bool,
    },
}

impl UpdateStatus {
    pub fn visible(&self) -> bool {
        matches!(
            self,
            Self::Downloading { .. }
                | Self::Ready { .. }
                | Self::Restarting
                | Self::Error { manual: true, .. }
        )
    }

    pub fn progress_percent(&self) -> Option<u64> {
        let Self::Downloading {
            received, total, ..
        } = self
        else {
            return None;
        };
        Some(received.saturating_mul(100).checked_div(*total)?.min(100))
    }
}

fn no_update_status(manual: bool) -> UpdateStatus {
    if manual {
        UpdateStatus::UpToDate
    } else {
        UpdateStatus::Idle
    }
}

fn initial_status(development_build: bool, kind: Option<InstallKind>) -> UpdateStatus {
    if cfg!(target_family = "wasm") {
        return UpdateStatus::Disabled("The browser version updates when the page reloads".into());
    }
    match (development_build, kind) {
        (true, _) => {
            UpdateStatus::Disabled("Development builds do not update automatically".into())
        }
        (false, Some(InstallKind::WindowsMsi)) => {
            UpdateStatus::Disabled("Updates are managed by your administrator".into())
        }
        (false, Some(InstallKind::WindowsStore)) => {
            UpdateStatus::Disabled("Updates are managed by the Microsoft Store".into())
        }
        (false, Some(_)) => UpdateStatus::Idle,
        (false, None) => {
            UpdateStatus::Disabled("This source or unmarked build updates manually".into())
        }
    }
}

pub struct AutoUpdater {
    status: UpdateStatus,
    installation: Option<Installation>,
    pending: bool,
    dismissed: bool,
    staged: Option<StagedUpdate>,
    _settings_sub: gpui::Subscription,
    poll_task: Option<Task<()>>,
}

struct GlobalUpdater(Entity<AutoUpdater>);
impl Global for GlobalUpdater {}

enum DownloadEvent {
    Found(Version),
    Progress { received: u64, total: u64 },
    Done(Result<Option<StagedUpdate>>),
}

impl AutoUpdater {
    fn new(cx: &mut Context<Self>) -> Self {
        let installation = updater::detect_installation().ok();
        let status = initial_status(
            cfg!(debug_assertions),
            installation
                .as_ref()
                .map(|installation| installation.marker.kind),
        );
        let _settings_sub = cx.observe_global::<AppSettings>(|this, cx| {
            if components::automatic_updates(cx) && matches!(this.status, UpdateStatus::Idle) {
                this.poll(false, cx);
            }
            cx.notify();
        });
        Self {
            status,
            installation,
            pending: false,
            dismissed: false,
            staged: None,
            _settings_sub,
            poll_task: None,
        }
    }

    pub fn get(cx: &App) -> Option<Entity<Self>> {
        cx.try_global::<GlobalUpdater>()
            .map(|global| global.0.clone())
    }

    pub fn status(&self) -> &UpdateStatus {
        &self.status
    }

    pub fn visible(&self) -> bool {
        !self.dismissed && self.status.visible()
    }

    pub fn dismiss(&mut self, cx: &mut Context<Self>) {
        self.dismissed = true;
        cx.notify();
    }

    pub fn poll(&mut self, manual: bool, cx: &mut Context<Self>) {
        if matches!(self.status, UpdateStatus::Disabled(_))
            || self.pending
            || matches!(
                self.status,
                UpdateStatus::Ready { .. } | UpdateStatus::Restarting
            )
            || (!manual && self.visible() && matches!(self.status, UpdateStatus::Error { .. }))
        {
            return;
        }
        let Some(installation) = self.installation.clone() else {
            if manual {
                self.status =
                    UpdateStatus::Disabled("This source or unmarked build updates manually".into());
                cx.notify();
            }
            return;
        };
        if !installation.marker.kind.self_managed() {
            return;
        }
        self.pending = true;
        self.dismissed = false;
        self.status = UpdateStatus::Checking;
        cx.notify();

        let current = Version::parse(env!("CARGO_PKG_VERSION")).expect("package version is SemVer");
        let source = components::source(cx);
        let channel = updater::ReleaseChannel::chosen(
            &settings::effective_text(updater::UPDATE_CHANNEL_KEY, cx),
            &current,
        );
        let (tx, rx) = async_channel::unbounded();
        cx.background_spawn(async move {
            let result = updater::fetch_and_stage(
                &source,
                &installation,
                &current,
                channel,
                |version| {
                    let _ = tx.try_send(DownloadEvent::Found(version));
                },
                |received, total| {
                    let _ = tx.try_send(DownloadEvent::Progress { received, total });
                },
            );
            let _ = tx.send(DownloadEvent::Done(result)).await;
        })
        .detach();

        cx.spawn(async move |this, cx| {
            while let Ok(event) = rx.recv().await {
                let done = matches!(event, DownloadEvent::Done(_));
                this.update(cx, |this, cx| match event {
                    DownloadEvent::Found(version) => {
                        this.status = UpdateStatus::Downloading {
                            version,
                            received: 0,
                            total: 1,
                        };
                        cx.notify();
                    }
                    DownloadEvent::Progress { received, total } => {
                        if let UpdateStatus::Downloading { version, .. } = &this.status {
                            this.status = UpdateStatus::Downloading {
                                version: version.clone(),
                                received,
                                total,
                            };
                            cx.notify();
                        }
                    }
                    DownloadEvent::Done(Ok(Some(staged))) => {
                        this.pending = false;
                        this.status = UpdateStatus::Ready {
                            version: staged.version.clone(),
                            release_notes_url: staged.release_notes_url.clone(),
                        };
                        this.staged = Some(staged);
                        cx.notify();
                    }
                    DownloadEvent::Done(Ok(None)) => {
                        this.pending = false;
                        this.status = no_update_status(manual);
                        cx.notify();
                    }
                    DownloadEvent::Done(Err(error)) => {
                        this.pending = false;
                        if manual {
                            this.status = UpdateStatus::Error {
                                stage: "update",
                                message: format!("{error:#}").into(),
                                manual: true,
                            };
                        } else {
                            log::info!("automatic update check failed: {error:#}");
                            this.status = UpdateStatus::Idle;
                        }
                        cx.notify();
                    }
                })
                .ok()?;
                if done {
                    break;
                }
            }
            Some(())
        })
        .detach();
    }

    pub fn fail_restart(&mut self, error: &anyhow::Error, cx: &mut Context<Self>) {
        self.status = UpdateStatus::Error {
            stage: "restart",
            message: format!("{error:#}").into(),
            manual: true,
        };
        cx.notify();
    }

    fn start_polling(&mut self, cx: &mut Context<Self>) {
        if matches!(self.status, UpdateStatus::Disabled(_)) {
            return;
        }
        if components::automatic_updates(cx) {
            self.poll(false, cx);
        }
        self.poll_task = Some(cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(POLL_INTERVAL).await;
                if this
                    .update(cx, |this, cx| {
                        if components::automatic_updates(cx) {
                            this.poll(false, cx);
                        }
                    })
                    .is_err()
                {
                    break;
                }
            }
        }));
    }
}

pub fn prepare_restart(cx: &mut App) -> Result<PathBuf> {
    let entity = AutoUpdater::get(cx).context("updater is unavailable")?;
    let (staged, installation) = {
        let updater = entity.read(cx);
        (
            updater
                .staged
                .clone()
                .context("no verified update is ready")?,
            updater
                .installation
                .clone()
                .context("installation is not managed")?,
        )
    };
    let updates = updater::updates_dir()?;
    let helper_source = helper_path(&installation);
    let helper_name = if cfg!(target_os = "windows") {
        "qrate-update-helper.exe"
    } else {
        "qrate-update-helper"
    };
    let helper = updates.join(staged.version.to_string()).join(helper_name);
    fs::create_dir_all(helper.parent().context("helper has no parent")?)?;
    fs::copy(&helper_source, &helper)
        .with_context(|| format!("copy update helper from {}", helper_source.display()))?;
    let job = UpdateJob {
        schema: 1,
        envelope: staged.envelope,
        artifact_path: staged.path,
        install_root: installation.root,
        executable: installation.executable,
        expected_current_version: installation.marker.packaged_version,
        target_version: staged.version,
    };
    updater::write_json_atomic(&updater::updates_dir()?.join(JOB_NAME), &job)?;
    entity.update(cx, |updater, cx| {
        updater.status = UpdateStatus::Restarting;
        cx.notify();
    });
    Ok(helper)
}

/// Runs `helper` once this process has exited. gpui's macOS restart would `open` it instead, and
/// `open` runs a bare executable inside a Terminal window.
#[cfg(target_os = "macos")]
pub fn spawn_after_exit(helper: &std::path::Path) -> Result<()> {
    use std::os::unix::process::CommandExt as _;

    std::process::Command::new("/bin/sh")
        .arg("-c")
        .arg(r#"while kill -0 "$0" 2>/dev/null; do sleep 0.1; done; exec "$1""#)
        .arg(std::process::id().to_string())
        .arg(helper)
        .process_group(0)
        .spawn()
        .context("start the update helper")?;
    Ok(())
}

fn helper_path(installation: &Installation) -> PathBuf {
    #[cfg(target_os = "windows")]
    return installation.root.join("qrate-update-helper.exe");
    #[cfg(target_os = "macos")]
    return installation
        .root
        .join("Contents/Helpers/qrate-update-helper");
    #[cfg(all(not(target_os = "windows"), not(target_os = "macos")))]
    return installation.root.join("qrate-update-helper");
}

pub fn init(cx: &mut App) {
    let failed_update = if cfg!(debug_assertions) {
        log::info!("automatic updates are disabled in development builds");
        None
    } else {
        let current = Version::parse(env!("CARGO_PKG_VERSION")).expect("package version is SemVer");
        match updater::mark_healthy(&current) {
            Ok(Some(receipt)) if receipt.status == updater::ReceiptStatus::Failed => {
                log::error!("previous update failed: {}", receipt.message);
                Some(receipt.message)
            }
            Err(error) => {
                log::warn!("could not finalize previous update: {error:#}");
                None
            }
            _ => None,
        }
    };
    let updater = cx.new(AutoUpdater::new);
    cx.set_global(GlobalUpdater(updater.clone()));
    updater.update(cx, |updater, cx| {
        if let Some(message) = failed_update {
            updater.status = UpdateStatus::Error {
                stage: "install",
                message: message.into(),
                manual: true,
            };
        }
        updater.start_polling(cx)
    });
}

pub fn check_now(cx: &mut App) {
    if let Some(updater) = AutoUpdater::get(cx) {
        updater.update(cx, |updater, cx| updater.poll(true, cx));
    }
}

#[cfg(test)]
mod tests {
    use semver::Version;
    use updater::InstallKind;

    use super::{UpdateStatus, initial_status, no_update_status};

    #[test]
    fn development_builds_ignore_packaged_install_markers() {
        assert!(matches!(
            initial_status(true, Some(InstallKind::WindowsNsis)),
            UpdateStatus::Disabled(reason)
                if reason.as_ref() == "Development builds do not update automatically"
        ));
    }

    #[test]
    fn no_update_is_only_visible_after_a_manual_check() {
        assert!(matches!(no_update_status(true), UpdateStatus::UpToDate));
        assert!(matches!(no_update_status(false), UpdateStatus::Idle));
    }

    #[test]
    fn signed_download_progress_is_bounded() {
        let status = UpdateStatus::Downloading {
            version: Version::new(1, 0, 0),
            received: 75,
            total: 100,
        };
        assert_eq!(status.progress_percent(), Some(75));

        let oversized = UpdateStatus::Downloading {
            version: Version::new(1, 0, 0),
            received: 101,
            total: 100,
        };
        assert_eq!(oversized.progress_percent(), Some(100));
    }
}
