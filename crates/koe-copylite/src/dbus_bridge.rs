use std::sync::Arc;
use std::thread::JoinHandle;
use std::time::Duration;

use futures_util::StreamExt;
#[cfg(test)]
use koe_copylite_core::PopupCoords;
use koe_copylite_core::{
    BRIDGE_BUS_NAME, BRIDGE_INTERFACE, BRIDGE_OBJECT_PATH, ClipboardStore, ClipboardSuppressor,
    DEFAULT_SUPPRESSION_COOLDOWN, POPUP_HEIGHT, POPUP_WIDTH, PlacementInput, PortalShortcutCmd,
    PortalShortcutEvent, Rect, SENSITIVE_MIME_HINT, STANDALONE_BUS_NAME, compute_popup_position,
    spawn_portal_shortcuts_task,
};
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
    </method>
    <method name="GetPlacementSnapshot">
      <arg type="i" direction="out" name="focused_x"/>
      <arg type="i" direction="out" name="focused_y"/>
      <arg type="i" direction="out" name="focused_w"/>
      <arg type="i" direction="out" name="focused_h"/>
      <arg type="b" direction="out" name="has_focused"/>
      <arg type="i" direction="out" name="ptr_x"/>
      <arg type="i" direction="out" name="ptr_y"/>
      <arg type="i" direction="out" name="wa_x"/>
      <arg type="i" direction="out" name="wa_y"/>
      <arg type="i" direction="out" name="wa_w"/>
      <arg type="i" direction="out" name="wa_h"/>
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
    <method name="ShowNativePopup">
      <arg type="i" direction="in" name="x"/>
      <arg type="i" direction="in" name="y"/>
      <arg type="s" direction="in" name="items_json"/>
    </method>
    <method name="HideNativePopup">
    </method>
    <method name="UpdateNativePopup">
      <arg type="s" direction="in" name="items_json"/>
    </method>
    <method name="IsNativePopupVisible">
      <arg type="b" direction="out" name="visible"/>
    </method>
    <signal name="ClipboardChanged">
      <arg type="as" name="mime_types"/>
    </signal>
    <signal name="PopupAction">
      <arg type="s" name="action"/>
      <arg type="x" name="item_id"/>
    </signal>
  </interface>
</node>"#;

const IMAGE_MIME_PRIORITY: &[&str] = &["image/png", "image/jpeg", "image/webp", "image/bmp"];
const TEXT_MIME_PRIORITY: &[&str] = &["text/plain;charset=utf-8", "text/plain"];
const BRIDGE_CALL_TIMEOUT: Duration = Duration::from_millis(1500);
const READ_CLIPBOARD_TIMEOUT: Duration = Duration::from_millis(4000);
const NATIVE_POPUP_TOGGLE_TIMEOUT: Duration = Duration::from_millis(1200);
const RECONNECT_BACKOFF: Duration = Duration::from_secs(2);
const PORTAL_SHUTDOWN_TIMEOUT: Duration = Duration::from_secs(3);

type PlacementSnapshotTuple = (i32, i32, i32, i32, bool, i32, i32, i32, i32, i32, i32);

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

impl ToggleSnapshot {
    pub fn from_tuple(t: PlacementSnapshotTuple) -> Self {
        Self {
            focused_x: t.0,
            focused_y: t.1,
            focused_w: t.2,
            focused_h: t.3,
            has_focused: t.4,
            ptr_x: t.5,
            ptr_y: t.6,
            wa_x: t.7,
            wa_y: t.8,
            wa_w: t.9,
            wa_h: t.10,
        }
    }
}

#[derive(Debug)]
pub enum BridgeCommand {
    ToggleNativeOrFallbackPopup { show_token: u64, items_json: String },
    UpdateNativePopup { items_json: String },
    OpenConfigureShortcut { parent_window: String },
    ActivateAndPaste { mime: String, bytes: Vec<u8> },
    Shutdown,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BridgeEvent {
    HistoryChanged,
    TogglePopupRequested,
    ShowPopupNow { show_token: u64 },
    PopupAction { action: String, item_id: i64 },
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
    portal_initial_enabled: bool,
) -> (mpsc::UnboundedSender<BridgeCommand>, JoinHandle<()>) {
    let (cmd_tx, cmd_rx) = mpsc::unbounded_channel();

    let handle = std::thread::Builder::new()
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
            runtime.block_on(run_bridge_loop(
                store,
                suppressor,
                event_tx,
                cmd_rx,
                portal_initial_enabled,
            ));
        })
        .expect("failed to spawn D-Bus bridge thread");

    (cmd_tx, handle)
}

async fn run_bridge_loop(
    store: Arc<ClipboardStore>,
    suppressor: ClipboardSuppressor,
    event_tx: async_channel::Sender<BridgeEvent>,
    mut cmd_rx: mpsc::UnboundedReceiver<BridgeCommand>,
    portal_initial_enabled: bool,
) {
    let (portal_cmd_tx, portal_cmd_rx) = mpsc::unbounded_channel();
    let (portal_event_tx, mut portal_event_rx) = mpsc::unbounded_channel();
    let portal_handle = spawn_portal_shortcuts_task(
        STANDALONE_BUS_NAME.to_string(),
        portal_initial_enabled,
        portal_cmd_rx,
        portal_event_tx,
    );

    run_bridge_session_loop(
        store,
        suppressor,
        &event_tx,
        &mut cmd_rx,
        &portal_cmd_tx,
        &mut portal_event_rx,
    )
    .await;

    let _ = portal_cmd_tx.send(PortalShortcutCmd::Shutdown);
    let _ = tokio::time::timeout(PORTAL_SHUTDOWN_TIMEOUT, portal_handle).await;
}

async fn run_bridge_session_loop(
    store: Arc<ClipboardStore>,
    suppressor: ClipboardSuppressor,
    event_tx: &async_channel::Sender<BridgeEvent>,
    cmd_rx: &mut mpsc::UnboundedReceiver<BridgeCommand>,
    portal_cmd_tx: &mpsc::UnboundedSender<PortalShortcutCmd>,
    portal_event_rx: &mut mpsc::UnboundedReceiver<PortalShortcutEvent>,
) {
    loop {
        let conn = match zbus::Connection::session().await {
            Ok(conn) => conn,
            Err(err) => {
                tracing::warn!(error = %err, "failed to connect to session D-Bus; retrying");
                if wait_or_handle_offline(
                    cmd_rx,
                    portal_cmd_tx,
                    portal_event_rx,
                    event_tx,
                    RECONNECT_BACKOFF,
                )
                .await
                {
                    return;
                }
                continue;
            }
        };

        let dbus = match DBusProxy::new(&conn).await {
            Ok(proxy) => proxy,
            Err(err) => {
                tracing::warn!(error = %err, "failed to build DBusProxy; retrying");
                if wait_or_handle_offline(
                    cmd_rx,
                    portal_cmd_tx,
                    portal_event_rx,
                    event_tx,
                    RECONNECT_BACKOFF,
                )
                .await
                {
                    return;
                }
                continue;
            }
        };

        let mut owner_changes = match dbus.receive_name_owner_changed().await {
            Ok(stream) => stream,
            Err(err) => {
                tracing::warn!(error = %err, "failed to subscribe to NameOwnerChanged; retrying");
                if wait_or_handle_offline(
                    cmd_rx,
                    portal_cmd_tx,
                    portal_event_rx,
                    event_tx,
                    RECONNECT_BACKOFF,
                )
                .await
                {
                    return;
                }
                continue;
            }
        };

        let mut proxy: Option<zbus::Proxy<'_>> = None;
        let mut clipboard_stream = None;
        let mut popup_action_stream = None;

        let has_owner = match zbus::names::BusName::try_from(BRIDGE_BUS_NAME) {
            Ok(name) => dbus.name_has_owner(name).await.unwrap_or(false),
            Err(_) => false,
        };
        if has_owner
            && attach_bridge_proxy(
                &conn,
                &mut proxy,
                &mut clipboard_stream,
                &mut popup_action_stream,
            )
            .await
        {
            tracing::info!(bus = BRIDGE_BUS_NAME, "connected to GNOME Shell clipboard bridge");
        } else {
            tracing::info!(bus = BRIDGE_BUS_NAME, "waiting for GNOME Shell clipboard bridge");
        }

        loop {
            tokio::select! {
                cmd = cmd_rx.recv() => {
                    match cmd {
                        Some(BridgeCommand::Shutdown) | None => return,
                        Some(cmd) => handle_command(
                            cmd,
                            proxy.as_ref(),
                            popup_action_stream.is_some(),
                            &suppressor,
                            portal_cmd_tx,
                            event_tx,
                        ).await,
                    }
                }
                portal_ev = portal_event_rx.recv() => {
                    if let Some(ev) = portal_ev {
                        handle_portal_event(ev, event_tx).await;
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
                        attach_bridge_proxy(
                            &conn,
                            &mut proxy,
                            &mut clipboard_stream,
                            &mut popup_action_stream,
                        )
                        .await;
                    } else {
                        tracing::info!(bus = BRIDGE_BUS_NAME, "bridge owner vanished");
                        proxy = None;
                        clipboard_stream = None;
                        popup_action_stream = None;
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
                                    event_tx,
                                ).await;
                            }
                        }
                        None => {
                            clipboard_stream = None;
                        }
                    }
                }
                popup_act = next_optional_signal(&mut popup_action_stream) => {
                    match popup_act {
                        Some(msg) => {
                            handle_popup_action_signal(&msg, event_tx).await;
                        }
                        None => {
                            tracing::warn!(
                                "PopupAction signal stream ended; disabling native popup until bridge reattaches"
                            );
                            popup_action_stream = None;
                        }
                    }
                }
            }
        }
    }
}

async fn handle_portal_event(
    event: PortalShortcutEvent,
    event_tx: &async_channel::Sender<BridgeEvent>,
) {
    match event {
        PortalShortcutEvent::Activated => {
            let _ = event_tx.send(BridgeEvent::TogglePopupRequested).await;
        }
        PortalShortcutEvent::StateChanged(state) => {
            tracing::info!(
                available = state.available,
                session_active = state.session_active,
                registered = state.registered,
                trigger = ?state.trigger_description,
                error = ?state.error,
                "GlobalShortcuts portal state updated"
            );
        }
        PortalShortcutEvent::ConfigureFailed(err) => {
            tracing::warn!(error = %err, "failed to configure GlobalShortcuts trigger");
        }
    }
}

async fn attach_bridge_proxy<'a>(
    conn: &zbus::Connection,
    proxy_slot: &mut Option<zbus::Proxy<'a>>,
    clipboard_stream: &mut Option<zbus::proxy::SignalStream<'a>>,
    popup_action_stream: &mut Option<zbus::proxy::SignalStream<'a>>,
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
    let action_sig = match proxy.receive_signal("PopupAction").await {
        Ok(sig) => Some(sig),
        Err(err) => {
            tracing::warn!(
                error = %err,
                "failed to subscribe to PopupAction signal; disabling native popup until reattach"
            );
            None
        }
    };

    *proxy_slot = Some(proxy);
    *clipboard_stream = Some(clip_sig);
    *popup_action_stream = action_sig;
    true
}

async fn handle_popup_action_signal(
    msg: &zbus::Message,
    event_tx: &async_channel::Sender<BridgeEvent>,
) {
    let Ok((action, item_id)) = msg.body().deserialize::<(String, i64)>() else {
        tracing::debug!("ignoring malformed PopupAction signal");
        return;
    };
    let _ = event_tx
        .send(BridgeEvent::PopupAction { action, item_id })
        .await;
}

async fn wait_or_handle_offline(
    cmd_rx: &mut mpsc::UnboundedReceiver<BridgeCommand>,
    portal_cmd_tx: &mpsc::UnboundedSender<PortalShortcutCmd>,
    portal_event_rx: &mut mpsc::UnboundedReceiver<PortalShortcutEvent>,
    event_tx: &async_channel::Sender<BridgeEvent>,
    delay: Duration,
) -> bool {
    let sleep = tokio::time::sleep(delay);
    tokio::pin!(sleep);
    loop {
        tokio::select! {
            _ = &mut sleep => return false,
            portal_ev = portal_event_rx.recv() => {
                if let Some(ev) = portal_ev {
                    handle_portal_event(ev, event_tx).await;
                }
            }
            cmd = cmd_rx.recv() => {
                match cmd {
                    Some(BridgeCommand::Shutdown) | None => return true,
                    Some(BridgeCommand::ToggleNativeOrFallbackPopup { show_token, .. }) => {
                        let _ = event_tx.send(BridgeEvent::ShowPopupNow { show_token }).await;
                    }
                    Some(BridgeCommand::UpdateNativePopup { .. }) => {}
                    Some(BridgeCommand::OpenConfigureShortcut { parent_window }) => {
                        let _ = portal_cmd_tx.send(PortalShortcutCmd::OpenConfigure { parent_window });
                    }
                    Some(BridgeCommand::ActivateAndPaste { .. }) => {
                        tracing::warn!("clipboard bridge unavailable; cannot paste item");
                    }
                }
            }
        }
    }
}

async fn fallback_position_and_show(
    proxy: &zbus::Proxy<'_>,
    show_token: u64,
    snapshot: Option<PlacementSnapshotTuple>,
    event_tx: &async_channel::Sender<BridgeEvent>,
) {
    let snapshot_tuple = match snapshot {
        Some(t) => Some(t),
        None => match call_with_timeout::<_, PlacementSnapshotTuple>(
            proxy,
            "GetPlacementSnapshot",
            &(),
        )
        .await
        {
            Ok(t) => Some(t),
            Err(err) => {
                tracing::debug!(error = %err, "GetPlacementSnapshot failed");
                None
            }
        },
    };
    if let Some(tuple) = snapshot_tuple {
        let coords = compute_popup_position(placement_from_toggle(
            ToggleSnapshot::from_tuple(tuple),
        ));
        if let Err(err) =
            call_with_timeout::<_, ()>(proxy, "PositionPopup", &(coords.x, coords.y)).await
        {
            tracing::debug!(error = %err, "PositionPopup failed");
        }
    }
    let _ = event_tx.send(BridgeEvent::ShowPopupNow { show_token }).await;
}

async fn toggle_native_popup_with<VisFut, HideFut, SnapFut, ShowFut>(
    has_proxy: bool,
    has_popup_action_stream: bool,
    items_json: String,
    is_visible: impl FnOnce() -> VisFut,
    hide_popup: impl FnOnce() -> HideFut,
    fetch_snapshot: impl FnOnce() -> SnapFut,
    show_popup: impl FnOnce(i32, i32, String) -> ShowFut,
) -> Result<bool, String>
where
    VisFut: std::future::Future<Output = Result<bool, String>>,
    HideFut: std::future::Future<Output = Result<(), String>>,
    SnapFut: std::future::Future<Output = Result<PlacementSnapshotTuple, String>>,
    ShowFut: std::future::Future<Output = Result<(), String>>,
{
    if !has_proxy || !has_popup_action_stream {
        return Ok(false);
    }
    tokio::time::timeout(NATIVE_POPUP_TOGGLE_TIMEOUT, async move {
        if is_visible().await? {
            hide_popup().await?;
            return Ok(true);
        }
        let snapshot_tuple = fetch_snapshot().await?;
        let coords = compute_popup_position(placement_from_toggle(ToggleSnapshot::from_tuple(
            snapshot_tuple,
        )));
        show_popup(coords.x, coords.y, items_json).await?;
        Ok(true)
    })
    .await
    .map_err(|_| "ToggleNativePopup timed out".to_string())?
}

async fn handle_command(
    cmd: BridgeCommand,
    proxy: Option<&zbus::Proxy<'_>>,
    has_popup_action_stream: bool,
    suppressor: &ClipboardSuppressor,
    portal_cmd_tx: &mpsc::UnboundedSender<PortalShortcutCmd>,
    event_tx: &async_channel::Sender<BridgeEvent>,
) {
    match cmd {
        BridgeCommand::Shutdown => {}
        BridgeCommand::ToggleNativeOrFallbackPopup {
            show_token,
            items_json,
        } => {
            let Some(proxy) = proxy else {
                let _ = event_tx.send(BridgeEvent::ShowPopupNow { show_token }).await;
                return;
            };
            let res = toggle_native_popup_with(
                true,
                has_popup_action_stream,
                items_json,
                || call_with_timeout::<_, bool>(proxy, "IsNativePopupVisible", &()),
                || call_with_timeout::<_, ()>(proxy, "HideNativePopup", &()),
                || call_with_timeout::<_, PlacementSnapshotTuple>(
                    proxy,
                    "GetPlacementSnapshot",
                    &(),
                ),
                |x, y, json| async move {
                    call_with_timeout::<_, ()>(proxy, "ShowNativePopup", &(x, y, json)).await
                },
            )
            .await;
            match res {
                Ok(true) => {}
                Ok(false) => {
                    tracing::debug!(
                        "PopupAction signal stream unavailable; falling back to GTK4 popup"
                    );
                    if tokio::time::timeout(
                        NATIVE_POPUP_TOGGLE_TIMEOUT,
                        fallback_position_and_show(proxy, show_token, None, event_tx),
                    )
                    .await
                    .is_err()
                    {
                        tracing::debug!("fallback_position_and_show timed out; showing GTK4 popup");
                        let _ = event_tx.send(BridgeEvent::ShowPopupNow { show_token }).await;
                    }
                }
                Err(err) => {
                    tracing::debug!(error = %err, "ToggleNativePopup failed; falling back to GTK4 popup");
                    let _ = event_tx.send(BridgeEvent::ShowPopupNow { show_token }).await;
                }
            }
        }
        BridgeCommand::UpdateNativePopup { items_json } => {
            if let Some(proxy) = proxy
                && let Err(err) =
                    call_with_timeout::<_, ()>(proxy, "UpdateNativePopup", &(items_json,)).await
            {
                tracing::debug!(error = %err, "UpdateNativePopup failed");
            }
        }
        BridgeCommand::OpenConfigureShortcut { parent_window } => {
            let _ = portal_cmd_tx.send(PortalShortcutCmd::OpenConfigure { parent_window });
        }
        BridgeCommand::ActivateAndPaste { mime, bytes } => {
            let Some(proxy) = proxy else {
                tracing::warn!("clipboard bridge unavailable; cannot copy/paste item");
                return;
            };
            let _guard = suppressor.begin_suppression(DEFAULT_SUPPRESSION_COOLDOWN);
            if let Err(err) = call_with_timeout::<_, ()>(proxy, "SetClipboard", &(mime, bytes)).await
            {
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
    call_with_custom_timeout(proxy, method, body, BRIDGE_CALL_TIMEOUT).await
}

async fn call_with_custom_timeout<B, R>(
    proxy: &zbus::Proxy<'_>,
    method: &str,
    body: &B,
    timeout: Duration,
) -> Result<R, String>
where
    B: serde::Serialize + zbus::zvariant::DynamicType,
    R: for<'de> serde::Deserialize<'de> + zbus::zvariant::Type,
{
    tokio::time::timeout(timeout, proxy.call::<_, _, R>(method, body))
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

    let bytes: Vec<u8> = match call_with_custom_timeout(
        proxy,
        "ReadClipboard",
        &(mime.as_str(),),
        READ_CLIPBOARD_TIMEOUT,
    )
    .await
    {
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
        PayloadKind::Image => {
            let store = Arc::clone(store);
            let suppressor = suppressor.clone();
            match tokio::task::spawn_blocking(move || {
                if suppressor.is_suppressed() {
                    return Ok(None);
                }
                store.insert_image(&bytes)
            })
            .await
            {
                Ok(res) => res,
                Err(err) => {
                    tracing::warn!(mime, error = %err, "clipboard image persistence task failed");
                    return;
                }
            }
        }
        PayloadKind::Text => match String::from_utf8(bytes) {
            Ok(text) => {
                if suppressor.is_text_suppressed(&text) {
                    tracing::debug!("ignoring text clipboard payload suppressed by content hash");
                    return;
                }
                let store = Arc::clone(store);
                let suppressor = suppressor.clone();
                match tokio::task::spawn_blocking(move || {
                    if suppressor.is_suppressed() || suppressor.is_text_suppressed(&text) {
                        return Ok(None);
                    }
                    store.insert_text(&text)
                })
                .await
                {
                    Ok(res) => res,
                    Err(err) => {
                        tracing::warn!(mime, error = %err, "clipboard text persistence task failed");
                        return;
                    }
                }
            }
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
    use std::path::PathBuf;

    fn extension_file_source(file_name: &str) -> String {
        let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../packaging/gnome-extension/koe-copylite@silverkurali.org")
            .join(file_name);
        std::fs::read_to_string(&path)
            .unwrap_or_else(|e| panic!("failed to read {}: {e}", path.display()))
    }

    fn extension_bridge_source() -> String {
        extension_file_source("clipboardBridge.js")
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
            "GetPlacementSnapshot",
            "PositionPopup",
            "ActivatePreviousWindow",
            "PasteToPrevious",
            "ShowNativePopup",
            "HideNativePopup",
            "UpdateNativePopup",
            "IsNativePopupVisible",
        ];
        let expected_signals = ["ClipboardChanged", "PopupAction"];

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

        for removed in [
            "RestoreSystemSuperV",
            "GetSuperVStatus",
            "ToggleRequested",
            "takeover_super_v",
            "restore_on_disable",
            "grab_accelerator",
            "ungrab_accelerator",
            "allowKeybinding",
            "toggle-message-tray",
            "org.gnome.shell.keybindings",
        ] {
            assert!(
                !js.contains(removed),
                "clipboardBridge.js must not contain legacy shortcut hack {removed}"
            );
            assert!(
                !BRIDGE_INTROSPECT_XML.contains(removed),
                "Rust XML must not contain legacy shortcut hack {removed}"
            );
        }

        assert!(js.contains("isTerminalWmClass"));
        assert!(js.contains("getPlacementSnapshot"));

        // Verify normalized XML block (arguments, types, directions) matches clipboardBridge.js.
        let rust_body = BRIDGE_INTROSPECT_XML
            .split_once("<method")
            .expect("rust xml methods")
            .1
            .split_once("</interface>")
            .expect("rust xml end")
            .0;
        let js_body = js
            .split_once("<method")
            .expect("js xml methods")
            .1
            .split_once("</interface>")
            .expect("js xml end")
            .0;
        assert_eq!(rust_body.trim(), js_body.trim());
    }

    #[test]
    fn gnome_shell_51_extension_invariants_hold() {
        let popup_js = extension_file_source("clipboardPopup.js");
        let bridge_js = extension_bridge_source();
        let ext_js = extension_file_source("extension.js");
        let css = extension_file_source("stylesheet.css");

        for (name, src) in [
            ("clipboardPopup.js", &popup_js),
            ("clipboardBridge.js", &bridge_js),
            ("extension.js", &ext_js),
        ] {
            assert!(
                !src.contains("vertical: true"),
                "{name} must use orientation: Clutter.Orientation.VERTICAL instead of vertical: true"
            );
            assert!(
                !src.contains("async disable(") && !src.contains("async destroy("),
                "{name} must keep disable()/destroy() strictly synchronous"
            );
        }

        assert!(
            popup_js.contains("Shell.ActionMode.POPUP"),
            "clipboardPopup.js must use Shell.ActionMode.POPUP modal grab"
        );
        assert!(
            !popup_js.contains("global.stage.connect("),
            "clipboardPopup.js must NOT attach modal events to global.stage (Mutter routes grab events only to the grabbed container)"
        );
        assert!(
            popup_js.contains("Clutter.ClickGesture"),
            "clipboardPopup.js must attach Clutter.ClickGesture to the grabbed container for outside click/touch dismissal"
        );
        assert!(
            popup_js.contains("Clutter.KeyController"),
            "clipboardPopup.js must attach Clutter.KeyController to the grabbed container on GNOME Shell 51"
        );
        assert!(
            popup_js.contains("St.SystemColorScheme.PREFER_DARK"),
            "clipboardPopup.js must treat DEFAULT and PREFER_LIGHT consistently by checking !== PREFER_DARK"
        );
        assert!(
            popup_js.contains("scale_factor"),
            "clipboardPopup.js must account for HiDPI scale_factor when clamping work area"
        );
        assert!(
            popup_js.contains("Main.overview.connect('showing'"),
            "clipboardPopup.js must dismiss when GNOME Overview opens"
        );
        assert!(
            !popup_js.contains("new Gio.BytesIcon("),
            "clipboardPopup.js must use Gio.BytesIcon.new(...) instead of positional new Gio.BytesIcon(...) which yields null bytes in GJS"
        );
        assert!(
            popup_js.contains("Gio.BytesIcon.new("),
            "clipboardPopup.js must construct inline SVG icons via Gio.BytesIcon.new(...)"
        );
        assert!(
            popup_js.contains("Main.inputMethod") && popup_js.contains("_detachCaretObservers"),
            "clipboardPopup.js must anchor near active text caret and detach observers synchronously on destroy"
        );
        assert!(
            popup_js.contains("style_class: 'koe-clip-card-body',\n            x_expand: true,\n            y_expand: false,"),
            "clipboardPopup.js cards must keep y_expand: false so short lists stay compact instead of stretching vertically"
        );
        assert!(
            popup_js.contains("EASE_OUT_QUAD")
                && popup_js.contains("EASE_IN_QUAD")
                && popup_js.contains("translation_y"),
            "clipboardPopup.js must animate enter and exit with capsule-matched easing and subtle slide"
        );
        assert!(
            css.contains("width: 356px;") && css.contains("height: 420px;"),
            "stylesheet.css must keep fixed Style B 356x420 popup dimensions across empty and non-empty states"
        );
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
        let focused = ToggleSnapshot::from_tuple((100, 80, 800, 600, true, 420, 300, 0, 32, 1920, 1048));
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

    #[tokio::test]
    async fn toggle_native_popup_with_guards_stream_and_times_out() {
        let missing_stream = toggle_native_popup_with(
            true,
            false,
            "{}".to_string(),
            || async { panic!("must not query without PopupAction stream") },
            || async { panic!("must not hide without PopupAction stream") },
            || async { panic!("must not snapshot without PopupAction stream") },
            |_, _, _| async { panic!("must not show without PopupAction stream") },
        )
        .await;
        assert_eq!(missing_stream, Ok(false));

        let timed_out = toggle_native_popup_with(
            true,
            true,
            "{}".to_string(),
            || async {
                tokio::time::sleep(NATIVE_POPUP_TOGGLE_TIMEOUT + Duration::from_millis(100)).await;
                Ok(false)
            },
            || async { Ok(()) },
            || async { Ok((0, 0, 0, 0, false, 0, 0, 0, 0, 1920, 1080)) },
            |_, _, _| async { Ok(()) },
        )
        .await;
        assert_eq!(timed_out, Err("ToggleNativePopup timed out".to_string()));
    }
}
