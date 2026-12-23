//! Toast feedback & Notification Center history (`G3c`).

use std::rc::Rc;
use std::sync::atomic::Ordering;

use slint::Model;

use crate::*;

thread_local! {
    pub(crate) static TOASTS: UiCell<Option<Rc<slint::VecModel<ToastItem>>>> =
        const { UiCell::new(None) };
    pub(crate) static NOTIF_LOG: UiCell<Option<Rc<slint::VecModel<ToastItem>>>> =
        const { UiCell::new(None) };
    pub(crate) static UI_WEAK: UiCell<Option<slint::Weak<AppWindow>>> =
        const { UiCell::new(None) };
}
// ── Feedback subsystem (toasts) ───────────────────────────────────────────────
pub(crate) static TOAST_SEQ: std::sync::atomic::AtomicI32 = std::sync::atomic::AtomicI32::new(1);

/// Push a toast. Must run on the Slint thread (touches the TOASTS thread-local).
pub(crate) fn toast(kind: ToastKind, text: &str) {
    toast_action(kind, text, "");
}

/// Push a toast that, when `action_session` is non-empty, opens that session on click
/// (the transient toast AND its persisted notification-center copy both carry it).
/// Used by the mesh-message notification so a peer's message is one click from its
/// thread. Must run on the Slint thread.
pub(crate) fn toast_action(kind: ToastKind, text: &str, action_session: &str) {
    let timeout_ms = match kind {
        ToastKind::Error => 7000,
        ToastKind::Warn => 6000,
        _ => 4000,
    };
    let id = TOAST_SEQ.fetch_add(1, Ordering::SeqCst);
    let item = ToastItem {
        id,
        kind,
        text: text.into(),
        timeout_ms,
        action_session: action_session.into(),
    };
    TOASTS.with(|t| {
        if let Some(model) = t.borrow(UiThread::current()).as_ref() {
            model.push(item.clone());
        }
    });
    // Persist a copy to the notification center history (newest first, capped `H-22`)
    // and bump the tray's unread badge.
    NOTIF_LOG.with(|l| {
        if let Some(model) = l.borrow(UiThread::current()).as_ref() {
            model.insert(0, item);
            while model.row_count() > NOTIF_LOG_CAP {
                model.remove(model.row_count() - 1);
            }
        }
    });
    UI_WEAK.with(|u| {
        if let Some(ui) = u
            .borrow(UiThread::current())
            .as_ref()
            .and_then(|w| w.upgrade())
        {
            ui.set_notif_unread(ui.get_notif_unread() + 1);
        }
    });
}

/// Remove a toast by id (called by the card Timer / click, and on dismiss()).
pub(crate) fn dismiss_toast(id: i32) {
    TOASTS.with(|t| {
        if let Some(model) = t.borrow(UiThread::current()).as_ref() {
            for i in 0..model.row_count() {
                if model.row_data(i).map(|it| it.id) == Some(id) {
                    model.remove(i);
                    break;
                }
            }
        }
    });
}

/// Raise a toast from any thread — marshals onto the Slint event loop.
pub(crate) fn notify(kind: ToastKind, text: impl Into<String>) {
    let text = text.into();
    slint::invoke_from_event_loop(move || toast(kind, &text)).ok();
}

/// Like `notify`, but the toast/notification opens `action_session` on click.
pub(crate) fn notify_action(kind: ToastKind, text: impl Into<String>, action_session: String) {
    let text = text.into();
    slint::invoke_from_event_loop(move || toast_action(kind, &text, &action_session)).ok();
}

pub(crate) fn wire_notifications(ui: &AppWindow, _ut: UiThread) {
    let toasts_vec: Rc<slint::VecModel<ToastItem>> = Rc::new(slint::VecModel::default());
    ui.global::<Notifications>()
        .set_toasts(slint::ModelRc::from(toasts_vec.clone()));
    TOASTS.with(|t| *t.borrow_mut(UiThread::current()) = Some(toasts_vec.clone()));
    ui.global::<Notifications>()
        .on_show(|kind, text| toast(kind, text.as_str()));
    ui.global::<Notifications>().on_dismiss(dismiss_toast);

    // Notification center (G3c): persisted history model + clear-all. UI_WEAK
    // lets toast() bump the unread badge from the Slint thread.
    let notif_log: Rc<slint::VecModel<ToastItem>> = Rc::new(slint::VecModel::default());
    ui.global::<Notifications>()
        .set_log(slint::ModelRc::from(notif_log.clone()));
    NOTIF_LOG.with(|l| *l.borrow_mut(UiThread::current()) = Some(notif_log.clone()));
    UI_WEAK.with(|u| *u.borrow_mut(UiThread::current()) = Some(ui.as_weak()));
    {
        let uw = ui.as_weak();
        ui.global::<Notifications>().on_clear_log(move || {
            NOTIF_LOG.with(|l| {
                if let Some(model) = l.borrow(UiThread::current()).as_ref() {
                    model.set_vec(Vec::new());
                }
            });
            if let Some(ui) = uw.upgrade() {
                ui.set_notif_unread(0);
            }
        });
    }
    // Click on an actionable toast / notification (mesh a2a) → open that session.
    // Reuses the exact restore path (replay + switch to chat) and closes the notif
    // center overlay if it was open.
    {
        let uw = ui.as_weak();
        ui.global::<Notifications>().on_action(move |session_id| {
            if let Some(ui) = uw.upgrade() {
                ui.set_notif_center_open(false);
                ui.invoke_restore_session(session_id);
            }
        });
    }

    // Initial sys stats (all zeros, offline)
    ui.set_sys_stats(empty_sys_stats());
}
