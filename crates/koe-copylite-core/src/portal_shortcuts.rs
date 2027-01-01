use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use futures_util::StreamExt;
use tokio::sync::mpsc;
use tokio::task::JoinHandle;
use zbus::proxy::CacheProperties;
use zbus::zvariant::{ObjectPath, OwnedObjectPath, OwnedValue, Str, Value};

pub const CLIPBOARD_SHORTCUT_ID: &str = "toggle_clipboard";
pub const CLIPBOARD_SHORTCUT_DESCRIPTION: &str = "打开或隐藏历史剪贴板";
pub const CLIPBOARD_PREFERRED_TRIGGER: &str = "LOGO+v";

const PORTAL_BUS_NAME: &str = "org.freedesktop.portal.Desktop";
const PORTAL_OBJECT_PATH: &str = "/org/freedesktop/portal/desktop";
const HOST_REGISTRY_INTERFACE: &str = "org.freedesktop.host.portal.Registry";
const GLOBAL_SHORTCUTS_INTERFACE: &str = "org.freedesktop.portal.GlobalShortcuts";
const PORTAL_REQUEST_INTERFACE: &str = "org.freedesktop.portal.Request";
const PORTAL_SESSION_INTERFACE: &str = "org.freedesktop.portal.Session";

const CONTROL_CALL_TIMEOUT: Duration = Duration::from_secs(10);
const INTERACTIVE_REQUEST_TIMEOUT: Duration = Duration::from_secs(120);

type ShortcutEntry = (String, HashMap<String, OwnedValue>);

static TOKEN_SEQ: AtomicU64 = AtomicU64::new(1);

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct PortalShortcutState {
    pub session_active: bool,
    pub registered: bool,
    pub trigger_description: Option<String>,
    pub available: bool,
    pub error: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PortalShortcutCmd {
    SetEnabled {
        enabled: bool,
        prompt_bind_if_unregistered: bool,
    },
    OpenConfigure {
        parent_window: String,
    },
    Shutdown,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PortalShortcutEvent {
    Activated,
    StateChanged(PortalShortcutState),
    ConfigureFailed(String),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ConfigureAction {
    Bind,
    Configure,
}

pub fn sanitize_bus_unique_name(unique_name: &str) -> String {
    unique_name
        .strip_prefix(':')
        .unwrap_or(unique_name)
        .replace('.', "_")
}

pub fn portal_request_path(unique_name: &str, token: &str) -> String {
    format!(
        "/org/freedesktop/portal/desktop/request/{}/{}",
        sanitize_bus_unique_name(unique_name),
        token
    )
}

pub fn parse_shortcut_list(shortcuts: &[ShortcutEntry], target_id: &str) -> (bool, Option<String>) {
    let Some((_, props)) = shortcuts.iter().find(|(id, _)| id == target_id) else {
        return (false, None);
    };
    let trigger = props
        .get("trigger_description")
        .and_then(|v| v.downcast_ref::<Str<'_>>().ok())
        .map(|s| s.as_str().trim().to_string())
        .filter(|s| !s.is_empty());
    (true, trigger)
}

pub fn decide_configure_action(registered: bool, portal_version: u32) -> ConfigureAction {
    if !registered || portal_version < 2 {
        ConfigureAction::Bind
    } else {
        ConfigureAction::Configure
    }
}

fn next_token(prefix: &str) -> String {
    let seq = TOKEN_SEQ.fetch_add(1, Ordering::Relaxed);
    format!("{prefix}_{}_{seq}", std::process::id())
}

fn is_benign_register_error(err: &zbus::Error) -> bool {
    let msg = err.to_string().to_ascii_lowercase();
    msg.contains("alreadyassociated")
        || msg.contains("already associated")
        || msg.contains("serviceunknown")
        || msg.contains("unknownmethod")
        || msg.contains("unknowninterface")
        || msg.contains("unknownobject")
}

fn is_unknown_method_error(err: &zbus::Error) -> bool {
    let msg = err.to_string().to_ascii_lowercase();
    msg.contains("unknownmethod") || msg.contains("unknown method")
}

fn extract_session_handle(results: &HashMap<String, OwnedValue>) -> Result<OwnedObjectPath, String> {
    let value = results
        .get("session_handle")
        .ok_or_else(|| "portal CreateSession response missing session_handle".to_string())?;
    if let Ok(path) = value.downcast_ref::<ObjectPath<'_>>() {
        return OwnedObjectPath::try_from(path.as_str())
            .map_err(|e| format!("invalid session_handle path: {e}"));
    }
    if let Ok(s) = value.downcast_ref::<Str<'_>>() {
        return OwnedObjectPath::try_from(s.as_str())
            .map_err(|e| format!("invalid session_handle string: {e}"));
    }
    Err(format!(
        "unexpected session_handle value signature: {}",
        value.value_signature()
    ))
}

fn extract_shortcuts(results: &HashMap<String, OwnedValue>) -> Vec<ShortcutEntry> {
    let Some(value) = results.get("shortcuts") else {
        return Vec::new();
    };
    value
        .try_clone()
        .ok()
        .and_then(|cloned| Vec::<ShortcutEntry>::try_from(cloned).ok())
        .unwrap_or_default()
}

pub fn spawn_portal_shortcuts_task(
    app_id: String,
    initial_enabled: bool,
    cmd_rx: mpsc::UnboundedReceiver<PortalShortcutCmd>,
    event_tx: mpsc::UnboundedSender<PortalShortcutEvent>,
) -> JoinHandle<()> {
    tokio::spawn(async move {
        run_portal_shortcuts_loop(app_id, initial_enabled, cmd_rx, event_tx).await;
    })
}

struct PortalContext {
    conn: zbus::Connection,
    proxy: zbus::Proxy<'static>,
    unique_name: String,
    portal_version: u32,
    session_handle: Option<OwnedObjectPath>,
    state: PortalShortcutState,
}

impl PortalContext {
    async fn connect(app_id: &str) -> Result<Self, String> {
        // Fresh dedicated session connection so no prior portal call freezes app_id to "".
        let conn = zbus::connection::Builder::session()
            .map_err(|e| format!("failed to build session D-Bus client: {e}"))?
            .build()
            .await
            .map_err(|e| format!("failed to connect dedicated session D-Bus: {e}"))?;

        let unique_name = conn
            .unique_name()
            .map(|n| n.as_str().to_string())
            .ok_or_else(|| "dedicated session D-Bus connection has no unique name".to_string())?;

        register_host_app_id(&conn, app_id).await;

        let proxy = zbus::proxy::Builder::<zbus::Proxy<'static>>::new(&conn)
            .destination(PORTAL_BUS_NAME)
            .and_then(|b| b.path(PORTAL_OBJECT_PATH))
            .and_then(|b| b.interface(GLOBAL_SHORTCUTS_INTERFACE))
            .map_err(|e| format!("failed to configure GlobalShortcuts proxy: {e}"))?
            .cache_properties(CacheProperties::No)
            .build()
            .await
            .map_err(|e| format!("failed to create GlobalShortcuts proxy: {e}"))?;

        let portal_version = tokio::time::timeout(
            CONTROL_CALL_TIMEOUT,
            proxy.get_property::<u32>("version"),
        )
        .await
        .ok()
        .and_then(Result::ok)
        .unwrap_or(1);

        Ok(Self {
            conn,
            proxy,
            unique_name,
            portal_version,
            session_handle: None,
            state: PortalShortcutState {
                session_active: false,
                registered: false,
                trigger_description: None,
                available: true,
                error: None,
            },
        })
    }

    async fn subscribe_request(
        &self,
        token: &str,
    ) -> Result<zbus::proxy::SignalStream<'static>, String> {
        let req_path = portal_request_path(&self.unique_name, token);
        let req_proxy = zbus::proxy::Builder::<zbus::Proxy<'static>>::new(&self.conn)
            .destination(PORTAL_BUS_NAME)
            .and_then(|b| b.path(req_path.as_str()))
            .and_then(|b| b.interface(PORTAL_REQUEST_INTERFACE))
            .map_err(|e| format!("failed to configure Request proxy at {req_path}: {e}"))?
            .cache_properties(CacheProperties::No)
            .build()
            .await
            .map_err(|e| format!("failed to build Request proxy at {req_path}: {e}"))?;

        req_proxy
            .receive_signal("Response")
            .await
            .map_err(|e| format!("failed to subscribe to Request::Response at {req_path}: {e}"))
    }

    async fn wait_response(
        mut stream: zbus::proxy::SignalStream<'static>,
        expected_path: &str,
        returned_path: OwnedObjectPath,
        timeout: Duration,
        label: &str,
    ) -> Result<(u32, HashMap<String, OwnedValue>), String> {
        if returned_path.as_str() != expected_path {
            tracing::debug!(
                expected = expected_path,
                actual = returned_path.as_str(),
                method = label,
                "portal returned unexpected request handle path"
            );
        }
        let msg = tokio::time::timeout(timeout, stream.next())
            .await
            .map_err(|_| format!("{label} Request::Response timed out"))?
            .ok_or_else(|| format!("{label} Request::Response stream closed"))?;

        msg.body()
            .deserialize::<(u32, HashMap<String, OwnedValue>)>()
            .map_err(|e| format!("malformed {label} Request::Response: {e}"))
    }

    async fn ensure_session(&mut self) -> Result<OwnedObjectPath, String> {
        if let Some(handle) = self.session_handle.clone() {
            return Ok(handle);
        }

        let handle_token = next_token("koe_create");
        let session_token = next_token("koe_session");
        let req_path = portal_request_path(&self.unique_name, &handle_token);
        let response_stream = self.subscribe_request(&handle_token).await?;

        let mut options: HashMap<&str, Value<'_>> = HashMap::new();
        options.insert("handle_token", Value::from(handle_token.as_str()));
        options.insert("session_handle_token", Value::from(session_token.as_str()));

        let returned = tokio::time::timeout(
            CONTROL_CALL_TIMEOUT,
            self.proxy
                .call::<_, _, OwnedObjectPath>("CreateSession", &(options,)),
        )
        .await
        .map_err(|_| "CreateSession timed out".to_string())?
        .map_err(|e| format!("CreateSession failed: {e}"))?;

        let (code, results) = Self::wait_response(
            response_stream,
            &req_path,
            returned,
            CONTROL_CALL_TIMEOUT,
            "CreateSession",
        )
        .await?;

        if code != 0 {
            return Err(format!("CreateSession rejected by portal (response={code})"));
        }

        let handle = extract_session_handle(&results)?;
        self.session_handle = Some(handle.clone());
        self.state.session_active = true;
        self.state.error = None;

        if let Err(err) = self.list_shortcuts(&handle).await {
            tracing::debug!(error = %err, "initial ListShortcuts failed");
        }

        Ok(handle)
    }

    async fn list_shortcuts(&mut self, session_handle: &OwnedObjectPath) -> Result<(), String> {
        let handle_token = next_token("koe_list");
        let req_path = portal_request_path(&self.unique_name, &handle_token);
        let response_stream = self.subscribe_request(&handle_token).await?;

        let mut options: HashMap<&str, Value<'_>> = HashMap::new();
        options.insert("handle_token", Value::from(handle_token.as_str()));

        let returned = tokio::time::timeout(
            CONTROL_CALL_TIMEOUT,
            self.proxy
                .call::<_, _, OwnedObjectPath>("ListShortcuts", &(session_handle, options)),
        )
        .await
        .map_err(|_| "ListShortcuts timed out".to_string())?
        .map_err(|e| format!("ListShortcuts failed: {e}"))?;

        let (code, results) = Self::wait_response(
            response_stream,
            &req_path,
            returned,
            CONTROL_CALL_TIMEOUT,
            "ListShortcuts",
        )
        .await?;

        if code != 0 {
            return Err(format!("ListShortcuts returned response={code}"));
        }

        let shortcuts = extract_shortcuts(&results);
        let (registered, trigger) = parse_shortcut_list(&shortcuts, CLIPBOARD_SHORTCUT_ID);
        self.state.registered = registered;
        self.state.trigger_description = trigger;
        self.state.error = None;
        Ok(())
    }

    async fn bind_shortcuts(
        &mut self,
        session_handle: &OwnedObjectPath,
        parent_window: &str,
    ) -> Result<bool, String> {
        let handle_token = next_token("koe_bind");
        let req_path = portal_request_path(&self.unique_name, &handle_token);
        let response_stream = self.subscribe_request(&handle_token).await?;

        let mut shortcut_props: HashMap<&str, Value<'_>> = HashMap::new();
        shortcut_props.insert("description", Value::from(CLIPBOARD_SHORTCUT_DESCRIPTION));
        shortcut_props.insert("preferred_trigger", Value::from(CLIPBOARD_PREFERRED_TRIGGER));
        let shortcuts = vec![(CLIPBOARD_SHORTCUT_ID, shortcut_props)];

        let mut options: HashMap<&str, Value<'_>> = HashMap::new();
        options.insert("handle_token", Value::from(handle_token.as_str()));

        let returned = tokio::time::timeout(
            CONTROL_CALL_TIMEOUT,
            self.proxy.call::<_, _, OwnedObjectPath>(
                "BindShortcuts",
                &(session_handle, shortcuts, parent_window, options),
            ),
        )
        .await
        .map_err(|_| "BindShortcuts timed out".to_string())?
        .map_err(|e| format!("BindShortcuts failed: {e}"))?;

        let (code, results) = Self::wait_response(
            response_stream,
            &req_path,
            returned,
            INTERACTIVE_REQUEST_TIMEOUT,
            "BindShortcuts",
        )
        .await?;

        match code {
            0 => {
                let parsed = extract_shortcuts(&results);
                let (registered, trigger) = parse_shortcut_list(&parsed, CLIPBOARD_SHORTCUT_ID);
                self.state.registered = registered;
                self.state.trigger_description = trigger;
                self.state.error = None;
                Ok(true)
            }
            1 => {
                tracing::info!("user cancelled GlobalShortcuts BindShortcuts dialog");
                Ok(false)
            }
            other => Err(format!("BindShortcuts failed with response={other}")),
        }
    }

    async fn configure_shortcuts(
        &mut self,
        session_handle: &OwnedObjectPath,
        parent_window: &str,
    ) -> Result<(), String> {
        let options: HashMap<&str, Value<'_>> = HashMap::new();
        let res = tokio::time::timeout(
            CONTROL_CALL_TIMEOUT,
            self.proxy.call::<_, _, ()>(
                "ConfigureShortcuts",
                &(session_handle, parent_window, options),
            ),
        )
        .await
        .map_err(|_| "ConfigureShortcuts timed out".to_string())?;

        match res {
            Ok(()) => {
                self.state.error = None;
                Ok(())
            }
            Err(err) if is_unknown_method_error(&err) => {
                tracing::info!(
                    error = %err,
                    "ConfigureShortcuts unsupported; falling back to BindShortcuts"
                );
                self.bind_shortcuts(session_handle, parent_window)
                    .await
                    .map(|_| ())
            }
            Err(err) => Err(format!("ConfigureShortcuts failed: {err}")),
        }
    }

    async fn close_session(&mut self) {
        let Some(handle) = self.session_handle.take() else {
            self.state.session_active = false;
            return;
        };
        self.state.session_active = false;

        let built = zbus::proxy::Builder::<zbus::Proxy<'static>>::new(&self.conn)
            .destination(PORTAL_BUS_NAME)
            .and_then(|b| b.path(handle.as_str()))
            .and_then(|b| b.interface(PORTAL_SESSION_INTERFACE));
        let Ok(builder) = built else {
            return;
        };
        let Ok(session_proxy) = builder.cache_properties(CacheProperties::No).build().await else {
            return;
        };
        let _ = tokio::time::timeout(
            CONTROL_CALL_TIMEOUT,
            session_proxy.call::<_, _, ()>("Close", &()),
        )
        .await;
    }

    fn emit_state(&self, event_tx: &mpsc::UnboundedSender<PortalShortcutEvent>) {
        let _ = event_tx.send(PortalShortcutEvent::StateChanged(self.state.clone()));
    }
}

async fn register_host_app_id(conn: &zbus::Connection, app_id: &str) {
    let built = zbus::proxy::Builder::<zbus::Proxy<'static>>::new(conn)
        .destination(PORTAL_BUS_NAME)
        .and_then(|b| b.path(PORTAL_OBJECT_PATH))
        .and_then(|b| b.interface(HOST_REGISTRY_INTERFACE));
    let Ok(builder) = built else {
        return;
    };
    let Ok(registry) = builder.cache_properties(CacheProperties::No).build().await else {
        return;
    };
    let options: HashMap<&str, Value<'_>> = HashMap::new();
    match tokio::time::timeout(
        CONTROL_CALL_TIMEOUT,
        registry.call::<_, _, ()>("Register", &(app_id, options)),
    )
    .await
    {
        Ok(Ok(())) => {
            tracing::debug!(app_id, "registered app_id with host portal Registry");
        }
        Ok(Err(err)) if is_benign_register_error(&err) => {
            tracing::debug!(app_id, error = %err, "ignoring benign host portal Registry error");
        }
        Ok(Err(err)) => {
            tracing::warn!(app_id, error = %err, "host portal Registry.Register failed");
        }
        Err(_) => {
            tracing::warn!(app_id, "host portal Registry.Register timed out");
        }
    }
}

async fn handle_set_enabled(
    ctx: &mut PortalContext,
    enabled: bool,
    prompt_bind_if_unregistered: bool,
    event_tx: &mpsc::UnboundedSender<PortalShortcutEvent>,
) {
    if !enabled {
        ctx.close_session().await;
        ctx.emit_state(event_tx);
        return;
    }

    let handle = match ctx.ensure_session().await {
        Ok(handle) => handle,
        Err(err) => {
            tracing::warn!(error = %err, "failed to create GlobalShortcuts session");
            ctx.state.session_active = false;
            ctx.state.error = Some(err);
            ctx.emit_state(event_tx);
            return;
        }
    };
    ctx.emit_state(event_tx);

    if prompt_bind_if_unregistered && !ctx.state.registered {
        match ctx.bind_shortcuts(&handle, "").await {
            Ok(_) => ctx.emit_state(event_tx),
            Err(err) => {
                tracing::warn!(error = %err, "failed to bind GlobalShortcuts trigger");
                ctx.state.error = Some(err);
                ctx.emit_state(event_tx);
            }
        }
    }
}

async fn handle_open_configure(
    ctx: &mut PortalContext,
    parent_window: &str,
    event_tx: &mpsc::UnboundedSender<PortalShortcutEvent>,
) {
    let handle = match ctx.ensure_session().await {
        Ok(handle) => handle,
        Err(err) => {
            tracing::warn!(error = %err, "failed to ensure GlobalShortcuts session for configure");
            ctx.state.session_active = false;
            ctx.state.error = Some(err.clone());
            ctx.emit_state(event_tx);
            let _ = event_tx.send(PortalShortcutEvent::ConfigureFailed(err));
            return;
        }
    };

    let result = match decide_configure_action(ctx.state.registered, ctx.portal_version) {
        ConfigureAction::Bind => ctx.bind_shortcuts(&handle, parent_window).await.map(|_| ()),
        ConfigureAction::Configure => ctx.configure_shortcuts(&handle, parent_window).await,
    };

    match result {
        Ok(()) => ctx.emit_state(event_tx),
        Err(err) => {
            tracing::warn!(error = %err, "failed to open GlobalShortcuts configuration");
            ctx.state.error = Some(err.clone());
            ctx.emit_state(event_tx);
            let _ = event_tx.send(PortalShortcutEvent::ConfigureFailed(err));
        }
    }
}

async fn run_portal_shortcuts_loop(
    app_id: String,
    initial_enabled: bool,
    mut cmd_rx: mpsc::UnboundedReceiver<PortalShortcutCmd>,
    event_tx: mpsc::UnboundedSender<PortalShortcutEvent>,
) {
    let mut ctx = match PortalContext::connect(&app_id).await {
        Ok(ctx) => ctx,
        Err(err) => {
            tracing::warn!(error = %err, "GlobalShortcuts portal unavailable");
            let _ = event_tx.send(PortalShortcutEvent::StateChanged(PortalShortcutState {
                session_active: false,
                registered: false,
                trigger_description: None,
                available: false,
                error: Some(err.clone()),
            }));
            while let Some(cmd) = cmd_rx.recv().await {
                match cmd {
                    PortalShortcutCmd::Shutdown => return,
                    PortalShortcutCmd::OpenConfigure { .. } => {
                        let _ = event_tx.send(PortalShortcutEvent::ConfigureFailed(err.clone()));
                    }
                    PortalShortcutCmd::SetEnabled { .. } => {}
                }
            }
            return;
        }
    };

    let mut activated_stream = match ctx.proxy.receive_signal("Activated").await {
        Ok(stream) => Some(stream),
        Err(err) => {
            tracing::warn!(error = %err, "failed to subscribe to GlobalShortcuts::Activated");
            None
        }
    };
    let mut changed_stream = match ctx.proxy.receive_signal("ShortcutsChanged").await {
        Ok(stream) => Some(stream),
        Err(err) => {
            tracing::warn!(error = %err, "failed to subscribe to GlobalShortcuts::ShortcutsChanged");
            None
        }
    };

    if initial_enabled {
        handle_set_enabled(&mut ctx, true, true, &event_tx).await;
    } else {
        ctx.emit_state(&event_tx);
    }

    loop {
        tokio::select! {
            cmd = cmd_rx.recv() => {
                match cmd {
                    Some(PortalShortcutCmd::SetEnabled { enabled, prompt_bind_if_unregistered }) => {
                        handle_set_enabled(&mut ctx, enabled, prompt_bind_if_unregistered, &event_tx).await;
                    }
                    Some(PortalShortcutCmd::OpenConfigure { parent_window }) => {
                        handle_open_configure(&mut ctx, &parent_window, &event_tx).await;
                    }
                    Some(PortalShortcutCmd::Shutdown) | None => {
                        ctx.close_session().await;
                        return;
                    }
                }
            }
            sig = next_optional(&mut activated_stream) => {
                let Some(msg) = sig else {
                    activated_stream = None;
                    continue;
                };
                if let Ok((session_handle, shortcut_id, _timestamp, _options)) =
                    msg.body().deserialize::<(OwnedObjectPath, String, u64, HashMap<String, OwnedValue>)>()
                {
                    if ctx.session_handle.as_ref() == Some(&session_handle)
                        && shortcut_id == CLIPBOARD_SHORTCUT_ID
                    {
                        let _ = event_tx.send(PortalShortcutEvent::Activated);
                    }
                } else {
                    tracing::debug!("ignoring malformed GlobalShortcuts::Activated signal");
                }
            }
            sig = next_optional(&mut changed_stream) => {
                let Some(msg) = sig else {
                    changed_stream = None;
                    continue;
                };
                if let Ok((session_handle, shortcuts)) =
                    msg.body().deserialize::<(OwnedObjectPath, Vec<ShortcutEntry>)>()
                {
                    if ctx.session_handle.as_ref() == Some(&session_handle) {
                        let (registered, trigger) =
                            parse_shortcut_list(&shortcuts, CLIPBOARD_SHORTCUT_ID);
                        ctx.state.registered = registered;
                        ctx.state.trigger_description = trigger;
                        ctx.state.error = None;
                        ctx.emit_state(&event_tx);
                    }
                } else {
                    tracing::debug!("ignoring malformed GlobalShortcuts::ShortcutsChanged signal");
                }
            }
        }
    }
}

async fn next_optional(
    stream: &mut Option<zbus::proxy::SignalStream<'static>>,
) -> Option<zbus::Message> {
    match stream {
        Some(active) => active.next().await,
        None => std::future::pending().await,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn owned_str(s: &str) -> OwnedValue {
        OwnedValue::try_from(Value::from(s)).expect("string should convert to OwnedValue")
    }

    #[test]
    fn sanitize_bus_unique_name_strips_colon_and_replaces_dots() {
        assert_eq!(sanitize_bus_unique_name(":1.234"), "1_234");
        assert_eq!(sanitize_bus_unique_name(":1.42.9"), "1_42_9");
        assert_eq!(sanitize_bus_unique_name("1.7"), "1_7");
    }

    #[test]
    fn portal_request_path_formats_expected_object_path() {
        assert_eq!(
            portal_request_path(":1.234", "koe_create_1"),
            "/org/freedesktop/portal/desktop/request/1_234/koe_create_1"
        );
    }

    #[test]
    fn parse_shortcut_list_extracts_registration_and_trigger() {
        let mut other_props = HashMap::new();
        other_props.insert("trigger_description".to_string(), owned_str("Ctrl+K"));

        let mut target_props = HashMap::new();
        target_props.insert(
            "description".to_string(),
            owned_str(CLIPBOARD_SHORTCUT_DESCRIPTION),
        );
        target_props.insert("trigger_description".to_string(), owned_str("Super+V"));

        let list = vec![
            ("other_action".to_string(), other_props),
            (CLIPBOARD_SHORTCUT_ID.to_string(), target_props),
        ];

        assert_eq!(
            parse_shortcut_list(&list, CLIPBOARD_SHORTCUT_ID),
            (true, Some("Super+V".to_string()))
        );
        assert_eq!(parse_shortcut_list(&list, "missing"), (false, None));
    }

    #[test]
    fn parse_shortcut_list_treats_empty_or_whitespace_trigger_as_none() {
        let mut empty_props = HashMap::new();
        empty_props.insert("trigger_description".to_string(), owned_str("   "));
        let list = vec![(CLIPBOARD_SHORTCUT_ID.to_string(), empty_props)];
        assert_eq!(
            parse_shortcut_list(&list, CLIPBOARD_SHORTCUT_ID),
            (true, None)
        );

        let no_trigger = vec![(CLIPBOARD_SHORTCUT_ID.to_string(), HashMap::new())];
        assert_eq!(
            parse_shortcut_list(&no_trigger, CLIPBOARD_SHORTCUT_ID),
            (true, None)
        );
    }

    #[test]
    fn decide_configure_action_uses_version_and_registration_state() {
        assert_eq!(decide_configure_action(false, 1), ConfigureAction::Bind);
        assert_eq!(decide_configure_action(false, 2), ConfigureAction::Bind);
        assert_eq!(decide_configure_action(true, 1), ConfigureAction::Bind);
        assert_eq!(decide_configure_action(true, 2), ConfigureAction::Configure);
        assert_eq!(decide_configure_action(true, 3), ConfigureAction::Configure);
    }
}
