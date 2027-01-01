use std::cell::RefCell;
use std::ffi::CString;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Sender};
use std::sync::Mutex;
use std::time::{Duration, Instant};

use dbus::arg::{PropMap, RefArg, Variant};
use dbus::blocking::Connection;
use dbus::{Message, MessageType};
use gtk4::prelude::*;
use gtk4::ApplicationWindow;

use crate::backend::Profile;

const SNI_IFACE: &str = "org.kde.StatusNotifierItem";
const SNI_PATH: &str = "/StatusNotifierItem";
const MENU_IFACE: &str = "com.canonical.dbusmenu";
const MENU_PATH: &str = "/MenuBar";
const PROPS_IFACE: &str = "org.freedesktop.DBus.Properties";
const INTROSPECT_IFACE: &str = "org.freedesktop.DBus.Introspectable";
const PEER_IFACE: &str = "org.freedesktop.DBus.Peer";
const WATCHER_DEST: &str = "org.kde.StatusNotifierWatcher";
const WATCHER_PATH: &str = "/StatusNotifierWatcher";
const ICON_NAME: &str = "pwraxiom";
const ICON_THEME_PATH: &str = "";
const TRAY_ICON_WIDTH: i32 = 128;
const TRAY_ICON_HEIGHT: i32 = 128;
const TRAY_ICON_ARGB: &[u8] = include_bytes!("tray_icon.argb");
const REGISTER_RETRY_INTERVAL: Duration = Duration::from_secs(1);

const SNI_XML: &str = r#"<!DOCTYPE node PUBLIC "-//freedesktop//DTD D-BUS Object Introspection 1.0//EN" "http://www.freedesktop.org/standards/dbus/1.0/introspect.dtd">
<node>
  <interface name="org.freedesktop.DBus.Properties">
    <method name="Get"><arg name="interface" type="s" direction="in"/><arg name="property" type="s" direction="in"/><arg name="value" type="v" direction="out"/></method>
    <method name="GetAll"><arg name="interface" type="s" direction="in"/><arg name="properties" type="a{sv}" direction="out"/></method>
    <method name="Set"><arg name="interface" type="s" direction="in"/><arg name="property" type="s" direction="in"/><arg name="value" type="v" direction="in"/></method>
  </interface>
  <interface name="org.freedesktop.DBus.Introspectable">
    <method name="Introspect"><arg name="xml_data" type="s" direction="out"/></method>
  </interface>
  <interface name="org.kde.StatusNotifierItem">
    <property name="Category" type="s" access="read"/>
    <property name="Id" type="s" access="read"/>
    <property name="Title" type="s" access="read"/>
    <property name="Status" type="s" access="read"/>
    <property name="WindowId" type="i" access="read"/>
    <property name="IconName" type="s" access="read"/>
    <property name="IconThemePath" type="s" access="read"/>
    <property name="IconPixmap" type="a(iiay)" access="read"/>
    <property name="OverlayIconName" type="s" access="read"/>
    <property name="OverlayIconPixmap" type="a(iiay)" access="read"/>
    <property name="AttentionIconName" type="s" access="read"/>
    <property name="AttentionIconPixmap" type="a(iiay)" access="read"/>
    <property name="AttentionMovieName" type="s" access="read"/>
    <property name="ToolTip" type="(sa(iiay)ss)" access="read"/>
    <property name="ItemIsMenu" type="b" access="read"/>
    <property name="Menu" type="o" access="read"/>
    <method name="ContextMenu"><arg name="x" type="i" direction="in"/><arg name="y" type="i" direction="in"/></method>
    <method name="Activate"><arg name="x" type="i" direction="in"/><arg name="y" type="i" direction="in"/></method>
    <method name="SecondaryActivate"><arg name="x" type="i" direction="in"/><arg name="y" type="i" direction="in"/></method>
    <method name="Scroll"><arg name="delta" type="i" direction="in"/><arg name="orientation" type="s" direction="in"/></method>
    <method name="ProvideXdgActivationToken"><arg name="token" type="s" direction="in"/></method>
  </interface>
</node>"#;

const MENU_XML: &str = r#"<!DOCTYPE node PUBLIC "-//freedesktop//DTD D-BUS Object Introspection 1.0//EN" "http://www.freedesktop.org/standards/dbus/1.0/introspect.dtd">
<node>
  <interface name="org.freedesktop.DBus.Properties">
    <method name="Get"><arg name="interface" type="s" direction="in"/><arg name="property" type="s" direction="in"/><arg name="value" type="v" direction="out"/></method>
    <method name="GetAll"><arg name="interface" type="s" direction="in"/><arg name="properties" type="a{sv}" direction="out"/></method>
    <method name="Set"><arg name="interface" type="s" direction="in"/><arg name="property" type="s" direction="in"/><arg name="value" type="v" direction="in"/></method>
  </interface>
  <interface name="org.freedesktop.DBus.Introspectable">
    <method name="Introspect"><arg name="xml_data" type="s" direction="out"/></method>
  </interface>
  <interface name="com.canonical.dbusmenu">
    <property name="Version" type="u" access="read"/>
    <property name="TextDirection" type="s" access="read"/>
    <property name="Status" type="s" access="read"/>
    <property name="IconThemePath" type="as" access="read"/>
    <method name="GetLayout">
      <arg name="parentId" type="i" direction="in"/>
      <arg name="recursionDepth" type="i" direction="in"/>
      <arg name="propertyNames" type="as" direction="in"/>
      <arg name="revision" type="u" direction="out"/>
      <arg name="layout" type="(ia{sv}av)" direction="out"/>
    </method>
    <method name="GetGroupProperties">
      <arg name="ids" type="ai" direction="in"/>
      <arg name="propertyNames" type="as" direction="in"/>
      <arg name="properties" type="a(ia{sv})" direction="out"/>
    </method>
    <method name="GetProperty">
      <arg name="id" type="i" direction="in"/>
      <arg name="name" type="s" direction="in"/>
      <arg name="value" type="v" direction="out"/>
    </method>
    <method name="Event">
      <arg name="id" type="i" direction="in"/>
      <arg name="eventId" type="s" direction="in"/>
      <arg name="data" type="v" direction="in"/>
      <arg name="timestamp" type="u" direction="in"/>
    </method>
    <method name="EventGroup">
      <arg name="events" type="a(isvu)" direction="in"/>
      <arg name="idErrors" type="ai" direction="out"/>
    </method>
    <method name="AboutToShow">
      <arg name="id" type="i" direction="in"/>
      <arg name="needUpdate" type="b" direction="out"/>
    </method>
    <method name="AboutToShowGroup">
      <arg name="ids" type="ai" direction="in"/>
      <arg name="updatesNeeded" type="ai" direction="out"/>
      <arg name="idErrors" type="ai" direction="out"/>
    </method>
    <signal name="ItemsPropertiesUpdated">
      <arg name="updatedProps" type="a(ia{sv})"/>
      <arg name="removedProps" type="a(ias)"/>
    </signal>
    <signal name="LayoutUpdated">
      <arg name="revision" type="u"/>
      <arg name="parent" type="i"/>
    </signal>
    <signal name="ItemActivationRequested">
      <arg name="id" type="i"/>
      <arg name="timestamp" type="u"/>
    </signal>
  </interface>
</node>"#;

const MENU_ID_SHOW: i32 = 1;
const MENU_ID_PROFILES: i32 = 2;
const MENU_ID_SEP1: i32 = 3;
const MENU_ID_SETTINGS: i32 = 4;
const MENU_ID_SEP2: i32 = 5;
const MENU_ID_QUIT: i32 = 6;
const MENU_ID_ULTRA: i32 = 10;
const MENU_ID_SAVE: i32 = 11;
const MENU_ID_BALANCED: i32 = 12;
const MENU_ID_PERFORMANCE: i32 = 13;
const MENU_ID_CUSTOM: i32 = 14;

#[derive(Debug, Clone, Copy)]
pub enum TrayCommand {
    Show,
    Toggle,
    SelectProfile(Profile),
    OpenSettings,
    Quit,
}

type IconPixmap = Vec<(i32, i32, Vec<u8>)>;
type LayoutChildren = Vec<Variant<Box<dyn RefArg>>>;
type LayoutItem = (i32, PropMap, LayoutChildren);

static TRAY_INIT: AtomicBool = AtomicBool::new(false);
static TRAY_AVAILABLE: AtomicBool = AtomicBool::new(false);
static QUIT_REQUESTED: AtomicBool = AtomicBool::new(false);
static ACTIVATION_TOKEN: Mutex<Option<String>> = Mutex::new(None);

thread_local! {
    static MAIN_WINDOW: RefCell<Option<glib::WeakRef<ApplicationWindow>>> = const { RefCell::new(None) };
}

pub fn register_window(window: &ApplicationWindow) {
    MAIN_WINDOW.with(|cell| {
        *cell.borrow_mut() = Some(window.downgrade());
    });
}

fn with_window<R>(f: impl FnOnce(&ApplicationWindow) -> R) -> Option<R> {
    MAIN_WINDOW.with(|cell| {
        cell.borrow()
            .as_ref()
            .and_then(|weak| weak.upgrade())
            .map(|win| f(&win))
    })
}

fn present_window_inner(win: &ApplicationWindow) {
    if let Some(token) = take_activation_token() {
        win.set_startup_id(&token);
    }
    win.unminimize();
    win.present();
}

fn take_activation_token() -> Option<String> {
    ACTIVATION_TOKEN.lock().ok().and_then(|mut slot| slot.take())
}

pub fn present_window() {
    let _ = with_window(present_window_inner);
}

pub fn toggle_window() {
    let _ = with_window(|win| {
        if win.is_visible() && win.is_active() {
            let _ = take_activation_token();
            win.set_visible(false);
        } else {
            present_window_inner(win);
        }
    });
}

pub fn is_available() -> bool {
    TRAY_AVAILABLE.load(Ordering::SeqCst)
}

pub fn should_hide_on_close() -> bool {
    is_available() && !QUIT_REQUESTED.load(Ordering::SeqCst)
}

fn quit_application() {
    QUIT_REQUESTED.store(true, Ordering::SeqCst);
    let _ = with_window(|win| {
        if let Some(app) = win.application() {
            app.quit();
        }
    });
}

fn handle_command(cmd: TrayCommand) {
    match cmd {
        TrayCommand::Show => present_window(),
        TrayCommand::Toggle => toggle_window(),
        TrayCommand::SelectProfile(profile) => {
            present_window();
            crate::ui::controls::tray_select_profile(profile);
        }
        TrayCommand::OpenSettings => {
            present_window();
            let _ = with_window(|win| {
                crate::ui::dashboard::open_settings_dialog_for(Some(
                    win.upcast_ref::<gtk4::Window>(),
                ))
            });
        }
        TrayCommand::Quit => quit_application(),
    }
}

/// Starts the StatusNotifierItem tray icon + DBusMenu service and a main-loop
/// listener that applies tray commands to the GTK window.
pub fn init() {
    if TRAY_INIT.swap(true, Ordering::SeqCst) {
        return;
    }
    let (tx, rx) = mpsc::channel::<TrayCommand>();
    let dbus_tx = tx.clone();
    let _ = std::thread::Builder::new()
        .name("pwraxiom-tray".into())
        .spawn(move || {
            if let Err(err) = run_dbus_service(dbus_tx) {
                eprintln!("[pwraxiom] System tray service unavailable: {}", err);
            }
        });

    glib::timeout_add_local(Duration::from_millis(120), move || {
        while let Ok(cmd) = rx.try_recv() {
            handle_command(cmd);
        }
        glib::ControlFlow::Continue
    });
}

fn v_str(s: &str) -> Variant<Box<dyn RefArg>> {
    Variant(Box::new(s.to_string()) as Box<dyn RefArg>)
}

fn v_i32(v: i32) -> Variant<Box<dyn RefArg>> {
    Variant(Box::new(v) as Box<dyn RefArg>)
}

fn v_u32(v: u32) -> Variant<Box<dyn RefArg>> {
    Variant(Box::new(v) as Box<dyn RefArg>)
}

fn v_bool(v: bool) -> Variant<Box<dyn RefArg>> {
    Variant(Box::new(v) as Box<dyn RefArg>)
}

fn empty_pixmaps() -> Variant<Box<dyn RefArg>> {
    Variant(Box::new(IconPixmap::new()) as Box<dyn RefArg>)
}

fn icon_pixmaps() -> IconPixmap {
    vec![(
        TRAY_ICON_WIDTH,
        TRAY_ICON_HEIGHT,
        TRAY_ICON_ARGB.to_vec(),
    )]
}

fn icon_pixmap_variant() -> Variant<Box<dyn RefArg>> {
    Variant(Box::new(icon_pixmaps()) as Box<dyn RefArg>)
}

fn sni_properties() -> PropMap {
    let mut props = PropMap::new();
    props.insert("Category".to_string(), v_str("SystemServices"));
    props.insert("Id".to_string(), v_str("pwraxiom"));
    props.insert("Title".to_string(), v_str("Power Axiom"));
    props.insert("Status".to_string(), v_str("Active"));
    props.insert("WindowId".to_string(), v_i32(0));
    props.insert("IconThemePath".to_string(), v_str(ICON_THEME_PATH));
    props.insert("IconName".to_string(), v_str(ICON_NAME));
    props.insert("IconPixmap".to_string(), icon_pixmap_variant());
    props.insert("OverlayIconName".to_string(), v_str(""));
    props.insert("OverlayIconPixmap".to_string(), empty_pixmaps());
    props.insert("AttentionIconName".to_string(), v_str(""));
    props.insert("AttentionIconPixmap".to_string(), empty_pixmaps());
    props.insert("AttentionMovieName".to_string(), v_str(""));
    props.insert(
        "ToolTip".to_string(),
        Variant(Box::new((
            ICON_NAME.to_string(),
            icon_pixmaps(),
            "Power Axiom".to_string(),
            "Left-click to show/hide • Right-click for Quick Profile".to_string(),
        )) as Box<dyn RefArg>),
    );
    props.insert("ItemIsMenu".to_string(), v_bool(false));
    props.insert(
        "Menu".to_string(),
        Variant(Box::new(dbus::Path::from("/MenuBar")) as Box<dyn RefArg>),
    );
    props
}

fn menu_properties() -> PropMap {
    let mut props = PropMap::new();
    props.insert("Version".to_string(), v_u32(3));
    props.insert("TextDirection".to_string(), v_str("ltr"));
    props.insert("Status".to_string(), v_str("normal"));
    props.insert(
        "IconThemePath".to_string(),
        Variant(Box::new(Vec::<String>::new()) as Box<dyn RefArg>),
    );
    props
}

fn profile_for_menu_id(id: i32) -> Option<Profile> {
    match id {
        MENU_ID_ULTRA => Some(Profile::UltraSave),
        MENU_ID_SAVE => Some(Profile::Save),
        MENU_ID_BALANCED => Some(Profile::Balanced),
        MENU_ID_PERFORMANCE => Some(Profile::Performance),
        MENU_ID_CUSTOM => Some(Profile::Custom),
        _ => None,
    }
}

fn profile_menu_label(profile: Profile) -> &'static str {
    match profile {
        Profile::UltraSave => "Ultra Save",
        Profile::Save => "Save",
        Profile::Balanced => "Balanced",
        Profile::Performance => "Performance",
        Profile::Custom => "Custom Setup",
    }
}

fn command_for_menu_id(id: i32) -> Option<TrayCommand> {
    match id {
        MENU_ID_SHOW => Some(TrayCommand::Toggle),
        MENU_ID_SETTINGS => Some(TrayCommand::OpenSettings),
        MENU_ID_QUIT => Some(TrayCommand::Quit),
        _ => profile_for_menu_id(id).map(TrayCommand::SelectProfile),
    }
}

fn item_props(id: i32, current: Profile) -> Option<PropMap> {
    let mut props = PropMap::new();
    match id {
        0 => {
            props.insert("children-display".to_string(), v_str("submenu"));
        }
        MENU_ID_SHOW => {
            props.insert("label".to_string(), v_str("Show / Hide Window"));
            props.insert("type".to_string(), v_str("standard"));
            props.insert("enabled".to_string(), v_bool(true));
            props.insert("visible".to_string(), v_bool(true));
        }
        MENU_ID_PROFILES => {
            props.insert("label".to_string(), v_str("Quick Profile"));
            props.insert("children-display".to_string(), v_str("submenu"));
            props.insert("enabled".to_string(), v_bool(true));
            props.insert("visible".to_string(), v_bool(true));
        }
        MENU_ID_SEP1 | MENU_ID_SEP2 => {
            props.insert("type".to_string(), v_str("separator"));
            props.insert("visible".to_string(), v_bool(true));
        }
        MENU_ID_SETTINGS => {
            props.insert("label".to_string(), v_str("Settings…"));
            props.insert("type".to_string(), v_str("standard"));
            props.insert("enabled".to_string(), v_bool(true));
            props.insert("visible".to_string(), v_bool(true));
        }
        MENU_ID_QUIT => {
            props.insert("label".to_string(), v_str("Quit Power Axiom"));
            props.insert("type".to_string(), v_str("standard"));
            props.insert("enabled".to_string(), v_bool(true));
            props.insert("visible".to_string(), v_bool(true));
        }
        _ => {
            let profile = profile_for_menu_id(id)?;
            props.insert(
                "label".to_string(),
                v_str(profile_menu_label(profile)),
            );
            props.insert("type".to_string(), v_str("standard"));
            props.insert("toggle-type".to_string(), v_str("radio"));
            props.insert(
                "toggle-state".to_string(),
                v_i32(if profile == current { 1 } else { 0 }),
            );
            props.insert("enabled".to_string(), v_bool(true));
            props.insert("visible".to_string(), v_bool(true));
        }
    }
    Some(props)
}

fn item_children(id: i32) -> Vec<i32> {
    match id {
        0 => vec![
            MENU_ID_SHOW,
            MENU_ID_PROFILES,
            MENU_ID_SEP1,
            MENU_ID_SETTINGS,
            MENU_ID_SEP2,
            MENU_ID_QUIT,
        ],
        MENU_ID_PROFILES => vec![
            MENU_ID_ULTRA,
            MENU_ID_SAVE,
            MENU_ID_BALANCED,
            MENU_ID_PERFORMANCE,
            MENU_ID_CUSTOM,
        ],
        _ => Vec::new(),
    }
}

fn all_menu_ids() -> Vec<i32> {
    let mut ids = vec![0];
    for id in item_children(0) {
        ids.push(id);
        ids.extend(item_children(id));
    }
    ids
}

fn build_layout_item(id: i32, depth: i32, current: Profile) -> Option<LayoutItem> {
    let props = item_props(id, current)?;
    let child_ids = item_children(id);
    let children: LayoutChildren = if depth == 0 || child_ids.is_empty() {
        Vec::new()
    } else {
        let next_depth = if depth < 0 { depth } else { depth - 1 };
        child_ids
            .into_iter()
            .filter_map(|cid| {
                build_layout_item(cid, next_depth, current)
                    .map(|item| Variant(Box::new(item) as Box<dyn RefArg>))
            })
            .collect()
    };
    Some((id, props, children))
}

fn error_reply(msg: &Message, name: &str, text: &str) -> Message {
    let c_text = CString::new(text).unwrap_or_else(|_| CString::new("error").unwrap());
    msg.error(&name.into(), &c_text)
}

fn handle_peer(msg: &Message, member: &str) -> Message {
    if member == "Ping" {
        msg.method_return()
    } else {
        error_reply(msg, "org.freedesktop.DBus.Error.UnknownMethod", "Unknown peer method")
    }
}

fn properties_for(interface: &str, default_interface: &str) -> Option<PropMap> {
    if interface == SNI_IFACE {
        Some(sni_properties())
    } else if interface == MENU_IFACE {
        Some(menu_properties())
    } else if interface.is_empty() {
        if default_interface == SNI_IFACE {
            Some(sni_properties())
        } else {
            Some(menu_properties())
        }
    } else {
        None
    }
}

fn handle_properties(msg: &Message, member: &str, default_interface: &str) -> Message {
    match member {
        "Get" => {
            let (Some(interface), Some(property)) = msg.get2::<&str, &str>() else {
                return error_reply(msg, "org.freedesktop.DBus.Error.InvalidArgs", "Expected interface and property");
            };
            match properties_for(interface, default_interface).and_then(|mut props| props.remove(property)) {
                Some(value) => msg.method_return().append1(value),
                None => error_reply(msg, "org.freedesktop.DBus.Error.UnknownProperty", "Unknown property"),
            }
        }
        "GetAll" => {
            let interface = msg.get1::<&str>().unwrap_or("");
            let props = properties_for(interface, default_interface).unwrap_or_default();
            msg.method_return().append1(props)
        }
        "Set" => error_reply(msg, "org.freedesktop.DBus.Error.PropertyReadOnly", "Properties are read-only"),
        _ => error_reply(msg, "org.freedesktop.DBus.Error.UnknownMethod", "Unknown properties method"),
    }
}

struct TrayState {
    tx: Sender<TrayCommand>,
    revision: u32,
    last_profile: Profile,
}

impl TrayState {
    fn new(tx: Sender<TrayCommand>) -> Self {
        Self {
            tx,
            revision: 1,
            last_profile: crate::config::load_profile(),
        }
    }

    fn sync_profile(&mut self, conn: &Connection) -> bool {
        let current = crate::config::load_profile();
        if current != self.last_profile {
            self.last_profile = current;
            self.revision = self.revision.wrapping_add(1);
            if let Ok(signal) = Message::new_signal(MENU_PATH, MENU_IFACE, "LayoutUpdated") {
                let signal = signal.append2(self.revision, 0i32);
                let _ = conn.channel().send(signal);
            }
            true
        } else {
            false
        }
    }
}

fn handle_sni_call(
    msg: &Message,
    interface: &str,
    member: &str,
    state: &mut TrayState,
) -> Message {
    match interface {
        PROPS_IFACE => handle_properties(msg, member, SNI_IFACE),
        INTROSPECT_IFACE if member == "Introspect" => msg.method_return().append1(SNI_XML),
        PEER_IFACE => handle_peer(msg, member),
        SNI_IFACE | "" => match member {
            "Activate" => {
                let _ = state.tx.send(TrayCommand::Toggle);
                msg.method_return()
            }
            "SecondaryActivate" => {
                let _ = state.tx.send(TrayCommand::Show);
                msg.method_return()
            }
            "ProvideXdgActivationToken" => {
                if let Some(token) = msg.get1::<&str>() {
                    if !token.is_empty() {
                        if let Ok(mut slot) = ACTIVATION_TOKEN.lock() {
                            *slot = Some(token.to_string());
                        }
                    }
                    msg.method_return()
                } else {
                    error_reply(
                        msg,
                        "org.freedesktop.DBus.Error.InvalidArgs",
                        "Expected activation token",
                    )
                }
            }
            "ContextMenu" | "Scroll" => msg.method_return(),
            _ => error_reply(msg, "org.freedesktop.DBus.Error.UnknownMethod", "Unknown StatusNotifierItem method"),
        },
        _ => error_reply(msg, "org.freedesktop.DBus.Error.UnknownInterface", "Unknown interface"),
    }
}

fn handle_menu_call(
    conn: &Connection,
    msg: &Message,
    interface: &str,
    member: &str,
    state: &mut TrayState,
) -> Message {
    match interface {
        PROPS_IFACE => handle_properties(msg, member, MENU_IFACE),
        INTROSPECT_IFACE if member == "Introspect" => msg.method_return().append1(MENU_XML),
        PEER_IFACE => handle_peer(msg, member),
        MENU_IFACE | "" => match member {
            "GetLayout" => {
                let (parent_id_opt, depth_opt) = msg.get2::<i32, i32>();
                let parent_id = parent_id_opt.unwrap_or(0);
                let depth = depth_opt.unwrap_or(-1);
                state.sync_profile(conn);
                match build_layout_item(parent_id, depth, state.last_profile) {
                    Some(item) => msg.return_with_args((state.revision, item)),
                    None => error_reply(msg, "org.freedesktop.DBus.Error.InvalidArgs", "Unknown menu item"),
                }
            }
            "GetGroupProperties" => {
                let (ids_opt, names_opt) = msg.get2::<Vec<i32>, Vec<String>>();
                let ids = ids_opt.unwrap_or_default();
                let names = names_opt.unwrap_or_default();
                state.sync_profile(conn);
                let current = state.last_profile;
                let target_ids = if ids.is_empty() { all_menu_ids() } else { ids };
                let mut result: Vec<(i32, PropMap)> = Vec::new();
                for id in target_ids {
                    if let Some(mut props) = item_props(id, current) {
                        if !names.is_empty() {
                            props.retain(|key, _| names.iter().any(|n| n == key));
                        }
                        result.push((id, props));
                    }
                }
                msg.method_return().append1(result)
            }
            "GetProperty" => {
                let (Some(id), Some(name)) = msg.get2::<i32, &str>() else {
                    return error_reply(msg, "org.freedesktop.DBus.Error.InvalidArgs", "Expected id and property name");
                };
                state.sync_profile(conn);
                match item_props(id, state.last_profile).and_then(|mut props| props.remove(name)) {
                    Some(value) => msg.method_return().append1(value),
                    None => error_reply(msg, "org.freedesktop.DBus.Error.UnknownProperty", "Unknown menu property"),
                }
            }
            "Event" => {
                if let (Some(id), Some(event_id)) = msg.get2::<i32, &str>() {
                    if event_id == "clicked" {
                        if let Some(cmd) = command_for_menu_id(id) {
                            let _ = state.tx.send(cmd);
                        }
                    }
                }
                msg.method_return()
            }
            "EventGroup" => msg.method_return().append1(Vec::<i32>::new()),
            "AboutToShow" => {
                let changed = state.sync_profile(conn);
                msg.method_return().append1(changed)
            }
            "AboutToShowGroup" => {
                state.sync_profile(conn);
                msg.return_with_args((Vec::<i32>::new(), Vec::<i32>::new()))
            }
            _ => error_reply(msg, "org.freedesktop.DBus.Error.UnknownMethod", "Unknown dbusmenu method"),
        },
        _ => error_reply(msg, "org.freedesktop.DBus.Error.UnknownInterface", "Unknown interface"),
    }
}

fn handle_method_call(conn: &Connection, msg: &Message, state: &mut TrayState) {
    let path = msg.path().map(|p| p.to_string()).unwrap_or_default();
    let interface = msg.interface().map(|i| i.to_string()).unwrap_or_default();
    let member = msg.member().map(|m| m.to_string()).unwrap_or_default();
    let reply = match path.as_str() {
        SNI_PATH => Some(handle_sni_call(msg, &interface, &member, state)),
        MENU_PATH => Some(handle_menu_call(conn, msg, &interface, &member, state)),
        _ => Some(error_reply(msg, "org.freedesktop.DBus.Error.UnknownObject", "Unknown object")),
    };
    if let Some(reply) = reply {
        let _ = conn.channel().send(reply);
    }
}

fn try_register_with_watcher(conn: &Connection, bus_name: &str) -> bool {
    let watcher_proxy = conn.with_proxy(WATCHER_DEST, WATCHER_PATH, Duration::from_millis(800));
    let result: Result<(), dbus::Error> = watcher_proxy.method_call(
        "org.kde.StatusNotifierWatcher",
        "RegisterStatusNotifierItem",
        (bus_name,),
    );
    result.is_ok()
}

fn run_dbus_service(tx: Sender<TrayCommand>) -> Result<(), dbus::Error> {
    let conn = Connection::new_session()?;
    let bus_name = format!("org.kde.StatusNotifierItem-{}-1", std::process::id());
    conn.request_name(bus_name.as_str(), false, true, true)?;
    let _ = conn.add_match_no_cb(
        "type='signal',sender='org.freedesktop.DBus',interface='org.freedesktop.DBus',member='NameOwnerChanged',arg0='org.kde.StatusNotifierWatcher'",
    );

    let mut state = TrayState::new(tx);
    let mut registered = false;
    let mut last_attempt: Option<Instant> = None;

    loop {
        if !registered
            && last_attempt
                .map(|t| t.elapsed() >= REGISTER_RETRY_INTERVAL)
                .unwrap_or(true)
        {
            last_attempt = Some(Instant::now());
            registered = try_register_with_watcher(&conn, &bus_name);
            TRAY_AVAILABLE.store(registered, Ordering::SeqCst);
        }

        match conn
            .channel()
            .blocking_pop_message(Duration::from_millis(120))
        {
            Ok(Some(msg)) => match msg.msg_type() {
                MessageType::MethodCall => handle_method_call(&conn, &msg, &mut state),
                MessageType::Signal
                    if msg
                        .member()
                        .map(|m| &*m == "NameOwnerChanged")
                        .unwrap_or(false) =>
                {
                    registered = false;
                    TRAY_AVAILABLE.store(false, Ordering::SeqCst);
                    last_attempt = None;
                }
                _ => {}
            },
            Ok(None) => {}
            Err(_) => break,
        }
    }
    TRAY_AVAILABLE.store(false, Ordering::SeqCst);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tray_profile_menu_exposes_every_profile_including_custom() {
        let ids = item_children(MENU_ID_PROFILES);
        assert_eq!(
            ids,
            vec![
                MENU_ID_ULTRA,
                MENU_ID_SAVE,
                MENU_ID_BALANCED,
                MENU_ID_PERFORMANCE,
                MENU_ID_CUSTOM,
            ]
        );
        let expected = [
            (MENU_ID_ULTRA, Profile::UltraSave),
            (MENU_ID_SAVE, Profile::Save),
            (MENU_ID_BALANCED, Profile::Balanced),
            (MENU_ID_PERFORMANCE, Profile::Performance),
            (MENU_ID_CUSTOM, Profile::Custom),
        ];
        for (id, profile) in expected {
            assert_eq!(profile_for_menu_id(id), Some(profile));
            match command_for_menu_id(id) {
                Some(TrayCommand::SelectProfile(p)) => assert_eq!(p, profile),
                _ => panic!("profile menu id {} has no SelectProfile command", id),
            }
            assert!(item_props(id, profile).is_some());
            assert!(all_menu_ids().contains(&id));
        }
        assert_eq!(profile_menu_label(Profile::Custom), "Custom Setup");
    }

    #[test]
    fn tray_icon_is_embedded_as_valid_argb32_pixmap() {
        let pixmaps = icon_pixmaps();
        assert_eq!(pixmaps.len(), 1);
        let (width, height, data) = &pixmaps[0];
        assert_eq!(*width, TRAY_ICON_WIDTH);
        assert_eq!(*height, TRAY_ICON_HEIGHT);
        assert_eq!(
            data.len(),
            (TRAY_ICON_WIDTH * TRAY_ICON_HEIGHT * 4) as usize
        );
        let center = ((TRAY_ICON_HEIGHT as usize / 2) * TRAY_ICON_WIDTH as usize
            + TRAY_ICON_WIDTH as usize / 2)
            * 4;
        assert!(data[center] > 200, "icon center should be opaque");
    }
}
