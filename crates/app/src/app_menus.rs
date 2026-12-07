use gpui::*;
use window_wrapper::OpenBrowser;

use crate::actions::{
    NewProject, Save, ToggleBottomDock, ToggleLeftDock, ToggleProblemsPanel, ToggleRightDock,
};
use crate::export::{EXPORT_FORMATS, Export, PluginExport};
use crate::theming::{SwitchTheme, theme_choices};

// The Edit menu's items act on the grid, so they're the grid's actions — `table` declares and
// handles them, and this menu only names them.
use table::{
    Clear, CollapseAll, Copy, Cut, DeleteColumn, DeleteRow, DuplicateRow, ExpandAll, IndentRow,
    InsertColumnLeft, InsertColumnRight, InsertNote, InsertRowAbove, InsertRowBelow, OutdentRow,
    Paste, Redo, RenameColumn, Undo, UnfreezeColumns,
};

actions!(
    nav,
    [
        OpenProjects,
        OpenSettings,
        /// The same window as `OpenSettings`, opened on the Columns page — the Data menu promises
        /// a column surface, and landing on whatever page was last used does not keep that promise.
        OpenColumnSettings,
        /// Re-type the open project's columns from a column config file or Sheet.
        LoadColumnConfig,
        DiscoverPlugins,
        ManagePlugins,
        OpenPluginsFolder,
        ReloadPlugins,
        Quit,
        CopyDebugInfo,
        CopyBuildInfo,
        ReportBug,
        RequestFeature,
        ReportUxIssue,
        OpenLogsFolder,
        OpenAbout,
        /// What every greyed-out menu item below dispatches. Deliberately unhandled: the label is
        /// the promise, and the task named beside it is what makes the promise good.
        Planned
    ]
);

pub const REPO_URL: &str = "https://github.com/devnull03/qrate";

/// A menu item for a feature qrate doesn't have yet — greyed out, so the shape of the app is
/// visible before every part of it works. Each call site names the task that switches it on.
fn planned(name: &'static str) -> MenuItem {
    MenuItem::Action {
        name: name.into(),
        action: Box::new(Planned),
        os_action: None,
        checked: false,
        disabled: true,
    }
}

fn export_items(cx: &gpui::App) -> Vec<MenuItem> {
    let mut items: Vec<MenuItem> = EXPORT_FORMATS
        .iter()
        .map(|(format, label, _)| MenuItem::Action {
            name: (*label).into(),
            action: Box::new(Export { format: *format }),
            os_action: None,
            checked: false,
            disabled: false,
        })
        .collect();
    let plugin_exports = plugin_host::export_specs(cx);
    if !plugin_exports.is_empty() {
        items.push(MenuItem::Separator);
        items.extend(
            plugin_exports
                .into_iter()
                .map(|(plugin, export)| MenuItem::Action {
                    name: export.label,
                    action: Box::new(PluginExport {
                        plugin: plugin.to_string(),
                        export: export.id.to_string(),
                    }),
                    os_action: None,
                    checked: false,
                    disabled: false,
                }),
        );
    }
    items
}

/// Installs the menu bar. Called at startup and again once the theme registry has loaded, since
/// the Theme submenu lists what the registry holds — see `theming::on_themes_loaded`.
///
/// Both, not one: `set_menus` feeds the macOS system menu bar, `set_app_menus` feeds the
/// in-window `AppMenuBar` we draw on Windows and Linux.
pub fn install(cx: &mut gpui::App) {
    let mut menus = app_menus(cx);
    // macOS makes the first menu the application menu whatever it is named.
    if cfg!(target_os = "macos") {
        menus.insert(
            0,
            Menu {
                name: "qrate".into(),
                disabled: false,
                items: vec![
                    MenuItem::action("About qrate", OpenAbout),
                    MenuItem::Separator,
                    MenuItem::action("Settings…", OpenSettings),
                    MenuItem::Separator,
                    MenuItem::os_submenu("Services", SystemMenuType::Services),
                    MenuItem::Separator,
                    MenuItem::action("Quit qrate", Quit),
                ],
            },
        );
    }
    cx.set_menus(menus);
    let owned = app_menus(cx).into_iter().map(|menu| menu.owned()).collect();
    gpui_component::GlobalState::global_mut(cx).set_app_menus(owned);
}

fn app_menus(cx: &gpui::App) -> Vec<Menu> {
    let menus = vec![
        Menu {
            name: "File".into(),
            disabled: false,
            items: vec![
                MenuItem::action("New Project…", NewProject),
                MenuItem::Separator,
                MenuItem::action("Open Projects…", OpenProjects),
                MenuItem::action("Save", Save),
                MenuItem::Separator,
                MenuItem::action("Import Files or Folders…", table::ImportFiles),
                MenuItem::action("Import Spreadsheet…", table::ImportSpreadsheet),
                MenuItem::action("Relink Missing Files…", table::RelinkMissingFiles),
                MenuItem::submenu(Menu {
                    name: "Export".into(),
                    disabled: false,
                    items: export_items(cx),
                }),
                MenuItem::Separator,
                MenuItem::action("Settings", OpenSettings),
                MenuItem::Separator,
                MenuItem::action("Quit", Quit),
            ],
        },
        Menu {
            name: "Edit".into(),
            disabled: false,
            items: vec![
                MenuItem::action("Undo", Undo),
                MenuItem::action("Redo", Redo),
                MenuItem::Separator,
                MenuItem::action("Cut", Cut),
                MenuItem::action("Copy", Copy),
                MenuItem::action("Paste", Paste),
                MenuItem::action("Clear", Clear),
                MenuItem::Separator,
                MenuItem::action("Find in Table", table::Search),
                MenuItem::action("Replace in Table", table::Replace),
            ],
        },
        Menu {
            name: "Insert".into(),
            disabled: false,
            items: vec![
                // These act on the selection: the menu bar has no clicked target to go on.
                MenuItem::action("Row Above", InsertRowAbove),
                MenuItem::action("Row Below", InsertRowBelow),
                MenuItem::action("Duplicate Row", DuplicateRow),
                MenuItem::Separator,
                MenuItem::action("Column Left", InsertColumnLeft),
                MenuItem::action("Column Right", InsertColumnRight),
                MenuItem::Separator,
                MenuItem::action("Note…", InsertNote),
            ],
        },
        Menu {
            name: "View".into(),
            disabled: false,
            items: vec![
                MenuItem::submenu(Menu {
                    name: "Theme".into(),
                    disabled: false,
                    items: theme_choices(cx)
                        .into_iter()
                        .map(|name| {
                            let action = SwitchTheme {
                                name: name.to_string(),
                            };
                            MenuItem::action(name, action)
                        })
                        .collect(),
                }),
                MenuItem::Separator,
                MenuItem::action("Toggle Left Dock", ToggleLeftDock),
                MenuItem::action("Toggle Bottom Dock", ToggleBottomDock),
                MenuItem::action("Toggle Right Dock", ToggleRightDock),
                MenuItem::action("Toggle Problems Panel", ToggleProblemsPanel),
                MenuItem::Separator,
                MenuItem::action("Expand All Rows", ExpandAll),
                MenuItem::action("Collapse All Rows", CollapseAll),
                MenuItem::Separator,
                // Freezing *to* a column needs one to point at, which is the column header's
                // menu; only the release is a global command.
                MenuItem::action("Unfreeze All Columns", UnfreezeColumns),
                // ASNT-44: cells are single-line until the row height can follow the text.
                planned("Wrap Cell Text"),
                MenuItem::Separator,
                // Built from `ViewMode::ALL` so a new view appears here for free, in the same
                // order as the centre's switcher tabs and the Ctrl+N keys. Not `checked` — the
                // menus are built once at startup (`set_menus` in `main.rs`), so a tick would
                // freeze on whichever view was active then.
                MenuItem::submenu(Menu {
                    name: "Switch View".into(),
                    disabled: false,
                    items: workspace::ViewMode::ALL
                        .into_iter()
                        .map(|mode| MenuItem::action(mode.label(), workspace::ShowView { mode }))
                        .collect(),
                }),
            ],
        },
        Menu {
            name: "Data".into(),
            disabled: false,
            items: vec![
                MenuItem::action("Column Settings…", OpenColumnSettings),
                MenuItem::action("Load Column Config…", LoadColumnConfig),
                MenuItem::action("Rename Column…", RenameColumn),
                MenuItem::Separator,
                MenuItem::action("Indent Row", IndentRow),
                MenuItem::action("Outdent Row", OutdentRow),
                MenuItem::Separator,
                MenuItem::action("Delete Row", DeleteRow),
                MenuItem::action("Delete Column", DeleteColumn),
                MenuItem::Separator,
                // ASNT-79: fold several rows describing one item together, and split them back.
                planned("Merge Rows…"),
                planned("Explode Row…"),
            ],
        },
        Menu {
            name: "Plugins".into(),
            disabled: false,
            items: vec![
                MenuItem::action("Discover Plugins…", DiscoverPlugins),
                MenuItem::action("Manage Plugins…", ManagePlugins),
                MenuItem::Separator,
                MenuItem::action("Plugins Folder", OpenPluginsFolder),
                MenuItem::action("Reload Plugins", ReloadPlugins),
                MenuItem::Separator,
                // ASNT-73: the `ai` crate has the traits and a mock; no provider answers yet.
                planned("AI Review…"),
            ],
        },
        Menu {
            name: "Help".into(),
            disabled: false,
            items: vec![
                // Reopens the workspace's guide with its progress, or the launcher's welcome
                // when no project is open.
                MenuItem::action("Getting Started", onboarding::ShowGettingStarted),
                MenuItem::action(
                    "User Guide",
                    OpenBrowser {
                        url: format!("{REPO_URL}/blob/main/docs/index.md"),
                    },
                ),
                MenuItem::Separator,
                MenuItem::submenu(Menu {
                    name: "GitHub".into(),
                    disabled: false,
                    items: vec![
                        MenuItem::action(
                            "Repository",
                            OpenBrowser {
                                url: REPO_URL.into(),
                            },
                        ),
                        MenuItem::action(
                            "Issues",
                            OpenBrowser {
                                url: format!("{REPO_URL}/issues"),
                            },
                        ),
                        MenuItem::action(
                            "Pull Requests",
                            OpenBrowser {
                                url: format!("{REPO_URL}/pulls"),
                            },
                        ),
                    ],
                }),
                MenuItem::action(
                    "Releases",
                    OpenBrowser {
                        url: crate::site::url("/releases"),
                    },
                ),
                MenuItem::Separator,
                // Unit actions, not `OpenBrowser { url }`: this runs once at startup, while the
                // debug info those items carry changes with every project opened and plugin loaded.
                MenuItem::submenu(Menu {
                    name: "Copy Debug Info".into(),
                    disabled: false,
                    items: vec![
                        MenuItem::action("Full Report", CopyDebugInfo),
                        MenuItem::action("Build Info Only", CopyBuildInfo),
                    ],
                }),
                MenuItem::submenu(Menu {
                    name: "Send Feedback".into(),
                    disabled: false,
                    items: vec![
                        MenuItem::action("Report a Bug…", ReportBug),
                        MenuItem::action("Request a Feature…", RequestFeature),
                        MenuItem::action("Report a UI/UX Issue…", ReportUxIssue),
                    ],
                }),
                MenuItem::action("Open Logs Folder", OpenLogsFolder),
                MenuItem::Separator,
                MenuItem::action(format!("Version {}", env!("CARGO_PKG_VERSION")), OpenAbout),
            ],
        },
    ];
    #[cfg(target_family = "wasm")]
    let menus = without_desktop_items(menus);
    menus
}

/// A tab is closed by the browser, not by qrate, and has no folders to reveal.
#[cfg(target_family = "wasm")]
fn without_desktop_items(mut menus: Vec<Menu>) -> Vec<Menu> {
    let desktop = [Quit.name(), OpenPluginsFolder.name(), OpenLogsFolder.name()];
    for menu in &mut menus {
        menu.items.retain(|item| {
            !matches!(item, MenuItem::Action { action, .. } if desktop.contains(&action.name()))
        });
        if matches!(menu.items.last(), Some(MenuItem::Separator)) {
            menu.items.pop();
        }
    }
    menus
}
