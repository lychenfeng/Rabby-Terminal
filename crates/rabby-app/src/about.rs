use std::path::Path;

use gpui_kit::assets::IconName;
use gpui_kit::component::{
    alert::Alert,
    button::{Button, ButtonVariants},
    dialog::DialogFooter,
    h_flex,
    label::Label,
    v_flex, ActiveTheme, Disableable, Sizable, WindowExt,
};
use gpui_kit::{
    div, prelude::*, px, AnyElement, App, Context, Entity, IntoElement, ParentElement, Styled,
    Window,
};
use rabby_core::t;

use crate::updater::{self, AvailableUpdate, Updater};

/// State of the update section inside the About dialog.
#[derive(Debug, Clone, PartialEq, Eq)]
enum AboutUpdateState {
    Idle,
    Checking,
    UpToDate,
    Available(AvailableUpdate),
    Downloading { version: String },
    Notice(String),
    Error(String),
}

/// The result of a download-and-install attempt.
#[allow(dead_code)]
enum InstallOutcome {
    /// Windows: the installer was launched after a short delay; quit so it can replace the binary.
    LaunchedInstaller,
    /// macOS / Linux: the downloaded installer package was opened for the user.
    OpenedInstaller,
    /// No installer for this platform; the containing folder was opened instead.
    OpenedFolder,
}

enum InstallError {
    Download(String),
    Launch(String),
}

/// Entity backing the About dialog so background update work can notify it.
pub struct AboutView {
    update: AboutUpdateState,
}

impl AboutView {
    pub fn new() -> Self {
        Self {
            update: AboutUpdateState::Idle,
        }
    }

    fn check_updates(&mut self, cx: &mut Context<Self>) {
        if matches!(
            self.update,
            AboutUpdateState::Checking | AboutUpdateState::Downloading { .. }
        ) {
            return;
        }
        self.update = AboutUpdateState::Checking;
        cx.notify();

        let task = cx.background_spawn(async move { Updater::new().check_release() });
        cx.spawn(async move |this, cx| {
            let result = task.await;
            let _ = this.update(cx, |this, cx| {
                this.update = match result {
                    Ok(Some(update)) => AboutUpdateState::Available(update),
                    Ok(None) => AboutUpdateState::UpToDate,
                    Err(error) => {
                        AboutUpdateState::Error(t!("about.error.update", error = error).to_string())
                    }
                };
                cx.notify();
            });
        })
        .detach();
    }

    fn download_and_install(&mut self, cx: &mut Context<Self>) {
        let AboutUpdateState::Available(update) = self.update.clone() else {
            return;
        };
        let Some(asset) = updater::select_asset(&update.assets, updater::PLATFORM_ASSET_NAMES)
        else {
            self.update =
                AboutUpdateState::Error(t!("about.error.unsupported_platform").to_string());
            cx.notify();
            return;
        };
        self.update = AboutUpdateState::Downloading {
            version: update.version.clone(),
        };
        cx.notify();

        let task = cx.background_spawn(async move { download_and_launch_installer(&asset) });
        cx.spawn(async move |this, cx| {
            let result = task.await;
            let _ = this.update(cx, |this, cx| match result {
                Ok(InstallOutcome::LaunchedInstaller) => {
                    this.update =
                        AboutUpdateState::Notice(t!("about.notice.installer_started").to_string());
                    cx.notify();
                    cx.quit();
                }
                Ok(InstallOutcome::OpenedInstaller) => {
                    this.update =
                        AboutUpdateState::Notice(t!("about.notice.installer_opened").to_string());
                    cx.notify();
                }
                Ok(InstallOutcome::OpenedFolder) => {
                    this.update =
                        AboutUpdateState::Notice(t!("about.notice.folder_opened").to_string());
                    cx.notify();
                }
                Err(InstallError::Download(error)) => {
                    this.update = AboutUpdateState::Error(
                        t!("about.error.download", error = error).to_string(),
                    );
                    cx.notify();
                }
                Err(InstallError::Launch(error)) => {
                    this.update = AboutUpdateState::Error(
                        t!("about.error.install", error = error).to_string(),
                    );
                    cx.notify();
                }
            });
        })
        .detach();
    }
}

impl Default for AboutView {
    fn default() -> Self {
        Self::new()
    }
}

/// Open the About dialog: app info, repository link, and update checks.
pub fn open_about_dialog(about: Entity<AboutView>, window: &mut Window, cx: &mut App) {
    let updater = Updater::new();
    let repository_url = updater.repository_url();
    let repository_name = updater.repository_name();

    window.open_dialog(cx, move |dialog, _window, cx| {
        let state = about.read(cx).update.clone();
        let busy = matches!(
            state,
            AboutUpdateState::Checking | AboutUpdateState::Downloading { .. }
        );
        let check_about = about.clone();
        let download_about = about.clone();
        let repository_url = repository_url.clone();
        let repository_name = repository_name.clone();

        let info_card = v_flex()
            .gap_2()
            .p_3()
            .rounded(px(8.0))
            .border_1()
            .border_color(cx.theme().border)
            .child(
                h_flex()
                    .justify_between()
                    .items_center()
                    .gap_3()
                    .child(
                        Label::new(t!("about.repository"))
                            .text_xs()
                            .text_color(cx.theme().muted_foreground),
                    )
                    .child(
                        Button::new("about-repo-link")
                            .ghost()
                            .xsmall()
                            .icon(IconName::Github)
                            .label(repository_name)
                            .on_click(move |_, _, _| {
                                if let Err(error) = open_external_url(&repository_url) {
                                    tracing::warn!("Failed to open repository URL: {error}");
                                }
                            }),
                    ),
            )
            .child(
                h_flex()
                    .justify_between()
                    .items_center()
                    .gap_3()
                    .child(
                        Label::new(t!("about.license"))
                            .text_xs()
                            .text_color(cx.theme().muted_foreground),
                    )
                    .child(Label::new(t!("about.license_value")).text_xs()),
            )
            .child(
                h_flex()
                    .justify_between()
                    .items_center()
                    .gap_3()
                    .child(
                        Label::new(t!("about.author"))
                            .text_xs()
                            .text_color(cx.theme().muted_foreground),
                    )
                    .child(Label::new(t!("about.author_value")).text_xs()),
            );

        let update_section: AnyElement = match state {
            AboutUpdateState::Idle => Label::new(t!("about.update_hint"))
                .text_xs()
                .text_color(cx.theme().muted_foreground)
                .into_any_element(),
            AboutUpdateState::Checking => Label::new(t!("about.checking"))
                .text_xs()
                .text_color(cx.theme().muted_foreground)
                .into_any_element(),
            AboutUpdateState::UpToDate => {
                Alert::success("about-update-status", t!("about.up_to_date").to_string())
                    .into_any_element()
            }
            AboutUpdateState::Available(update) => v_flex()
                .gap_2()
                .child(Alert::info(
                    "about-update-status",
                    t!("about.update_available", version = update.version).to_string(),
                ))
                .child(
                    Button::new("about-download-install")
                        .label(t!("about.download_and_install"))
                        .primary()
                        .on_click(move |_, _, cx| {
                            download_about.update(cx, |this, cx| this.download_and_install(cx));
                        }),
                )
                .into_any_element(),
            AboutUpdateState::Downloading { version } => {
                Label::new(t!("about.downloading", version = version))
                    .text_xs()
                    .text_color(cx.theme().muted_foreground)
                    .into_any_element()
            }
            AboutUpdateState::Notice(message) => {
                Alert::success("about-update-status", message).into_any_element()
            }
            AboutUpdateState::Error(error) => {
                Alert::error("about-update-status", error).into_any_element()
            }
        };

        dialog
            .title(t!("about.title"))
            .w(px(440.0))
            .child(
                v_flex()
                    .gap_4()
                    .child(
                        h_flex()
                            .gap_3()
                            .items_center()
                            .child(crate::icons::app_logo(40.0))
                            .child(
                                v_flex()
                                    .gap_1()
                                    .child(
                                        div()
                                            .text_base()
                                            .font_weight(gpui_kit::FontWeight::BOLD)
                                            .child("Rabby Terminal"),
                                    )
                                    .child(
                                        Label::new(t!(
                                            "about.version",
                                            version = env!("RABBY_VERSION")
                                        ))
                                        .text_xs()
                                        .text_color(cx.theme().muted_foreground),
                                    ),
                            ),
                    )
                    .child(
                        v_flex()
                            .gap_1()
                            .child(Label::new(t!("about.description")).text_sm())
                            .child(
                                Label::new(t!("about.features"))
                                    .text_xs()
                                    .text_color(cx.theme().muted_foreground),
                            ),
                    )
                    .child(info_card)
                    .child(update_section),
            )
            .footer(
                DialogFooter::new()
                    .child(crate::dialog_ui::close_button(
                        t!("about.close"),
                        crate::dialog_ui::button_width(&[
                            t!("about.close"),
                            t!("about.check_updates"),
                        ]),
                    ))
                    .child(
                        Button::new("about-check-updates")
                            .w(crate::dialog_ui::button_width(&[
                                t!("about.close"),
                                t!("about.check_updates"),
                            ]))
                            .label(t!("about.check_updates"))
                            .primary()
                            .disabled(busy)
                            .on_click(move |_, _, cx| {
                                check_about.update(cx, |this, cx| this.check_updates(cx));
                            }),
                    ),
            )
    });
}

fn download_and_launch_installer(
    asset: &updater::UpdateAsset,
) -> Result<InstallOutcome, InstallError> {
    let dir = update_temp_dir();
    std::fs::create_dir_all(&dir).map_err(|error| InstallError::Download(error.to_string()))?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o700));
    }
    let path = dir.join(&asset.name);
    Updater::new()
        .download_asset(asset, &path)
        .map_err(InstallError::Download)?;
    launch_installer(&path, asset).map_err(InstallError::Launch)
}

fn update_temp_dir() -> std::path::PathBuf {
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|duration| duration.as_nanos())
        .unwrap_or_default();
    std::env::temp_dir().join(format!(
        "rabby-terminal-update-{}-{nanos}",
        std::process::id()
    ))
}

#[cfg(target_os = "windows")]
fn launch_installer(path: &Path, asset: &updater::UpdateAsset) -> Result<InstallOutcome, String> {
    use std::os::windows::process::CommandExt;

    const CREATE_NO_WINDOW: u32 = 0x0800_0000;

    if asset.name.to_ascii_lowercase().ends_with("-setup.exe") {
        let quoted = path.to_string_lossy().replace('"', "");
        // Wait briefly so this process can quit before the installer replaces the binary.
        // raw_arg keeps cmd.exe from seeing escaped inner quotes in the start command.
        let script =
            format!("/C ping -n 3 127.0.0.1 >nul & start \"\" \"{quoted}\" /SILENT /NORESTART");
        std::process::Command::new("cmd")
            .raw_arg(script)
            .creation_flags(CREATE_NO_WINDOW)
            .spawn()
            .map_err(|error| error.to_string())?;
        Ok(InstallOutcome::LaunchedInstaller)
    } else {
        open_folder(path)?;
        Ok(InstallOutcome::OpenedFolder)
    }
}

#[cfg(target_os = "macos")]
fn launch_installer(path: &Path, asset: &updater::UpdateAsset) -> Result<InstallOutcome, String> {
    if asset.name.to_ascii_lowercase().ends_with(".dmg") {
        std::process::Command::new("open")
            .arg(path)
            .spawn()
            .map_err(|error| error.to_string())?;
        Ok(InstallOutcome::OpenedInstaller)
    } else {
        open_folder(path)?;
        Ok(InstallOutcome::OpenedFolder)
    }
}

#[cfg(all(not(target_os = "windows"), not(target_os = "macos")))]
fn launch_installer(path: &Path, asset: &updater::UpdateAsset) -> Result<InstallOutcome, String> {
    if asset.name.to_ascii_lowercase().ends_with(".deb") {
        std::process::Command::new("xdg-open")
            .arg(path)
            .spawn()
            .map_err(|error| error.to_string())?;
        Ok(InstallOutcome::OpenedInstaller)
    } else {
        open_folder(path)?;
        Ok(InstallOutcome::OpenedFolder)
    }
}

fn open_folder(path: &Path) -> Result<(), String> {
    let folder = path.parent().unwrap_or(path);
    #[cfg(target_os = "windows")]
    let command = "explorer";
    #[cfg(target_os = "macos")]
    let command = "open";
    #[cfg(all(not(target_os = "windows"), not(target_os = "macos")))]
    let command = "xdg-open";
    std::process::Command::new(command)
        .arg(folder)
        .spawn()
        .map(|_| ())
        .map_err(|error| error.to_string())
}

fn open_external_url(url: &str) -> Result<(), String> {
    #[cfg(target_os = "windows")]
    {
        use std::os::windows::process::CommandExt;

        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        let escaped = url.replace('"', "");
        std::process::Command::new("cmd")
            .raw_arg(format!("/C start \"\" \"{escaped}\""))
            .creation_flags(CREATE_NO_WINDOW)
            .spawn()
            .map(|_| ())
            .map_err(|error| error.to_string())
    }
    #[cfg(target_os = "macos")]
    {
        std::process::Command::new("open")
            .arg(url)
            .spawn()
            .map(|_| ())
            .map_err(|error| error.to_string())
    }
    #[cfg(all(not(target_os = "windows"), not(target_os = "macos")))]
    {
        std::process::Command::new("xdg-open")
            .arg(url)
            .spawn()
            .map(|_| ())
            .map_err(|error| error.to_string())
    }
}
