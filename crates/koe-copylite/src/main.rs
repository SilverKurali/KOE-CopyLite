mod dbus_bridge;

use std::cell::{Cell, RefCell};
use std::ffi::OsString;
use std::path::PathBuf;
use std::process::ExitCode;
use std::rc::{Rc, Weak};
use std::sync::Arc;

use clap::Parser;
use gtk4::{gio, glib, prelude::*};
use koe_copylite_core::{
    ClipboardStore, ClipboardSuppressor, DEFAULT_MAX_UNPINNED, STANDALONE_BUS_NAME,
    compute_popup_position,
};
use koe_copylite_ui::{ClipboardPopupWindow, PopupCallbacks};
use libadwaita as adw;

use crate::dbus_bridge::{BridgeCommand, BridgeEvent, spawn_bridge_worker};

const POPUP_TITLE: &str = "KOE-CopyLite";

#[derive(Debug, Parser)]
#[command(name = "koe-copylite", version, about = "Standalone Wayland clipboard history popup")]
pub struct Cli {
    /// Start silently in the background without showing the popup
    #[arg(long, conflicts_with = "quit")]
    pub background: bool,

    /// Ask a running koe-copylite instance to quit cleanly
    #[arg(long, conflicts_with = "background")]
    pub quit: bool,
}

pub fn parse_cli<I, T>(args: I) -> Result<Cli, clap::Error>
where
    I: IntoIterator<Item = T>,
    T: Into<OsString> + Clone,
{
    Cli::try_parse_from(args)
}

fn resolve_data_dir() -> PathBuf {
    if let Some(xdg) = std::env::var_os("XDG_DATA_HOME").filter(|v| !v.is_empty()) {
        return PathBuf::from(xdg).join("koe-copylite");
    }
    let home = std::env::var_os("HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("."));
    home.join(".local/share/koe-copylite")
}

struct AppRuntime {
    store: Arc<ClipboardStore>,
    popup: Rc<ClipboardPopupWindow>,
    cmd_tx: tokio::sync::mpsc::UnboundedSender<BridgeCommand>,
    latest_show_token: Rc<Cell<u64>>,
    _hold_guard: gio::ApplicationHoldGuard,
}

impl AppRuntime {
    fn refresh_items(&self) {
        match self.store.list_grouped() {
            Ok(grouped) => self.popup.set_items(&grouped),
            Err(err) => tracing::warn!(error = %err, "failed to load clipboard history"),
        }
    }
}

fn resolve_exit_status(glib_exit: glib::ExitCode, startup_failed: bool) -> u8 {
    if !startup_failed && glib_exit == glib::ExitCode::SUCCESS {
        0
    } else {
        1
    }
}

fn main() -> ExitCode {
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| tracing_subscriber::EnvFilter::new("info")),
        )
        .init();

    let cli = match parse_cli(std::env::args_os()) {
        Ok(cli) => cli,
        Err(err) => {
            let _ = err.print();
            return if err.exit_code() == 0 {
                ExitCode::SUCCESS
            } else {
                ExitCode::FAILURE
            };
        }
    };

    let app = adw::Application::builder()
        .application_id(STANDALONE_BUS_NAME)
        .flags(gio::ApplicationFlags::default())
        .build();

    let runtime_slot: Rc<RefCell<Option<Rc<AppRuntime>>>> = Rc::new(RefCell::new(None));
    let suppress_initial_activate = Rc::new(Cell::new(cli.background));
    let startup_failed = Rc::new(Cell::new(false));

    {
        let runtime_slot = runtime_slot.clone();
        let quit_action = gio::SimpleAction::new("quit", None);
        let app_weak = app.downgrade();
        quit_action.connect_activate(move |_, _| {
            if let Some(rt) = runtime_slot.borrow().as_ref() {
                let _ = rt.cmd_tx.send(BridgeCommand::Shutdown);
                rt.popup.hide_popup();
            }
            if let Some(app) = app_weak.upgrade() {
                app.quit();
            }
        });
        app.add_action(&quit_action);
    }

    {
        let runtime_slot = runtime_slot.clone();
        let startup_failed = startup_failed.clone();
        app.connect_startup(move |app| {
            let data_dir = resolve_data_dir();
            let store = match ClipboardStore::open(&data_dir, DEFAULT_MAX_UNPINNED) {
                Ok(store) => Arc::new(store),
                Err(err) => {
                    tracing::error!(path = %data_dir.display(), error = %err, "failed to open clipboard store");
                    startup_failed.set(true);
                    app.quit();
                    return;
                }
            };

            let suppressor = ClipboardSuppressor::new();
            let (event_tx, event_rx) = async_channel::unbounded::<BridgeEvent>();
            let cmd_tx = spawn_bridge_worker(store.clone(), suppressor, event_tx);
            let latest_show_token = Rc::new(Cell::new(0u64));

            // Populate weak slot after ClipboardPopupWindow::new returns so no Rc cycle exists.
            let popup_weak_slot: Rc<RefCell<Option<Weak<ClipboardPopupWindow>>>> =
                Rc::new(RefCell::new(None));

            let callbacks = PopupCallbacks {
                on_activate: {
                    let store = store.clone();
                    let cmd_tx = cmd_tx.clone();
                    let popup_weak_slot = popup_weak_slot.clone();
                    Rc::new(move |id| {
                        let payload = match store.get_raw_payload(id) {
                            Ok(Some(payload)) => payload,
                            Ok(None) => return,
                            Err(err) => {
                                tracing::warn!(id, error = %err, "failed to read payload for activation");
                                return;
                            }
                        };
                        if let Some(popup) = popup_weak_slot.borrow().as_ref().and_then(Weak::upgrade) {
                            popup.hide_popup();
                        }
                        let _ = cmd_tx.send(BridgeCommand::ActivateAndPaste {
                            mime: payload.mime_type,
                            bytes: payload.bytes,
                        });
                    })
                },
                on_toggle_pin: {
                    let store = store.clone();
                    let popup_weak_slot = popup_weak_slot.clone();
                    Rc::new(move |id| {
                        if let Err(err) = store.toggle_pin(id) {
                            tracing::warn!(id, error = %err, "failed to toggle pin");
                            return;
                        }
                        if let Some(popup) = popup_weak_slot.borrow().as_ref().and_then(Weak::upgrade)
                            && let Ok(grouped) = store.list_grouped()
                        {
                            popup.set_items(&grouped);
                        }
                    })
                },
                on_delete: {
                    let store = store.clone();
                    let popup_weak_slot = popup_weak_slot.clone();
                    Rc::new(move |id| {
                        if let Err(err) = store.delete(id) {
                            tracing::warn!(id, error = %err, "failed to delete item");
                            return;
                        }
                        if let Some(popup) = popup_weak_slot.borrow().as_ref().and_then(Weak::upgrade)
                            && let Ok(grouped) = store.list_grouped()
                        {
                            popup.set_items(&grouped);
                        }
                    })
                },
                on_clear_unpinned: {
                    let store = store.clone();
                    let popup_weak_slot = popup_weak_slot.clone();
                    Rc::new(move || {
                        if let Err(err) = store.clear_unpinned() {
                            tracing::warn!(error = %err, "failed to clear unpinned items");
                            return;
                        }
                        if let Some(popup) = popup_weak_slot.borrow().as_ref().and_then(Weak::upgrade)
                            && let Ok(grouped) = store.list_grouped()
                        {
                            popup.set_items(&grouped);
                        }
                    })
                },
                on_dismiss: Rc::new(|| {}),
            };

            let popup = ClipboardPopupWindow::new(app, POPUP_TITLE, callbacks);
            *popup_weak_slot.borrow_mut() = Some(Rc::downgrade(&popup));

            let hold_guard = app.hold();
            let runtime = Rc::new(AppRuntime {
                store,
                popup,
                cmd_tx,
                latest_show_token,
                _hold_guard: hold_guard,
            });
            runtime.refresh_items();
            *runtime_slot.borrow_mut() = Some(runtime.clone());

            let rt_weak = Rc::downgrade(&runtime);
            glib::spawn_future_local(async move {
                while let Ok(event) = event_rx.recv().await {
                    let Some(rt) = rt_weak.upgrade() else {
                        break;
                    };
                    match event {
                        BridgeEvent::HistoryChanged => {
                            rt.refresh_items();
                        }
                        BridgeEvent::ToggleRequested { placement } => {
                            if rt.popup.is_visible() {
                                rt.popup.hide_popup();
                            } else {
                                rt.refresh_items();
                                let coords = compute_popup_position(placement);
                                let next_token = rt.latest_show_token.get().wrapping_add(1);
                                rt.latest_show_token.set(next_token);
                                let _ = rt.cmd_tx.send(BridgeCommand::PositionAndShow {
                                    x: coords.x,
                                    y: coords.y,
                                    show_token: next_token,
                                });
                            }
                        }
                        BridgeEvent::ShowPopupNow { show_token } => {
                            if show_token == rt.latest_show_token.get() {
                                rt.popup.show_popup();
                            }
                        }
                    }
                }
            });
        });
    }

    {
        let runtime_slot = runtime_slot.clone();
        let suppress_initial_activate = suppress_initial_activate.clone();
        app.connect_activate(move |_| {
            if suppress_initial_activate.replace(false) {
                return;
            }
            let Some(rt) = runtime_slot.borrow().as_ref().cloned() else {
                return;
            };
            if rt.popup.is_visible() {
                rt.popup.hide_popup();
            } else {
                rt.refresh_items();
                rt.popup.show_popup();
            }
        });
    }

    if let Err(err) = app.register(gio::Cancellable::NONE) {
        tracing::error!(error = %err, "failed to register GApplication");
        return ExitCode::FAILURE;
    }

    if cli.quit {
        if app.is_remote() {
            app.activate_action("quit", None);
            if let Some(conn) = app.dbus_connection() {
                let _ = conn.flush_sync(gio::Cancellable::NONE);
            }
        }
        return ExitCode::SUCCESS;
    }

    if cli.background && app.is_remote() {
        return ExitCode::SUCCESS;
    }

    let argv0 = std::env::args()
        .next()
        .unwrap_or_else(|| "koe-copylite".into());
    let exit_code = app.run_with_args(&[argv0]);
    if let Some(rt) = runtime_slot.borrow().as_ref() {
        let _ = rt.cmd_tx.send(BridgeCommand::Shutdown);
    }
    ExitCode::from(resolve_exit_status(exit_code, startup_failed.get()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cli_parses_default_background_and_quit() {
        let default = parse_cli(["koe-copylite"]).expect("default args should parse");
        assert!(!default.background);
        assert!(!default.quit);

        let bg = parse_cli(["koe-copylite", "--background"]).expect("--background should parse");
        assert!(bg.background);
        assert!(!bg.quit);

        let quit = parse_cli(["koe-copylite", "--quit"]).expect("--quit should parse");
        assert!(!quit.background);
        assert!(quit.quit);

        assert!(
            parse_cli(["koe-copylite", "--background", "--quit"]).is_err(),
            "--background and --quit must conflict"
        );
    }

    #[test]
    fn resolve_exit_status_returns_failure_when_startup_failed() {
        assert_eq!(resolve_exit_status(glib::ExitCode::SUCCESS, false), 0);
        assert_eq!(resolve_exit_status(glib::ExitCode::SUCCESS, true), 1);
        assert_eq!(resolve_exit_status(glib::ExitCode::FAILURE, false), 1);
        assert_eq!(resolve_exit_status(glib::ExitCode::FAILURE, true), 1);
    }
}
