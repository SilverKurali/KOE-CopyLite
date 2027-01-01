use std::sync::Arc;
use std::time::Duration;

use futures_util::StreamExt;
use koe_copylite_core::{
    BRIDGE_BUS_NAME, BRIDGE_INTERFACE, BRIDGE_OBJECT_PATH, ClipboardStore,
    ClipboardSuppressor, DEFAULT_SUPPRESSION_COOLDOWN, POPUP_HEIGHT, POPUP_WIDTH, PlacementInput,
    Rect, SENSITIVE_MIME_HINT,
};
#[cfg(test)]
use koe_copylite_core::{PopupCoords, compute_popup_position};
use tokio::sync::mpsc;
use zbus::fdo::DBusProxy;
use zbus::proxy::CacheProperties;

#[cfg(test)]
pub const BRIDGE_INTROSPECT_XML: &str = r#"
<node>
  <interface name="org.silverkurali.Koe.ClipboardBridge">
    <method name="GetClipboardFormats">
      <arg type="as" direction="out" name="mime_types"/>
    </method>
    <method name="ReadClipboard">
      <arg type="s" direction="in" name="mime"/>
      <arg type="ay" direction="out" name="bytes"/>
    </method>
    <method name="SetClipboard">
      <arg type="s" direction="in" name="mime"/>
      <arg type="ay" direction="in" name="bytes"/>
    </method>
    <method name="SetConfig">
      <arg type="b" direction="in" name="enabled"/>
      <arg type="b" direction="in" name="takeover_super_v"/>
      <arg type="b" direction="in" name="restore_on_disable"/>
    </method>
    <method name="RestoreSystemSuperV">
    </method>
    <method name="GetSuperVStatus">
      <arg type="b" direction="out" name="grabbed"/>
      <arg type="b" direction="out" name="taken_over_from_message_tray"/>
    </method>
    <method name="PositionPopup">
      <arg type="i" direction="in" name="x"/>
      <arg type="i" direction="in" name="y"/>
    </method>
    <method name="ActivatePreviousWindow">
      <arg type="b" direction="out" name="activated"/>
      <arg type="b" direction="out" name="is_terminal"/>
    </method>
    <method name="PasteToPrevious">
      <arg type="b" direction="in" name="is_terminal"/>
      <arg type="b" direction="out" name="scheduled"/>
    </method>
    <signal name="ClipboardChanged">
      <arg type="as" name="mime_types"/>
    </signal>
    <signal name="ToggleRequested">
      <arg type="i" name="focused_x"/>
      <arg type="i" name="focused_y"/>
      <arg type="i" name="focused_w"/>
      <arg type="i" name="focused_h"/>
      <arg type="b" name="has_focused"/>
      <arg type="i" name="ptr_x"/>
      <arg type="i" name="ptr_y"/>
      <arg type="i" name="wa_x"/>
      <arg type="i" name="wa_y"/>
      <arg type="i" name="wa_w"/>
      <arg type="i" name="wa_h"/>
    </signal>
  </interface>
</node>"#;

const IMAGE_MIME_PRIORITY: &[&str] = &["image/png", "image/jpeg", "image/webp", "image/bmp"];
const TEXT_MIME_PRIORITY: &[&str] = &["text/plain;charset=utf-8", "text/plain"];
const BRIDGE_CALL_TIMEOUT: Duration = Duration::from_millis(1500);
const RECONNECT_BACKOFF: Duration = Duration::from_secs(2);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PayloadKind {
    Image,
    Text,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ToggleSnapshot {
    pub focused_x: i32,
    pub focused_y: i32,
    pub focused_w: i32,
    pub focused_h: i32,
    pub has_focused: bool,
    pub ptr_x: i32,
    pub ptr_y: i32,
    pub wa_x: i32,
    pub wa_y: i32,
    pub wa_w: i32,
    pub wa_h: i32,
}

#[derive(Debug)]
pub enum BridgeCommand {
    PositionAndShow { x: i32, y: i32, show_token: u64 },
    ActivateAndPaste { mime: String, bytes: Vec<u8> },
    Shutdown,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BridgeEvent {
    HistoryChanged,
    ToggleRequested { placement: PlacementInput },
    ShowPopupNow { show_token: u64 },
}

pub fn has_sensitive_hint(mimes: &[String]) -> bool {
    mimes
        .iter()
        .any(|m| m.eq_ignore_ascii_case(SENSITIVE_MIME_HINT))
}

pub fn select_payload_mime(mimes: &[String]) -> Option<(String, PayloadKind)> {
    for target in IMAGE_MIME_PRIORITY {
        if let Some(found) = mimes.iter().find(|m| m.eq_ignore_ascii_case(target)) {
            return Some((found.clone(), PayloadKind::Image));
        }
    }
    for target in TEXT_MIME_PRIORITY {
        if let Some(found) = mimes.iter().find(|m| m.eq_ignore_ascii_case(target)) {
            return Some((found.clone(), PayloadKind::Text));
        }
    }
    None
}

pub fn placement_from_toggle(snapshot: ToggleSnapshot) -> PlacementInput {
    let focused_window = snapshot.has_focused.then_some(Rect {
        x: snapshot.focused_x,
        y: snapshot.focused_y,
        width: snapshot.focused_w,
        height: snapshot.focused_h,
    });
    PlacementInput {
        focused_window,
        pointer: (snapshot.ptr_x, snapshot.ptr_y),
        work_area: Rect {
            x: snapshot.wa_x,
            y: snapshot.wa_y,
            width: snapshot.wa_w,
            height: snapshot.wa_h,
        },
        popup_size: (POPUP_WIDTH, POPUP_HEIGHT),
    }
}

#[cfg(test)]
pub fn popup_coords_from_toggle(snapshot: ToggleSnapshot) -> PopupCoords {
    compute_popup_position(placement_from_toggle(snapshot))
}

pub fn spawn_bridge_worker(
    store: Arc<ClipboardStore>,
    suppressor: ClipboardSuppressor,
    event_tx: async_channel::Sender<BridgeEvent>,
) -> mpsc::UnboundedSender<BridgeCommand> {
    let (cmd_tx, cmd_rx) = mpsc::unbounded_channel();

    std::thread::Builder::new()
        .name("koe-copylite-dbus".into())
        .spawn(move || {
            let runtime = match tokio::runtime::Builder::new_multi_thread()
                .worker_threads(2)
                .enable_all()
                .build()
            {
                Ok(rt) => rt,
                Err(err) => {
                    tracing::error!(error = %err, "failed to create tokio runtime for D-Bus bridge");
                    return;
                }
            };
            runtime.block_on(run_bridge_loop(store, suppressor, event_tx, cmd_rx));
        })
        .expect("failed to spawn D-Bus bridge thread");

    cmd_tx
}

async fn run_bridge_loop(
    store: Arc<ClipboardStore>,
    suppressor: ClipboardSuppressor,
    event_tx: async_channel::Sender<BridgeEvent>,
    mut cmd_rx: mpsc::UnboundedReceiver<BridgeCommand>,
) {
    loop {
        let conn = match zbus::Connection::session().await {
            Ok(conn) => conn,
            Err(err) => {
                tracing::warn!(error = %err, "failed to connect to session D-Bus; retrying");
                if wait_or_handle_offline(&mut cmd_rx, &event_tx, RECONNECT_BACKOFF).await {
                    return;
                }
                continue;
            }
        };

        let dbus = match DBusProxy::new(&conn).await {
            Ok(proxy) => proxy,
            Err(err) => {
                tracing::warn!(error = %err, "failed to build DBusProxy; retrying");
                if wait_or_handle_offline(&mut cmd_rx, &event_tx, RECONNECT_BACKOFF).await {
                    return;
                }
                continue;
            }
        };

        let mut owner_changes = match dbus.receive_name_owner_changed().await {
            Ok(stream) => stream,
            Err(err) => {
                tracing::warn!(error = %err, "failed to subscribe to NameOwnerChanged; retrying");
                if wait_or_handle_offline(&mut cmd_rx, &event_tx, RECONNECT_BACKOFF).await {
                    return;
                }
                continue;
            }
        };

        let mut proxy: Option<zbus::Proxy<'_>> = None;
        let mut clipboard_stream = None;
        let mut toggle_stream = None;

        if attach_bridge_proxy(&conn, &mut proxy, &mut clipboard_stream, &mut toggle_stream).await {
            tracing::info!(bus = BRIDGE_BUS_NAME, "connected to GNOME Shell clipboard bridge");
        } else {
            tracing::info!(bus = BRIDGE_BUS_NAME, "waiting for GNOME Shell clipboard bridge");
        }

        loop {
            tokio::select! {
                cmd = cmd_rx.recv() => {
                    match cmd {
                        Some(BridgeCommand::Shutdown) | None => return,
                        Some(cmd) => handle_command(cmd, proxy.as_ref(), &suppressor, &event_tx).await,
                    }
                }
                owner = owner_changes.next() => {
                    let Some(signal) = owner else {
                        break;
                    };
                    let Ok(args) = signal.args() else {
                        continue;
                    };
                    if args.name().as_str() != BRIDGE_BUS_NAME {
                        continue;
                    }
                    if args.new_owner().is_some() {
                        tracing::info!(bus = BRIDGE_BUS_NAME, "bridge owner appeared; reattaching");
                        attach_bridge_proxy(&conn, &mut proxy, &mut clipboard_stream, &mut toggle_stream).await;
                    } else {
                        tracing::info!(bus = BRIDGE_BUS_NAME, "bridge owner vanished");
                        proxy = None;
                        clipboard_stream = None;
                        toggle_stream = None;
                    }
                }
                clip = next_optional_signal(&mut clipboard_stream) => {
                    match clip {
                        Some(msg) => {
                            if let Some(active_proxy) = proxy.as_ref() {
                                handle_clipboard_changed(
                                    active_proxy,
                                    &msg,
                                    &store,
                                    &suppressor,
                                    &event_tx,
                                ).await;
                            }
                        }
                        None => {
                            clipboard_stream = None;
                        }
                    }
                }
                tog = next_optional_signal(&mut toggle_stream) => {
                    match tog {
                        Some(msg) => handle_toggle_requested(&msg, &event_tx).await,
                        None => {
                            toggle_stream = None;
                        }
                    }
                }
            }
        }
    }
}

async fn attach_bridge_proxy<'a>(
    conn: &zbus::Connection,
    proxy_slot: &mut Option<zbus::Proxy<'a>>,
    clipboard_stream: &mut Option<zbus::proxy::SignalStream<'a>>,
    toggle_stream: &mut Option<zbus::proxy::SignalStream<'a>>,
) -> bool {
    let built = zbus::proxy::Builder::<'_, zbus::Proxy<'a>>::new(conn)
        .destination(BRIDGE_BUS_NAME)
        .and_then(|b| b.path(BRIDGE_OBJECT_PATH))
        .and_then(|b| b.interface(BRIDGE_INTERFACE));
    let Ok(builder) = built else {
        return false;
    };
    let Ok(proxy) = builder
        .cache_properties(CacheProperties::No)
        .build()
        .await
    else {
        return false;
    };

    let Ok(clip_sig) = proxy.receive_signal("ClipboardChanged").await else {
        return false;
    };
    let Ok(toggle_sig) = proxy.receive_signal("ToggleRequested").await else {
        return false;
    };

    *proxy_slot = Some(proxy);
    *clipboard_stream = Some(clip_sig);
    *toggle_stream = Some(toggle_sig);
    true
}

async fn wait_or_handle_offline(
    cmd_rx: &mut mpsc::UnboundedReceiver<BridgeCommand>,
    event_tx: &async_channel::Sender<BridgeEvent>,
    delay: Duration,
) -> bool {
    let sleep = tokio::time::sleep(delay);
    tokio::pin!(sleep);
    loop {
        tokio::select! {
            _ = &mut sleep => return false,
            cmd = cmd_rx.recv() => {
                match cmd {
                    Some(BridgeCommand::Shutdown) | None => return true,
                    Some(BridgeCommand::PositionAndShow { show_token, .. }) => {
                        let _ = event_tx.send(BridgeEvent::ShowPopupNow { show_token }).await;
                    }
                    Some(BridgeCommand::ActivateAndPaste { .. }) => {
                        tracing::warn!("clipboard bridge unavailable; cannot paste item");
                    }
                }
            }
        }
    }
}

async fn handle_command(
    cmd: BridgeCommand,
    proxy: Option<&zbus::Proxy<'_>>,
    suppressor: &ClipboardSuppressor,
    event_tx: &async_channel::Sender<BridgeEvent>,
) {
    match cmd {
        BridgeCommand::Shutdown => {}
        BridgeCommand::PositionAndShow { x, y, show_token } => {
            if let Some(proxy) = proxy {
                let res = tokio::time::timeout(
                    BRIDGE_CALL_TIMEOUT,
                    proxy.call::<_, _, ()>("PositionPopup", &(x, y)),
                )
                .await;
                if let Err(err) = res {
                    tracing::debug!(error = %err, "PositionPopup timed out");
                } else if let Ok(Err(err)) = res {
                    tracing::debug!(error = %err, "PositionPopup failed");
                }
            }
            let _ = event_tx.send(BridgeEvent::ShowPopupNow { show_token }).await;
        }
        BridgeCommand::ActivateAndPaste { mime, bytes } => {
            let Some(proxy) = proxy else {
                tracing::warn!("clipboard bridge unavailable; cannot copy/paste item");
                return;
            };
            let _guard = suppressor.begin_suppression(DEFAULT_SUPPRESSION_COOLDOWN);
            if let Err(err) = call_with_timeout::<_, ()>(proxy, "SetClipboard", &(mime, bytes)).await {
                tracing::warn!(error = %err, "SetClipboard failed");
                return;
            }
            let (activated, is_terminal): (bool, bool) =
                match call_with_timeout(proxy, "ActivatePreviousWindow", &()).await {
                    Ok(res) => res,
                    Err(err) => {
                        tracing::warn!(error = %err, "ActivatePreviousWindow failed");
                        return;
                    }
                };
            if activated
                && let Err(err) =
                    call_with_timeout::<_, bool>(proxy, "PasteToPrevious", &(is_terminal,)).await
            {
                tracing::warn!(error = %err, "PasteToPrevious failed");
            }
        }
    }
}

async fn call_with_timeout<B, R>(
    proxy: &zbus::Proxy<'_>,
    method: &str,
    body: &B,
) -> Result<R, String>
where
    B: serde::Serialize + zbus::zvariant::DynamicType,
    R: for<'de> serde::Deserialize<'de> + zbus::zvariant::Type,
{
    tokio::time::timeout(BRIDGE_CALL_TIMEOUT, proxy.call::<_, _, R>(method, body))
        .await
        .map_err(|_| format!("{method} timed out"))?
        .map_err(|err| err.to_string())
}

async fn handle_clipboard_changed(
    proxy: &zbus::Proxy<'_>,
    msg: &zbus::Message,
    store: &Arc<ClipboardStore>,
    suppressor: &ClipboardSuppressor,
    event_tx: &async_channel::Sender<BridgeEvent>,
) {
    if suppressor.is_suppressed() {
        return;
    }

    let Ok((mimes,)) = msg.body().deserialize::<(Vec<String>,)>() else {
        tracing::debug!("ignoring malformed ClipboardChanged signal");
        return;
    };

    if has_sensitive_hint(&mimes) {
        let hint_bytes: Vec<u8> = match call_with_timeout(
            proxy,
            "ReadClipboard",
            &(SENSITIVE_MIME_HINT,),
        )
        .await
        {
            Ok(bytes) => bytes,
            Err(err) => {
                tracing::debug!(error = %err, "failed to inspect sensitive MIME hint; skipping capture");
                return;
            }
        };
        if ClipboardStore::should_ignore_mimes(&[(SENSITIVE_MIME_HINT, hint_bytes.as_slice())]) {
            tracing::debug!("ignoring clipboard item marked sensitive by password manager hint");
            return;
        }
    }

    if suppressor.is_suppressed() {
        return;
    }

    let Some((mime, kind)) = select_payload_mime(&mimes) else {
        return;
    };

    let bytes: Vec<u8> = match call_with_timeout(proxy, "ReadClipboard", &(mime.as_str(),)).await {
        Ok(bytes) => bytes,
        Err(err) => {
            tracing::debug!(mime, error = %err, "ReadClipboard failed");
            return;
        }
    };

    if suppressor.is_suppressed() {
        return;
    }

    let inserted = match kind {
        PayloadKind::Image => store.insert_image(&bytes),
        PayloadKind::Text => match std::str::from_utf8(&bytes) {
            Ok(text) => store.insert_text(text),
            Err(err) => {
                tracing::debug!(mime, error = %err, "ignoring non-UTF-8 text clipboard payload");
                return;
            }
        },
    };

    match inserted {
        Ok(Some(_)) => {
            let _ = event_tx.send(BridgeEvent::HistoryChanged).await;
        }
        Ok(None) => {}
        Err(err) => {
            tracing::warn!(mime, error = %err, "failed to persist clipboard item");
        }
    }
}

async fn handle_toggle_requested(
    msg: &zbus::Message,
    event_tx: &async_channel::Sender<BridgeEvent>,
) {
    type ToggleArgs = (i32, i32, i32, i32, bool, i32, i32, i32, i32, i32, i32);
    let Ok((
        focused_x,
        focused_y,
        focused_w,
        focused_h,
        has_focused,
        ptr_x,
        ptr_y,
        wa_x,
        wa_y,
        wa_w,
        wa_h,
    )) = msg.body().deserialize::<ToggleArgs>()
    else {
        tracing::debug!("ignoring malformed ToggleRequested signal");
        return;
    };

    let snapshot = ToggleSnapshot {
        focused_x,
        focused_y,
        focused_w,
        focused_h,
        has_focused,
        ptr_x,
        ptr_y,
        wa_x,
        wa_y,
        wa_w,
        wa_h,
    };
    let placement = placement_from_toggle(snapshot);
    let _ = event_tx
        .send(BridgeEvent::ToggleRequested { placement })
        .await;
}

async fn next_optional_signal(
    stream: &mut Option<zbus::proxy::SignalStream<'_>>,
) -> Option<zbus::Message> {
    match stream {
        Some(active) => active.next().await,
        None => std::future::pending().await,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use koe_copylite_core::{
        toggle_message_tray_with_super_v, toggle_message_tray_without_super_v,
    };
    use std::path::PathBuf;

    fn extension_bridge_source() -> String {
        let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../packaging/gnome-extension/koe-copylite@silverkurali.org/clipboardBridge.js");
        std::fs::read_to_string(&path)
            .unwrap_or_else(|e| panic!("failed to read {}: {e}", path.display()))
    }

    #[test]
    fn introspect_xml_matches_clipboard_bridge_js_contract() {
        let js = extension_bridge_source();
        assert!(
            BRIDGE_INTROSPECT_XML.contains(&format!("name=\"{BRIDGE_INTERFACE}\"")),
            "XML missing interface {BRIDGE_INTERFACE}"
        );

        let expected_methods = [
            "GetClipboardFormats",
            "ReadClipboard",
            "SetClipboard",
            "SetConfig",
            "RestoreSystemSuperV",
            "GetSuperVStatus",
            "PositionPopup",
            "ActivatePreviousWindow",
            "PasteToPrevious",
        ];
        let expected_signals = ["ClipboardChanged", "ToggleRequested"];

        for method in expected_methods {
            let needle = format!("<method name=\"{method}\">");
            assert!(
                BRIDGE_INTROSPECT_XML.contains(&needle),
                "Rust XML missing method {method}"
            );
            assert!(
                js.contains(&needle),
                "clipboardBridge.js XML missing method {method}"
            );
        }

        for signal in expected_signals {
            let needle = format!("<signal name=\"{signal}\">");
            assert!(
                BRIDGE_INTROSPECT_XML.contains(&needle),
                "Rust XML missing signal {signal}"
            );
            assert!(
                js.contains(&needle),
                "clipboardBridge.js XML missing signal {signal}"
            );
        }

        assert!(js.contains("removeSuperVFromBindings"));
        assert!(js.contains("addSuperVToBindings"));
        assert!(js.contains("isTerminalWmClass"));

        // Verify normalized XML block (arguments, types, directions) matches clipboardBridge.js.
        let rust_iface = BRIDGE_INTROSPECT_XML
            .split_once("<method")
            .expect("rust xml methods")
            .1;
        let js_iface = js
            .split_once("<method")
            .expect("js xml methods")
            .1
            .split_once("</interface>")
            .expect("js xml end")
            .0;
        let rust_body = rust_iface
            .split_once("</interface>")
            .expect("rust xml end")
            .0;
        assert_eq!(rust_body.trim(), js_iface.trim());
    }

    #[test]
    fn super_v_toggle_list_helpers_remove_restore_and_are_idempotent() {
        let initial = vec!["<Super>v".to_string(), "<Super>m".to_string()];
        let removed = toggle_message_tray_without_super_v(&initial);
        assert_eq!(removed, vec!["<Super>m".to_string()]);
        assert_eq!(toggle_message_tray_without_super_v(&removed), removed);

        let restored = toggle_message_tray_with_super_v(&removed);
        assert_eq!(restored, vec!["<Super>v".to_string(), "<Super>m".to_string()]);
        assert_eq!(toggle_message_tray_with_super_v(&restored), restored);
    }

    #[test]
    fn sensitive_hint_detection_is_case_insensitive() {
        let mimes = vec![
            "text/plain".to_string(),
            SENSITIVE_MIME_HINT.to_ascii_lowercase(),
        ];
        assert!(has_sensitive_hint(&mimes));
        assert!(!has_sensitive_hint(&["text/plain".to_string()]));
    }

    #[test]
    fn mime_priority_prefers_png_then_other_images_then_utf8_text() {
        let mimes = vec![
            "text/plain".to_string(),
            "text/plain;charset=utf-8".to_string(),
            "image/bmp".to_string(),
            "image/jpeg".to_string(),
            "image/png".to_string(),
        ];
        assert_eq!(
            select_payload_mime(&mimes),
            Some(("image/png".to_string(), PayloadKind::Image))
        );

        let img_no_png = vec![
            "text/plain;charset=utf-8".to_string(),
            "image/webp".to_string(),
            "image/jpeg".to_string(),
        ];
        assert_eq!(
            select_payload_mime(&img_no_png),
            Some(("image/jpeg".to_string(), PayloadKind::Image))
        );

        let text_only = vec![
            "text/html".to_string(),
            "text/plain".to_string(),
            "text/plain;charset=utf-8".to_string(),
        ];
        assert_eq!(
            select_payload_mime(&text_only),
            Some(("text/plain;charset=utf-8".to_string(), PayloadKind::Text))
        );

        let fallback_text = vec!["text/plain".to_string()];
        assert_eq!(
            select_payload_mime(&fallback_text),
            Some(("text/plain".to_string(), PayloadKind::Text))
        );

        let unsupported = vec!["x-special/gnome-copied-files".to_string()];
        assert_eq!(select_payload_mime(&unsupported), None);
    }

    #[test]
    fn toggle_snapshot_converts_to_placement_input_and_coords() {
        let focused = ToggleSnapshot {
            focused_x: 100,
            focused_y: 80,
            focused_w: 800,
            focused_h: 600,
            has_focused: true,
            ptr_x: 420,
            ptr_y: 300,
            wa_x: 0,
            wa_y: 32,
            wa_w: 1920,
            wa_h: 1048,
        };
        let input = placement_from_toggle(focused);
        assert_eq!(
            input.focused_window,
            Some(Rect {
                x: 100,
                y: 80,
                width: 800,
                height: 600,
            })
        );
        assert_eq!(input.pointer, (420, 300));
        assert_eq!(input.popup_size, (POPUP_WIDTH, POPUP_HEIGHT));

        let coords = popup_coords_from_toggle(focused);
        assert!(coords.x >= 12 && coords.x + POPUP_WIDTH <= 1920 - 12);
        assert!(coords.y >= 44 && coords.y + POPUP_HEIGHT <= 32 + 1048 - 12);

        let unfocused = ToggleSnapshot {
            has_focused: false,
            ..focused
        };
        assert_eq!(placement_from_toggle(unfocused).focused_window, None);
    }
}
