#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use proxydude_core::{
    Engine,
    flow::{Edit, Headers},
    rules::Rules,
    settings::Settings,
};
use serde_json::{Value, json};
use std::{collections::BTreeMap, path::Path, sync::Arc};
use tauri::{
    AppHandle, Manager, RunEvent, State,
    menu::{CheckMenuItem, CheckMenuItemBuilder, MenuBuilder, MenuItemBuilder, PredefinedMenuItem, SubmenuBuilder},
    tray::TrayIconBuilder,
};
use tauri_plugin_dialog::{DialogExt, MessageDialogKind};

type Core<'a> = State<'a, Arc<Engine>>;

#[tauri::command(async)]
fn list(core: Core, query: String, req_headers: Option<Vec<String>>, res_headers: Option<Vec<String>>) -> Vec<Value> {
    // Header columns are bounded so a request cannot ask for unbounded work.
    let cap = |v: Option<Vec<String>>| v.unwrap_or_default().into_iter().take(20).collect::<Vec<_>>();
    core.list_columns(&query, &cap(req_headers), &cap(res_headers))
}

#[tauri::command]
fn header_names(core: Core) -> Value {
    core.header_names()
}

#[tauri::command]
fn set_comment(core: Core, id: u64, comment: String) {
    core.set_comment(id, comment);
}

#[tauri::command]
fn detail(core: Core, id: u64) -> Result<Value, String> {
    core.detail(id).ok_or_else(|| "not found".into())
}

#[tauri::command]
fn clear(core: Core) {
    core.clear();
}

#[tauri::command]
fn resume(core: Core, id: u64, edit: Edit) -> Result<(), String> {
    core.resume(id, edit)
        .then_some(())
        .ok_or_else(|| "not paused".into())
}

#[tauri::command]
fn get_rules(core: Core) -> Rules {
    core.rules().as_ref().clone()
}

#[tauri::command]
fn set_rules(core: Core, rules: Rules) -> Result<(), String> {
    core.set_rules(rules)
}

#[tauri::command]
async fn send(
    core: Core<'_>,
    method: String,
    url: String,
    headers: Headers,
    body: Option<String>,
    from: Option<u64>,
) -> Result<u64, String> {
    // No text means a binary body: the original bytes are sent again.
    let body = match body {
        Some(text) => text.into_bytes(),
        None => core.request_bytes(from.ok_or("there is no body to send")?)?,
    };
    let id = core.compose(&method, &url, headers, body).await?;
    if let Some(from) = from {
        core.inherit(id, from);
    }
    Ok(id)
}

// File paths only ever come from native dialogs, never from the web view.
#[tauri::command]
async fn save_session(app: AppHandle, core: Core<'_>) -> Result<(), String> {
    let dialog = app
        .dialog()
        .file()
        .add_filter("ProxyDude session", &["proxydude"])
        .add_filter("HAR", &["har"]);
    match dialog
        .set_file_name("session.proxydude")
        .blocking_save_file()
    {
        Some(path) => core.export(&path.into_path().map_err(|e| e.to_string())?, None),
        None => Ok(()),
    }
}

/// Sessions kept inside the app, listed under Favorites > Saved. The user only chooses a name.
fn saved_dir(app: &AppHandle) -> Result<std::path::PathBuf, String> {
    use std::os::unix::fs::DirBuilderExt;
    let dir = app.path().app_data_dir().map_err(|e| e.to_string())?.join("saved");
    std::fs::DirBuilder::new().recursive(true).mode(0o700).create(&dir).map_err(|e| e.to_string())?;
    Ok(dir)
}

fn saved_file(app: &AppHandle, name: &str) -> Result<std::path::PathBuf, String> {
    let name = name.trim();
    if name.is_empty() || name.len() > 60 || name.starts_with('.') || !name.chars().all(|c| c.is_alphanumeric() || " ._-".contains(c)) {
        return Err("use letters, numbers, spaces, dots, dashes and underscores (up to 60)".into());
    }
    Ok(saved_dir(app)?.join(format!("{name}.proxydude")))
}

#[tauri::command]
fn saved_list(app: AppHandle) -> Result<Vec<Value>, String> {
    let mut found = Vec::new();
    for entry in std::fs::read_dir(saved_dir(&app)?).map_err(|e| e.to_string())?.flatten() {
        let path = entry.path();
        let (Some(stem), Ok(meta)) = (path.file_stem().and_then(|s| s.to_str()), entry.metadata()) else { continue };
        if path.extension().is_some_and(|e| e == "proxydude") {
            let modified = meta.modified().ok().and_then(|m| m.duration_since(std::time::UNIX_EPOCH).ok()).map_or(0, |d| d.as_secs());
            found.push(json!({ "name": stem, "size": meta.len(), "modified": modified }));
        }
    }
    found.sort_by_key(|v| std::cmp::Reverse(v["modified"].as_u64()));
    Ok(found)
}

#[tauri::command]
fn saved_add(app: AppHandle, core: Core, name: String, ids: Option<Vec<u64>>) -> Result<(), String> {
    core.export(&saved_file(&app, &name)?, ids.as_deref())
}

#[tauri::command]
fn saved_open(app: AppHandle, core: Core, name: String) -> Result<(), String> {
    core.import(&saved_file(&app, &name)?)
}

#[tauri::command]
fn saved_delete(app: AppHandle, name: String) -> Result<(), String> {
    std::fs::remove_file(saved_file(&app, &name)?).map_err(|e| e.to_string())
}

#[tauri::command]
fn saved_rename(app: AppHandle, name: String, to: String) -> Result<(), String> {
    let (from, target) = (saved_file(&app, &name)?, saved_file(&app, &to)?);
    // The disk ignores case, so a change of capitals finds its own file.
    if target.exists() && name.to_lowercase() != to.trim().to_lowercase() {
        return Err("a session with that name already exists".into());
    }
    std::fs::rename(from, target).map_err(|e| e.to_string())
}

#[tauri::command]
fn get_memory_limit(core: Core) -> u64 {
    core.memory_limit()
}

#[tauri::command]
fn set_memory_limit(core: Core, megabytes: u64) -> Result<(), String> {
    core.set_memory_limit(megabytes)
}

#[tauri::command]
fn get_keep_history(core: Core) -> bool {
    core.keep_history()
}

#[tauri::command]
fn set_keep_history(core: Core, on: bool) -> Result<(), String> {
    core.set_keep_history(on)
}

#[tauri::command]
fn test_rule(pattern: String, regex: bool, subpaths: bool, method: String, sample_method: String, sample_url: String) -> Result<Value, String> {
    let scope = proxydude_core::rules::Scope { method, regex, subpaths, ..Default::default() };
    scope.check(&pattern)?;
    let reason = scope.why_not(&pattern, &sample_method, &sample_url);
    Ok(json!({ "hit": reason.is_none(), "reason": reason }))
}

/// A file or folder chosen in a native dialog, for Map Local.
#[tauri::command]
async fn pick_path(app: AppHandle, folder: bool) -> Result<Option<String>, String> {
    let dialog = app.dialog().file();
    let picked = if folder { dialog.blocking_pick_folder() } else { dialog.blocking_pick_file() };
    picked.map(|p| p.into_path().map(|p| p.display().to_string()).map_err(|e| e.to_string())).transpose()
}

#[tauri::command]
async fn open_session(app: AppHandle, core: Core<'_>) -> Result<(), String> {
    // No type filter: macOS greys out files whose extensions it does not know (.chlz,
    // .proxymanlogv2), and the importer recognises the format from the content anyway.
    let dialog = app.dialog().file().set_title("Open logs (HAR, ProxyDude, Charles, Proxyman)");
    match dialog.blocking_pick_file() {
        Some(path) => core.import(&path.into_path().map_err(|e| e.to_string())?),
        None => Ok(()),
    }
}

#[tauri::command]
async fn export_flows(app: AppHandle, core: Core<'_>, ids: Vec<u64>, session: Option<bool>) -> Result<(), String> {
    let session = session.unwrap_or(false);
    let har = ("HAR", &["har"][..]);
    let own = ("ProxyDude session", &["proxydude"][..]);
    let [first, second] = if session { [own, har] } else { [har, own] };
    let dialog = app.dialog().file().add_filter(first.0, first.1).add_filter(second.0, second.1);
    let name = if session { "requests.proxydude" } else { "requests.har" };
    match dialog.set_file_name(name).blocking_save_file() {
        Some(path) => core.export(&path.into_path().map_err(|e| e.to_string())?, Some(&ids)),
        None => Ok(()),
    }
}

#[tauri::command]
async fn export_settings(app: AppHandle, core: Core<'_>, preferences: BTreeMap<String, String>) -> Result<bool, String> {
    let dialog = app.dialog().file().add_filter("ProxyDude settings", &["json"]).set_file_name("proxydude-settings.json");
    let Some(path) = dialog.blocking_save_file() else { return Ok(false) };
    core.export_settings(&path.into_path().map_err(|e| e.to_string())?, preferences)?;
    Ok(true)
}

/// The chosen file, checked but not applied, so the window can ask first.
#[tauri::command]
async fn open_settings(app: AppHandle, core: Core<'_>) -> Result<Option<Settings>, String> {
    let dialog = app.dialog().file().add_filter("ProxyDude settings", &["json"]);
    let Some(path) = dialog.blocking_pick_file() else { return Ok(None) };
    core.read_settings(&path.into_path().map_err(|e| e.to_string())?).map(Some)
}

#[tauri::command]
async fn save_body(app: AppHandle, core: Core<'_>, id: u64, response: bool) -> Result<(), String> {
    let bytes = core.body(id, response)?;
    match app
        .dialog()
        .file()
        .set_file_name("body")
        .blocking_save_file()
    {
        Some(path) => std::fs::write(path.into_path().map_err(|e| e.to_string())?, bytes)
            .map_err(|e| e.to_string()),
        None => Ok(()),
    }
}

#[tauri::command]
fn set_color(core: Core, id: u64, color: Option<String>) -> Result<(), String> {
    core.set_color(id, color)
}

#[tauri::command]
fn delete_flow(core: Core, id: u64) {
    core.delete(id);
}

#[tauri::command]
async fn repeat(core: Core<'_>, id: u64) -> Result<u64, String> {
    core.repeat(id).await
}

#[tauri::command]
async fn trust_simulator(core: Core<'_>) -> Result<(), String> {
    core.trust_simulator()
}

#[tauri::command]
async fn status(core: Core<'_>) -> Result<Value, String> {
    core.follow_lan().await;
    Ok(json!({ "port": core.port(), "systemProxy": core.system_proxy(), "lan": core.lan().map(|ip| ip.to_string()), "lanRemembered": core.lan_remembered() }))
}

#[tauri::command]
async fn set_system_proxy(core: Core<'_>, on: bool) -> Result<(), String> {
    core.set_system_proxy(on)
}

#[tauri::command]
async fn set_lan(core: Core<'_>, on: bool) -> Result<(), String> {
    core.set_lan(on).await
}

#[tauri::command]
fn setup_qr(core: Core, ios: Option<bool>) -> Result<String, String> {
    core.setup_qr(ios.unwrap_or(false))
}

#[tauri::command]
async fn system_proxy_state(core: Core<'_>) -> Result<&'static str, String> {
    let engine = core.inner().clone();
    tauri::async_runtime::spawn_blocking(move || engine.system_proxy_state()).await.map_err(|e| e.to_string())
}

#[tauri::command]
async fn adb_devices(core: Core<'_>) -> Result<Vec<Value>, String> {
    let engine = core.inner().clone();
    tauri::async_runtime::spawn_blocking(move || engine.adb_devices()).await.map_err(|e| e.to_string())?
}

#[tauri::command]
async fn adb_setup(core: Core<'_>, serial: String, on: bool) -> Result<(), String> {
    let engine = core.inner().clone();
    tauri::async_runtime::spawn_blocking(move || if on { engine.adb_setup(&serial) } else { engine.adb_clear(&serial) })
        .await
        .map_err(|e| e.to_string())?
}

const REPO_URL: &str = "https://github.com/hasanalsehlawi/ProxyDude";

#[tauri::command]
fn app_version(app: AppHandle) -> String {
    app.package_info().version.to_string()
}

/// Opens the project page; the URL is fixed so the web view cannot choose what to open.
#[tauri::command]
fn open_repo() -> Result<(), String> {
    std::process::Command::new("open").arg(REPO_URL).spawn().map(|_| ()).map_err(|e| e.to_string())
}

/// Returns the newer version number, or null when this build is current.
#[tauri::command]
async fn check_update(app: AppHandle) -> Result<Option<String>, String> {
    use tauri_plugin_updater::UpdaterExt;
    let update = app.updater().map_err(|e| e.to_string())?.check().await.map_err(|e| e.to_string())?;
    Ok(update.map(|u| u.version))
}

/// Downloads the signed update, verifies it against the embedded public key, installs it and relaunches.
#[tauri::command]
async fn install_update(app: AppHandle) -> Result<(), String> {
    use tauri_plugin_updater::UpdaterExt;
    // Read before the update replaces the app on disk.
    let bundle = std::env::current_exe().ok().and_then(|exe| exe.ancestors().nth(3).map(Path::to_path_buf));
    let bundle = bundle.filter(|path| path.extension().is_some_and(|ext| ext == "app"));
    let update = app.updater().map_err(|e| e.to_string())?.check().await.map_err(|e| e.to_string())?;
    let Some(update) = update else { return Err("Already up to date".into()) };
    update.download_and_install(|_, _| {}, || {}).await.map_err(|e| e.to_string())?;
    // `app.restart()` opens the new copy while this one still holds the pinned Dock icon.
    match bundle.filter(|path| relaunch_after_exit(path).is_ok()) {
        Some(_) => {
            app.exit(0);
            Ok(())
        }
        None => app.restart(),
    }
}

/// Opens the app once this process has gone, or after 30 seconds if it is slow to quit.
fn relaunch_after_exit(bundle: &Path) -> std::io::Result<()> {
    use std::{os::unix::process::CommandExt, process::{Command, Stdio}};
    const SCRIPT: &str = r#"n=0
while kill -0 "$1" 2>/dev/null && [ $n -lt 300 ]; do sleep 0.1; n=$((n+1)); done
exec /usr/bin/open -n "$2""#;
    Command::new("/bin/sh")
        .args(["-c", SCRIPT, "sh", &std::process::id().to_string()])
        .arg(bundle)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .process_group(0)
        .spawn()
        .map(drop)
}

#[tauri::command]
async fn trust_ca(core: Core<'_>) -> Result<(), String> {
    core.trust_ca()
}

const TOOLS: [(&str, &str); 10] = [
    ("ssl", "SSL Proxying"), ("mocks", "Mock Responses"), ("mapLocal", "Map Local"), ("mapRemote", "Map Remote"),
    ("breakpoints", "Breakpoints"), ("scripts", "Scripts"), ("block", "Block List"), ("allow", "Allow List"),
    ("throttles", "Network Conditions"), ("dns", "DNS Overrides"),
];

fn copy_text(text: &str) {
    use std::{io::Write, process::{Command, Stdio}};
    if let Ok(mut child) = Command::new("/usr/bin/pbcopy").stdin(Stdio::piped()).spawn() {
        if let Some(mut stdin) = child.stdin.take() {
            let _ = stdin.write_all(text.as_bytes());
        }
        let _ = child.wait();
    }
}

fn listen_address(core: &Engine) -> (String, u16) {
    (core.lan().map_or_else(|| "127.0.0.1".to_string(), |ip| ip.to_string()), core.port())
}

/// The menu bar icon: quick switches that work with the window closed.
fn build_tray(app: &tauri::App) -> tauri::Result<()> {
    let show = MenuItemBuilder::with_id("t_show", "Show ProxyDude").build(app)?;
    let record = CheckMenuItemBuilder::with_id("t_record", "Record Traffic").checked(true).build(app)?;
    let sys = CheckMenuItemBuilder::with_id("t_sys", "System Proxy").checked(false).build(app)?;
    let copy_ip = MenuItemBuilder::with_id("t_copy_ip", "Copy IP").build(app)?;
    let copy_addr = MenuItemBuilder::with_id("t_copy_addr", "Copy IP and port").build(app)?;
    let listen = SubmenuBuilder::new(app, "Listening on 127.0.0.1:9090").item(&copy_ip).item(&copy_addr).build()?;
    let mut tools = SubmenuBuilder::new(app, "Enable/Disable Tools");
    let mut items: Vec<(&str, CheckMenuItem<tauri::Wry>)> = Vec::new();
    for (id, label) in TOOLS {
        let item = CheckMenuItemBuilder::with_id(format!("t_tool_{id}"), label).checked(true).build(app)?;
        tools = tools.item(&item);
        items.push((id, item));
    }
    let tools = tools.build()?;
    let quit = MenuItemBuilder::with_id("t_quit", "Quit ProxyDude").build(app)?;
    let sep = || PredefinedMenuItem::separator(app);
    let menu = MenuBuilder::new(app)
        .item(&show).item(&sep()?).item(&record).item(&sys).item(&sep()?).item(&listen).item(&tools).item(&sep()?).item(&quit)
        .build()?;
    TrayIconBuilder::with_id("main")
        .icon_templated(tauri::image::Image::from_bytes(include_bytes!("../icons/tray.png"))?)
        .tooltip("ProxyDude")
        .menu(&menu)
        .build(app)?;
    // Keep the checkmarks true to the real state, whoever changed it.
    let handle = app.handle().clone();
    std::thread::spawn(move || loop {
        if let Some(core) = handle.try_state::<Arc<Engine>>() {
            let _ = record.set_checked(core.recording());
            let _ = sys.set_checked(core.system_proxy_state() == "on");
            let (ip, port) = listen_address(&core);
            let _ = listen.set_text(format!("Listening on {ip}:{port}"));
            let rules = core.rules();
            for (id, item) in &items {
                let _ = item.set_checked(rules.active(id));
            }
        }
        std::thread::sleep(std::time::Duration::from_secs(2));
    });
    Ok(())
}

fn show_window(app: &AppHandle) {
    if let Some(w) = app.get_webview_window("main") {
        let _ = w.show();
        let _ = w.unminimize();
        let _ = w.set_focus();
    }
}

/// Handles a tray menu choice; `true` when it was one.
fn tray_action(app: &AppHandle, id: &str) -> bool {
    let Some(core) = app.try_state::<Arc<Engine>>() else { return id.starts_with("t_") };
    match id {
        "t_show" => show_window(app),
        "t_record" => core.set_recording(!core.recording()),
        "t_sys" => {
            let on = core.system_proxy_state() != "on";
            let engine = core.inner().clone();
            std::thread::spawn(move || {
                let _ = engine.set_system_proxy(on);
            });
        }
        "t_copy_ip" => copy_text(&listen_address(&core).0),
        "t_copy_addr" => {
            let (ip, port) = listen_address(&core);
            copy_text(&format!("{ip}:{port}"));
        }
        "t_quit" => app.exit(0),
        _ => {
            let Some(tool) = id.strip_prefix("t_tool_") else { return false };
            let mut rules = (*core.rules()).clone();
            if rules.active(tool) {
                rules.off.push(tool.to_string());
            } else {
                rules.off.retain(|f| f != tool);
            }
            let _ = core.set_rules(rules);
        }
    }
    true
}

/// Opens files handed over by the OS: a drop on the window or a double-click in Finder.
fn open_paths(app: &AppHandle, paths: Vec<std::path::PathBuf>) {
    let Some(core) = app.try_state::<Arc<Engine>>() else { return };
    let core = core.inner().clone();
    let app = app.clone();
    tauri::async_runtime::spawn_blocking(move || {
        for path in paths {
            if let Err(e) = core.import(&path) {
                let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
                app.dialog().message(format!("Could not open {name}: {e}")).kind(MessageDialogKind::Error).show(|_| {});
            }
        }
    });
}

fn about_meta(app: &tauri::App) -> tauri::menu::AboutMetadata<'_> {
    tauri::menu::AboutMetadataBuilder::new()
        .name(Some("ProxyDude"))
        .version(Some(app.package_info().version.to_string()))
        .authors(Some(vec!["Hasan Alsehlawi".to_string()]))
        .comments(Some("Open-source HTTP(S) debugging proxy for macOS."))
        .copyright(Some("© 2026 Hasan Alsehlawi · MIT licence"))
        .license(Some("MIT"))
        .website(Some(REPO_URL))
        .website_label(Some("github.com/hasanalsehlawi/ProxyDude"))
        .build()
}

fn build_menu(app: &tauri::App) -> tauri::Result<()> {
    use tauri::menu::{MenuBuilder, MenuItemBuilder, SubmenuBuilder};
    let open = MenuItemBuilder::with_id("open", "Open Logs…").accelerator("CmdOrCtrl+O").build(app)?;
    let save = MenuItemBuilder::with_id("save", "Save Session…").accelerator("CmdOrCtrl+S").build(app)?;
    let settings = MenuItemBuilder::with_id("settings", "Settings…").accelerator("CmdOrCtrl+,").build(app)?;
    let updates = MenuItemBuilder::with_id("update", "Check for Updates…").build(app)?;
    let about = SubmenuBuilder::new(app, "ProxyDude").about(Some(about_meta(app))).item(&updates).separator().item(&settings).separator().hide().hide_others().show_all().separator().quit().build()?;
    let rules = MenuItemBuilder::with_id("rules", "Rules…").accelerator("CmdOrCtrl+R").build(app)?;
    let connect = MenuItemBuilder::with_id("connect", "Connect a Device…").accelerator("CmdOrCtrl+D").build(app)?;
    let tools = SubmenuBuilder::new(app, "Tools").item(&connect).item(&rules).build()?;
    let file = SubmenuBuilder::new(app, "File").item(&open).item(&save).separator().close_window().build()?;
    let edit = SubmenuBuilder::new(app, "Edit").undo().redo().separator().cut().copy().paste().select_all().build()?;
    let filters = MenuItemBuilder::with_id("filters", "Show Filters").accelerator("CmdOrCtrl+Alt+F").build(app)?;
    let view = SubmenuBuilder::new(app, "View").item(&filters).build()?;
    let window = SubmenuBuilder::new(app, "Window").minimize().maximize().build()?;
    app.set_menu(MenuBuilder::new(app).items(&[&about, &file, &edit, &view, &tools, &window]).build()?)?;
    app.on_menu_event(|app, event| {
        let app = app.clone();
        let id = event.id().as_ref().to_string();
        if tray_action(&app, &id) {
            return;
        }
        if matches!(id.as_str(), "rules" | "connect" | "settings" | "filters" | "update") {
            show_window(&app);
            if let Some(w) = app.get_webview_window("main") {
                let _ = w.eval(format!("window.__menu('{id}')"));
            }
            return;
        }
        tauri::async_runtime::spawn(async move {
            let Some(core) = app.try_state::<Arc<Engine>>() else { return };
            let result = match id.as_str() {
                "open" => open_session(app.clone(), core).await,
                "save" => save_session(app.clone(), core).await,
                _ => return,
            };
            if let Err(e) = result {
                app.dialog().message(e).kind(MessageDialogKind::Error).show(|_| {});
            }
        });
    });
    Ok(())
}

fn main() {
    let app = tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_updater::Builder::new().build())
        .invoke_handler(tauri::generate_handler![
            list,
            detail,
            clear,
            resume,
            get_rules,
            set_rules,
            send,
            save_session,
            open_session,
            test_rule,
            get_keep_history,
            set_keep_history,
            saved_list,
            saved_add,
            saved_open,
            saved_delete,
            saved_rename,
            get_memory_limit,
            set_memory_limit,
            pick_path,
            status,
            set_lan,
            header_names,
            set_comment,
            system_proxy_state,
            setup_qr,
            set_system_proxy,
            trust_ca,
            app_version,
            open_repo,
            check_update,
            install_update,
            adb_devices,
            adb_setup,
            repeat,
            trust_simulator,
            export_flows,
            export_settings,
            open_settings,
            save_body,
            set_color,
            delete_flow
        ])
        .setup(|app| {
            build_menu(app)?;
            build_tray(app)?;
            let dir = app.path().app_data_dir()?;
            let port = std::env::var("PROXYDUDE_PORT")
                .ok()
                .and_then(|p| p.parse().ok())
                .unwrap_or(9090);
            match tauri::async_runtime::block_on(Engine::start(&dir, port, vec![])) {
                Ok(engine) => {
                    engine.restore_history();
                    if !engine.warnings.is_empty() {
                        app.dialog().message(engine.warnings.join("\n")).kind(MessageDialogKind::Warning).show(|_| {});
                    }
                    let engine = Arc::new(engine);
                    let saver = engine.clone();
                    std::thread::spawn(move || loop {
                        std::thread::sleep(std::time::Duration::from_secs(30));
                        let _ = saver.save_history();
                    });
                    app.manage(engine);
                }
                Err(e) => {
                    let message = format!("Could not start the proxy on port {port}: {e}");
                    app.dialog()
                        .message(message)
                        .kind(MessageDialogKind::Error)
                        .show(|_| std::process::exit(1));
                }
            }
            Ok(())
        })
        .on_window_event(|window, event| {
            // Closing hides the window: the proxy keeps running from the menu bar.
            if let tauri::WindowEvent::CloseRequested { api, .. } = event {
                api.prevent_close();
                let _ = window.hide();
            }
            if let tauri::WindowEvent::DragDrop(tauri::DragDropEvent::Drop { paths, .. }) = event {
                open_paths(window.app_handle(), paths.clone());
            }
        })
        .build(tauri::generate_context!())
        .expect("failed to start ProxyDude");

    app.run(|app, event| {
        if let RunEvent::Reopen { .. } = event {
            show_window(app);
        }
        if let RunEvent::Opened { urls } = &event {
            open_paths(app, urls.iter().filter_map(|u| u.to_file_path().ok()).collect());
        }
        // Never leave the Mac pointing at a proxy that is no longer running.
        if let RunEvent::Exit = event
            && let Some(core) = app.try_state::<Arc<Engine>>()
        {
            let _ = core.save_history();
            if let Err(e) = core.set_system_proxy(false) {
                eprintln!("could not restore the system proxy: {e}");
            }
        }
    });
}
