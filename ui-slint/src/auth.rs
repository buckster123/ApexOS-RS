//! Identity boot wizard (`3d`) and session-token desktop login (`3e`).

use std::rc::Rc;
use std::sync::Arc;

use serde_json::Value;

use crate::*;

thread_local! {
    pub(crate) static LOGIN_ME: UiCell<String> = const { UiCell::new(String::new()) };
    pub(crate) static ID_STATE: UiCell<IdState> = const { UiCell::new(IdState::new()) };
    pub(crate) static ID_USERS: UiCell<Option<Rc<slint::VecModel<UserDef>>>> =
        const { UiCell::new(None) };
    pub(crate) static ID_AGENTS: UiCell<Option<Rc<slint::VecModel<AgentDef>>>> =
        const { UiCell::new(None) };
}

#[derive(Clone, Default)]
pub(crate) struct UserRow {
    pub(crate) id: String,
    pub(crate) name: String,
    pub(crate) has_pin: bool,
}
#[derive(Clone, Default)]
pub(crate) struct AgentRow {
    pub(crate) id: String,
    pub(crate) name: String,
    pub(crate) owner: String,
}
#[derive(Default)]
pub(crate) struct IdState {
    pub(crate) users: Vec<UserRow>,
    pub(crate) agents: Vec<AgentRow>,
    pub(crate) selected: String,
    pub(crate) pin: String,
    pub(crate) login: bool,
    pub(crate) setup: bool,
}
impl IdState {
    pub(crate) const fn new() -> Self {
        Self {
            users: Vec::new(),
            agents: Vec::new(),
            selected: String::new(),
            pin: String::new(),
            login: false,
            setup: false,
        }
    }
}

/// Pure 4–8 digit PIN validator (`UB-11` — matches `gateway` and `web/` `/^[0-9]{4,8}$/`).
pub(crate) fn validate_pin_digits(pin: &str) -> Result<(), &'static str> {
    let len = pin.chars().count();
    if !(MIN_PIN_DIGITS..=MAX_PIN_DIGITS).contains(&len) {
        return Err("PIN must be 4–8 digits");
    }
    if !pin.chars().all(|c| c.is_ascii_digit()) {
        return Err("PIN must contain only digits 0–9");
    }
    Ok(())
}

fn clean_current_exe() -> std::path::PathBuf {
    // Strip Linux's `" (deleted)"` suffix on `/proc/self/exe` if `apexos-update`
    // replaced `/usr/local/bin/apexos-rs-ui` while the login wizard was open (`M-20`).
    std::env::current_exe()
        .map(|p| {
            let s = p.to_string_lossy();
            match s.strip_suffix(" (deleted)") {
                Some(clean) => std::path::PathBuf::from(clean),
                None => p,
            }
        })
        .unwrap_or_else(|_| std::path::PathBuf::from("apexos-rs-ui"))
}

pub(crate) fn reexec_with_token(token: &str) -> std::io::Error {
    use std::os::unix::process::CommandExt;
    std::process::Command::new(clean_current_exe())
        .args(std::env::args().skip(1))
        .env("AGENTD_TOKEN", token)
        .env_remove("APEXOS_SKIP_AUTO_LOGIN")
        .exec()
}

pub(crate) fn reexec_to_login() -> std::io::Error {
    use std::os::unix::process::CommandExt;
    std::process::Command::new(clean_current_exe())
        .args(std::env::args().skip(1))
        .env_remove("AGENTD_TOKEN")
        .env("APEXOS_SKIP_AUTO_LOGIN", "1")
        .exec()
}

/// First-boot claim: set the owner PIN from loopback, then login as owner.
pub(crate) async fn do_setup_then_login(
    client: &reqwest::Client,
    base: &str,
    pin: String,
    ui_w: slint::Weak<AppWindow>,
) {
    let body = serde_json::json!({ "pin": pin });
    let resp = client
        .post(format!("{base}/api/auth/setup"))
        .json(&body)
        .timeout(std::time::Duration::from_secs(10))
        .send()
        .await;
    match resp {
        Ok(r) => {
            let v = r.json::<Value>().await.unwrap_or(Value::Null);
            if v["ok"].as_bool().unwrap_or(false) {
                do_login(client, base, "owner".into(), pin, ui_w).await;
                return;
            }
            let msg = v["error"]
                .as_str()
                .unwrap_or("Could not set owner PIN")
                .to_string();
            let m = msg.clone();
            slint::invoke_from_event_loop(move || {
                if let Some(ui) = ui_w.upgrade() {
                    ID_STATE.with(|s| s.borrow_mut(UiThread::current()).pin.clear());
                    ui.set_identity_pin_filled(0);
                    ui.set_identity_pin_error(true);
                    ui.set_identity_pin_message(m.into());
                }
            })
            .ok();
            notify(ToastKind::Error, msg);
        }
        Err(e) => {
            notify(ToastKind::Error, format!("Setup unreachable: {e}"));
        }
    }
}

/// Slice-3e login: POST profile+PIN to the ungated `/api/auth/login`. On success,
/// re-exec with the minted token (→ the normal connection path). On failure, surface
/// it on the keypad + a toast. Runs in a tokio task (the re-exec replaces the whole
/// process, so it doesn't matter which thread calls it).
pub(crate) async fn do_login(
    client: &reqwest::Client,
    base: &str,
    user_id: String,
    pin: String,
    ui_w: slint::Weak<AppWindow>,
) {
    let body = serde_json::json!({ "user_id": user_id, "pin": pin });
    let resp = client
        .post(format!("{base}/api/auth/login"))
        .json(&body)
        .timeout(std::time::Duration::from_secs(10))
        .send()
        .await;
    match resp {
        Ok(r) => {
            let v = r.json::<Value>().await.unwrap_or(Value::Null);
            if v["ok"].as_bool().unwrap_or(false) {
                if let Some(tok) = v["token"].as_str() {
                    let e = reexec_with_token(tok); // returns only if exec failed
                    notify(
                        ToastKind::Error,
                        format!("Re-launch after login failed: {e}"),
                    );
                    return;
                }
            }
            let locked = v["locked"].as_bool().unwrap_or(false);
            let retry = v["retry_after_secs"].as_u64();
            let msg = if locked {
                match retry {
                    Some(s) => format!("Too many tries — locked {s}s"),
                    None => "Too many tries — locked".to_string(),
                }
            } else {
                "Wrong PIN — try again".to_string()
            };
            let m = msg.clone();
            slint::invoke_from_event_loop(move || {
                if let Some(ui) = ui_w.upgrade() {
                    ID_STATE.with(|s| s.borrow_mut(UiThread::current()).pin.clear());
                    ui.set_identity_pin_filled(0);
                    ui.set_identity_pin_error(true);
                    ui.set_identity_pin_message(m.into());
                }
            })
            .ok();
            notify(ToastKind::Error, msg);
        }
        Err(_) => {
            slint::invoke_from_event_loop(move || {
                if let Some(ui) = ui_w.upgrade() {
                    ui.set_identity_pin_error(true);
                    ui.set_identity_pin_message("Can't reach agentd — try again".into());
                }
            })
            .ok();
            notify(ToastKind::Error, "Login failed — can't reach agentd");
        }
    }
}

/// Tile glyph: the name's first character, uppercased (fallback "?").
pub(crate) fn id_glyph(name: &str) -> slint::SharedString {
    name.chars()
        .next()
        .map(|c| c.to_uppercase().to_string())
        .unwrap_or_else(|| "?".to_string())
        .into()
}

/// Populate the agent tile model from ID_STATE, filtered to `owner`.
pub(crate) fn id_load_agents(owner: &str) {
    let rows: Vec<AgentDef> = ID_STATE.with(|s| {
        s.borrow(UiThread::current())
            .agents
            .iter()
            .filter(|a| a.owner == owner)
            .map(|a| AgentDef {
                id: a.id.clone().into(),
                name: a.name.clone().into(),
                glyph: id_glyph(&a.name),
            })
            .collect()
    });
    ID_AGENTS.with(|m| {
        if let Some(model) = m.borrow(UiThread::current()).as_ref() {
            model.set_vec(rows);
        }
    });
}

pub(crate) fn wire_identity(ui: &AppWindow, _ut: UiThread, shared: &SharedCtx) {
    let rt = &shared.rt;
    let http_client = Arc::clone(&shared.http);
    let http_base = &shared.http_base;
    let tx = &shared.ws_tx;
    // Models live in thread-locals (Slint-thread-owned) so the async fetch
    // carries only Send data and populates them via invoke_from_event_loop.
    let users_model: Rc<slint::VecModel<UserDef>> = Rc::new(slint::VecModel::default());
    let agents_model: Rc<slint::VecModel<AgentDef>> = Rc::new(slint::VecModel::default());
    ui.set_identity_users(slint::ModelRc::from(users_model.clone()));
    ui.set_identity_agents(slint::ModelRc::from(agents_model.clone()));
    ID_USERS.with(|m| *m.borrow_mut(UiThread::current()) = Some(users_model));
    ID_AGENTS.with(|m| *m.borrow_mut(UiThread::current()) = Some(agents_model));

    // Fetch + gate on boot. WITH an env AGENTD_TOKEN (kiosk/dev) → the identity
    // wizard over the already-authed connection (3d, below). WITHOUT one
    // (desktop/PWA) → LOGIN mode (3e): fetch the UNgated profile list, show the
    // same wizard as a login screen; a pick/OK mints a session token and re-execs
    // with it (the connection task spins harmlessly behind the modal meanwhile).
    {
        let ui_w = ui.as_weak();
        let client = Arc::clone(&http_client);
        let base = http_base.clone();
        let has_token = std::env::var("AGENTD_TOKEN")
            .map(|t| !t.is_empty())
            .unwrap_or(false);
        rt.spawn(async move {
            if has_token {
                let v = json_get(&client, format!("{base}/api/identities")).await;
                let users: Vec<UserRow> = v["users"]
                    .as_array()
                    .map(|a| {
                        a.iter()
                            .map(|u| UserRow {
                                id: u["id"].as_str().unwrap_or("").to_string(),
                                name: u["name"].as_str().unwrap_or("").to_string(),
                                has_pin: u["has_pin"].as_bool().unwrap_or(false),
                            })
                            .collect()
                    })
                    .unwrap_or_default();
                let agents: Vec<AgentRow> = v["agents"]
                    .as_array()
                    .map(|a| {
                        a.iter()
                            .map(|g| AgentRow {
                                id: g["id"].as_str().unwrap_or("").to_string(),
                                name: g["name"].as_str().unwrap_or("").to_string(),
                                owner: g["owner"].as_str().unwrap_or("").to_string(),
                            })
                            .collect()
                    })
                    .unwrap_or_default();
                let trivial =
                    users.len() <= 1 && users.iter().all(|u| !u.has_pin) && agents.len() <= 1;
                slint::invoke_from_event_loop(move || {
                    let Some(ui) = ui_w.upgrade() else { return };
                    let user_defs: Vec<UserDef> = users
                        .iter()
                        .map(|u| UserDef {
                            id: u.id.clone().into(),
                            name: u.name.clone().into(),
                            has_pin: u.has_pin,
                            glyph: id_glyph(&u.name),
                        })
                        .collect();
                    ID_STATE.with(|s| {
                        let mut s = s.borrow_mut(UiThread::current());
                        s.users = users;
                        s.agents = agents;
                    });
                    if !trivial {
                        ID_USERS.with(|m| {
                            if let Some(model) = m.borrow(UiThread::current()).as_ref() {
                                model.set_vec(user_defs);
                            }
                        });
                        ui.set_identity_step(0);
                        ui.set_identity_pin_filled(0);
                        ui.set_identity_pin_error(false);
                        ui.set_identity_can_dismiss(false);
                        ui.set_identity_wizard_open(true);
                    }
                })
                .ok();
            } else {
                // LOGIN mode — ungated profile list. A pick → PIN or immediate login.
                let v = json_get(&client, format!("{base}/api/auth/profiles")).await;
                let users: Vec<UserRow> = v["users"]
                    .as_array()
                    .map(|a| {
                        a.iter()
                            .map(|u| UserRow {
                                id: u["id"].as_str().unwrap_or("").to_string(),
                                name: u["name"].as_str().unwrap_or("").to_string(),
                                has_pin: u["has_pin"].as_bool().unwrap_or(false),
                            })
                            .collect()
                    })
                    .unwrap_or_default();

                let setup_required = v["setup_required"].as_bool().unwrap_or(false);
                let login_open = v["login_open"].as_bool().unwrap_or(true);

                // Auto-skip (slice 3e): if a default profile is set, an OPEN one
                // logs in with zero taps; a PIN one jumps straight to the keypad.
                // Never auto-skip while the node is unclaimed OR right after explicit Sign Out (`U1`).
                let skip_auto = std::env::var("APEXOS_SKIP_AUTO_LOGIN")
                    .map(|v| v == "1" || v.eq_ignore_ascii_case("true"))
                    .unwrap_or(false);
                let default_user = if skip_auto {
                    None
                } else {
                    v["default_user"].as_str().map(|s| s.to_string())
                };
                let default_profile = default_user
                    .as_ref()
                    .and_then(|du| users.iter().find(|u| &u.id == du).cloned());
                if !setup_required && !skip_auto {
                    if let Some(dp) = default_profile.as_ref().filter(|u| !u.has_pin) {
                        do_login(&client, &base, dp.id.clone(), String::new(), ui_w.clone()).await;
                    }
                }
                let pin_default = default_profile.filter(|u| u.has_pin);

                slint::invoke_from_event_loop(move || {
                    let Some(ui) = ui_w.upgrade() else { return };
                    let user_defs: Vec<UserDef> = users
                        .iter()
                        .map(|u| UserDef {
                            id: u.id.clone().into(),
                            name: u.name.clone().into(),
                            has_pin: u.has_pin,
                            glyph: id_glyph(&u.name),
                        })
                        .collect();
                    ID_STATE.with(|s| {
                        let mut s = s.borrow_mut(UiThread::current());
                        s.users = users;
                        s.login = true;
                        s.setup = setup_required && login_open;
                        if setup_required && login_open {
                            s.selected = "owner".to_string();
                        } else if let Some(pd) = &pin_default {
                            s.selected = pd.id.clone();
                        }
                    });
                    ID_USERS.with(|m| {
                        if let Some(model) = m.borrow(UiThread::current()).as_ref() {
                            model.set_vec(user_defs);
                        }
                    });
                    ui.set_identity_pin_filled(0);
                    ui.set_identity_pin_error(false);
                    ui.set_identity_can_dismiss(false);
                    if setup_required && !login_open {
                        ui.set_identity_pin_message("Claim this node on the device.".into());
                        ui.set_identity_step(0);
                    } else if setup_required {
                        ui.set_identity_selected_name("Owner".into());
                        ui.set_identity_pin_message("Set an owner PIN to claim this node".into());
                        ui.set_identity_step(1);
                    } else {
                        ui.set_identity_pin_message("".into());
                        if let Some(pd) = pin_default {
                            ui.set_identity_selected_name(pd.name.into());
                            ui.set_identity_step(1);
                        } else {
                            ui.set_identity_step(0);
                        }
                    }
                    ui.set_identity_wizard_open(true);
                })
                .ok();
            }
        });
    }

    // Pick a profile → PIN step (if protected); else agents (identity mode) or an
    // immediate token mint + re-exec (login mode, open profile = one tap).
    {
        let ui_w = ui.as_weak();
        let client_c = Arc::clone(&http_client);
        let base_c = http_base.clone();
        let rt_h = rt.clone();
        ui.on_identity_pick_user(move |id| {
            let id = id.to_string();
            let Some(ui) = ui_w.upgrade() else { return };
            let (has_pin, name) = ID_STATE.with(|s| {
                let s = s.borrow(UiThread::current());
                s.users
                    .iter()
                    .find(|u| u.id == id)
                    .map(|u| (u.has_pin, u.name.clone()))
                    .unwrap_or((false, id.clone()))
            });
            let login = ID_STATE.with(|s| s.borrow(UiThread::current()).login);
            ID_STATE.with(|s| {
                let mut s = s.borrow_mut(UiThread::current());
                s.selected = id.clone();
                s.pin.clear();
            });
            ui.set_identity_selected_name(name.into());
            ui.set_identity_pin_filled(0);
            ui.set_identity_pin_error(false);
            ui.set_identity_pin_message("".into());
            if has_pin {
                ui.set_identity_step(1);
            } else if login {
                let (client, base, ui_w2) = (Arc::clone(&client_c), base_c.clone(), ui_w.clone());
                rt_h.spawn(async move {
                    do_login(&client, &base, id, String::new(), ui_w2).await;
                });
            } else {
                id_load_agents(&id);
                ui.set_identity_step(2);
            }
        });
    }

    // PIN keypad (Rust owns the buffer; OK verifies via the API).
    {
        let ui_w = ui.as_weak();
        let client_c = Arc::clone(&http_client);
        let base_c = http_base.clone();
        let rt_h = rt.clone();
        ui.on_identity_key(move |k| {
            let k = k.to_string();
            let Some(ui) = ui_w.upgrade() else { return };
            if k == "DEL" {
                let n = ID_STATE.with(|s| {
                    let mut s = s.borrow_mut(UiThread::current());
                    s.pin.pop();
                    s.pin.chars().count()
                });
                ui.set_identity_pin_filled(n as i32);
                ui.set_identity_pin_error(false);
                ui.set_identity_pin_message("".into());
            } else if k == "OK" {
                // Read `ID_STATE` (`login` + `setup`) on the Slint main thread BEFORE
                // spawning onto Tokio (`C-16` — `ID_STATE` is `thread_local!`).
                let (user_id, pin, login, setup) = ID_STATE.with(|s| {
                    let s = s.borrow(UiThread::current());
                    (s.selected.clone(), s.pin.clone(), s.login, s.setup)
                });
                if let Err(msg) = validate_pin_digits(&pin) {
                    ui.set_identity_pin_error(true);
                    ui.set_identity_pin_message(msg.into());
                    return;
                }
                let ui_w2 = ui_w.clone();
                let client = Arc::clone(&client_c);
                let base = base_c.clone();
                rt_h.spawn(async move {
                    // Login mode (3e): mint a session token + re-exec instead of verify.
                    if login {
                        if setup {
                            do_setup_then_login(&client, &base, pin, ui_w2).await;
                        } else {
                            do_login(&client, &base, user_id, pin, ui_w2).await;
                        }
                        return;
                    }
                    let body = serde_json::json!({ "user_id": user_id, "pin": pin });
                    let (ok, locked, retry, reached) = match client
                        .post(format!("{base}/api/identities/verify"))
                        .json(&body)
                        .timeout(std::time::Duration::from_secs(8))
                        .send()
                        .await
                    {
                        Ok(r) => {
                            let v = r.json::<Value>().await.unwrap_or(Value::Null);
                            (
                                v["ok"].as_bool().unwrap_or(false),
                                v["locked"].as_bool().unwrap_or(false),
                                v["retry_after_secs"].as_u64(),
                                true,
                            )
                        }
                        Err(_) => (false, false, None, false),
                    };
                    slint::invoke_from_event_loop(move || {
                        let Some(ui) = ui_w2.upgrade() else { return };
                        let owner = ID_STATE.with(|s| {
                            let mut s = s.borrow_mut(UiThread::current());
                            s.pin.clear();
                            s.selected.clone()
                        });
                        ui.set_identity_pin_filled(0);
                        if ok {
                            id_load_agents(&owner);
                            ui.set_identity_pin_error(false);
                            ui.set_identity_pin_message("".into());
                            ui.set_identity_step(2);
                        } else {
                            ui.set_identity_pin_error(true);
                            let msg = if !reached {
                                "Can't reach agentd — try again".to_string()
                            } else if locked {
                                match retry {
                                    Some(s) => format!("Too many tries — locked {s}s"),
                                    None => "Too many tries — locked".to_string(),
                                }
                            } else {
                                "Wrong PIN — try again".to_string()
                            };
                            ui.set_identity_pin_message(msg.into());
                        }
                    })
                    .ok();
                });
            } else if k.chars().count() == 1 && k.chars().all(|c| c.is_ascii_digit()) {
                let n = ID_STATE.with(|s| {
                    let mut s = s.borrow_mut(UiThread::current());
                    if s.pin.chars().count() < MAX_PIN_DIGITS {
                        s.pin.push_str(&k);
                    }
                    s.pin.chars().count()
                });
                ui.set_identity_pin_filled(n as i32);
                ui.set_identity_pin_error(false);
                ui.set_identity_pin_message("".into());
            }
        });
    }

    // Pick an agent → bind the session (hello{agent_id}) + dismiss.
    {
        let ui_w = ui.as_weak();
        let tx_c = tx.clone();
        ui.on_identity_pick_agent(move |id| {
            let payload =
                serde_json::json!({ "type": "hello", "agent_id": id.to_string() }).to_string();
            tx_c.send(payload).ok();
            if let Some(ui) = ui_w.upgrade() {
                ui.set_identity_can_dismiss(false);
                ui.set_identity_wizard_open(false);
            }
        });
    }

    // Back → profile select.
    {
        let ui_w = ui.as_weak();
        ui.on_identity_back(move || {
            let Some(ui) = ui_w.upgrade() else { return };
            ID_STATE.with(|s| s.borrow_mut(UiThread::current()).pin.clear());
            ui.set_identity_pin_filled(0);
            ui.set_identity_pin_error(false);
            ui.set_identity_pin_message("".into());
            ui.set_identity_step(0);
        });
    }

    // Switch Profile / Lock / Sign Out (`U1` `UB-11`):
    // • Human session-token client (`/api/auth/me` returns `user_id`) -> `POST /api/auth/logout` + re-exec to login.
    // • Kiosk device-token / loopback dev client -> reload `/api/identities` and open dismissible `IdentityWizard`.
    {
        let ui_w = ui.as_weak();
        let client_c = Arc::clone(&http_client);
        let base_c = http_base.clone();
        let rt_h = rt.clone();
        ui.global::<ShellBridge>().on_switch_profile(move || {
            let client = Arc::clone(&client_c);
            let base = base_c.clone();
            let ui_w2 = ui_w.clone();
            let tok = std::env::var("AGENTD_TOKEN").unwrap_or_default();
            rt_h.spawn(async move {
                let me = json_get(&client, format!("{base}/api/auth/me")).await;
                if me["user_id"].as_str().is_some() && !tok.is_empty() {
                    let _ = client
                        .post(format!("{base}/api/auth/logout"))
                        .json(&serde_json::json!({ "token": tok }))
                        .timeout(std::time::Duration::from_secs(3))
                        .send()
                        .await;
                    let e = reexec_to_login();
                    notify(ToastKind::Error, format!("Re-launch to login failed: {e}"));
                    return;
                }

                let v = json_get(&client, format!("{base}/api/identities")).await;
                let users: Vec<UserRow> = v["users"]
                    .as_array()
                    .map(|a| {
                        a.iter()
                            .map(|u| UserRow {
                                id: u["id"].as_str().unwrap_or("").to_string(),
                                name: u["name"].as_str().unwrap_or("").to_string(),
                                has_pin: u["has_pin"].as_bool().unwrap_or(false),
                            })
                            .collect()
                    })
                    .unwrap_or_default();
                let agents: Vec<AgentRow> = v["agents"]
                    .as_array()
                    .map(|a| {
                        a.iter()
                            .map(|g| AgentRow {
                                id: g["id"].as_str().unwrap_or("").to_string(),
                                name: g["name"].as_str().unwrap_or("").to_string(),
                                owner: g["owner"].as_str().unwrap_or("").to_string(),
                            })
                            .collect()
                    })
                    .unwrap_or_default();
                slint::invoke_from_event_loop(move || {
                    let Some(ui) = ui_w2.upgrade() else { return };
                    let user_defs: Vec<UserDef> = users
                        .iter()
                        .map(|u| UserDef {
                            id: u.id.clone().into(),
                            name: u.name.clone().into(),
                            has_pin: u.has_pin,
                            glyph: id_glyph(&u.name),
                        })
                        .collect();
                    let ut = UiThread::current();
                    ID_STATE.with(|s| {
                        let mut s = s.borrow_mut(ut);
                        s.users = users;
                        s.agents = agents;
                        s.login = false;
                        s.setup = false;
                        s.pin.clear();
                    });
                    ID_USERS.with(|m| {
                        if let Some(model) = m.borrow(ut).as_ref() {
                            model.set_vec(user_defs);
                        }
                    });
                    ui.set_identity_step(0);
                    ui.set_identity_pin_filled(0);
                    ui.set_identity_pin_error(false);
                    ui.set_identity_pin_message("".into());
                    ui.set_identity_can_dismiss(true);
                    ui.set_identity_wizard_open(true);
                })
                .ok();
            });
        });
    }
}
