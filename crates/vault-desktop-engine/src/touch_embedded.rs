use std::path::PathBuf;
use std::sync::Arc;

use serde::Deserialize;

use crate::AppState;
use crate::host::Host;

#[cfg(target_os = "macos")]
pub async fn toolbar(host: Arc<dyn Host>, [width, height, bottom]: [f64; 3]) -> Result<(), String> {
    use macos_embedded_touch::toolbar;
    use tokio::sync::mpsc;
    use tokio::time::{Duration, timeout};

    struct Dismiss(Arc<dyn Host>);
    impl Drop for Dismiss {
        fn drop(&mut self) {
            let _ = self.0.run_on_main_thread(Box::new(toolbar::finish));
        }
    }

    let (send, mut receive) = mpsc::unbounded_channel();
    host.run_on_main_thread(Box::new(move || {
        let callback = send.clone();
        if !toolbar::start(width, height, bottom, move |success| {
            let _ = callback.send(success);
        }) {
            let _ = send.send(false);
        }
    }))?;
    let _dismiss = Dismiss(host.clone());
    let accepted = timeout(Duration::from_secs(60), async {
        loop {
            let pending = tokio::select! {
                reply = receive.recv() => match reply {
                    Some(true) => false,
                    _ => return false,
                },
                () = tokio::time::sleep(Duration::from_millis(250)) => true,
            };
            let (send, check) = tokio::sync::oneshot::channel();
            host.run_on_main_thread(Box::new(move || {
                let _ = send.send(toolbar::visible(width, height));
            })).ok();
            if check.await != Ok(true) { return false; }
            if !pending { return true; }
        }
    }).await;
    if matches!(accepted, Ok(true)) { Ok(()) } else { Err("Annulé".into()) }
}

#[derive(Debug, Clone, Copy, Deserialize)]
pub struct EmbeddedTouchRect {
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
}

#[cfg(target_os = "macos")]
mod imp {
    use std::path::PathBuf;
    use std::sync::Arc;
    use std::time::Duration;

    use macos_embedded_touch::{TouchOutcome, ViewRect};
    use serde_json::json;
    use super::EmbeddedTouchRect;
    use crate::host::Host;
    use crate::{AppState, VaultOpening, approve_browser_unlock, open_account_vault, touch};

    fn to_view_rect(rect: EmbeddedTouchRect) -> ViewRect {
        ViewRect {
            x: rect.x,
            y: rect.y,
            width: rect.width,
            height: rect.height,
        }
    }

    pub fn is_available() -> bool {
        macos_embedded_touch::is_available()
    }

    pub fn start(
        app_handle: Arc<dyn Host>,
        state: Arc<AppState>,
        account_id: String,
        resolved_path: PathBuf,
        reason: String,
        rect: EmbeddedTouchRect,
        browser_request: Option<String>,
    ) -> Result<bool, String> {
        if !is_available() {
            cancel(&app_handle);
            return Ok(false);
        }

        let generation = macos_embedded_touch::next_generation();
        let handle_for_main = app_handle.clone();
        let view_rect = to_view_rect(rect);

        app_handle
            .run_on_main_thread(Box::new(move || {
                if macos_embedded_touch::current_generation() != generation {
                    return;
                }
                let Some(ns_win_ptr) = handle_for_main.main_window_ns_ptr() else {
                    return;
                };

                let mounted =
                    macos_embedded_touch::mount_on_main_thread(ns_win_ptr, generation, view_rect);
                if !mounted {
                    handle_for_main.emit(
                        "embedded-touch-result",
                        json!({
                            "ok": false,
                            "account_id": account_id,
                            "canceled": false,
                            "unavailable": true,
                            "error": "Touch ID indisponible sur ce Mac.",
                        }),
                    );
                    return;
                }

                let handle_for_eval = handle_for_main.clone();
                let state_for_eval = Arc::clone(&state);
                let acc_id_for_eval = account_id.clone();
                let path_for_eval = resolved_path.clone();
                let reason_for_eval = reason.clone();
                let browser_request_for_eval = browser_request.clone();

                // Let AppKit finish one layout/composite cycle before starting evaluatePolicy
                // so coreauthd activates Touch ID immediately without requiring a click.
                handle_for_main.spawn(Box::pin(async move {
                    tokio::time::sleep(Duration::from_millis(40)).await;
                    if macos_embedded_touch::current_generation() != generation {
                        return;
                    }
                    let handle_main_eval = handle_for_eval.clone();
                    let _ = handle_for_eval.run_on_main_thread(Box::new(move || {
                        if macos_embedded_touch::current_generation() != generation {
                            return;
                        }
                        let Some(ns_win_ptr) = handle_main_eval.main_window_ns_ptr() else {
                            return;
                        };
                        let handle_for_outcome = handle_main_eval.clone();
                        let state_for_outcome = Arc::clone(&state_for_eval);
                        let acc_id_for_outcome = acc_id_for_eval.clone();
                        let path_for_outcome = path_for_eval.clone();
                        let browser_request_for_outcome = browser_request_for_eval.clone();

                        macos_embedded_touch::evaluate_on_main_thread(
                            ns_win_ptr,
                            generation,
                            &reason_for_eval,
                            move |outcome_gen, outcome| {
                                if macos_embedded_touch::current_generation() != outcome_gen {
                                    return;
                                }
                                match outcome {
                                    TouchOutcome::Success => {
                                        if let Some(request_id) = browser_request_for_outcome.clone() {
                                            let h = handle_for_outcome.clone();
                                            let _ = h.run_on_main_thread(Box::new(move || {
                                                macos_embedded_touch::unmount_on_main_thread(Some(
                                                    outcome_gen,
                                                ));
                                            }));
                                            let payload = match approve_browser_unlock(
                                                &state_for_outcome,
                                                &request_id,
                                            ) {
                                                Ok(()) => json!({
                                                    "ok": true,
                                                    "account_id": acc_id_for_outcome,
                                                }),
                                                Err(msg) => json!({
                                                    "ok": false,
                                                    "account_id": acc_id_for_outcome,
                                                    "canceled": false,
                                                    "error": msg,
                                                }),
                                            };
                                            handle_for_outcome.emit("embedded-touch-result", payload);
                                            return;
                                        }
                                        let handle_async = handle_for_outcome.clone();
                                        let state_async = Arc::clone(&state_for_outcome);
                                        let acc_id_async = acc_id_for_outcome.clone();
                                        let path_async = path_for_outcome.clone();
                                        handle_for_outcome.spawn(Box::pin(async move {
                                            let password = match touch::read_keychain_password_for(
                                                &acc_id_async,
                                            ) {
                                                Ok(pw) => pw,
                                                Err(msg) => {
                                                    let h = handle_async.clone();
                                                    let _ = h.run_on_main_thread(Box::new(move || {
                                                        macos_embedded_touch::unmount_on_main_thread(
                                                            Some(outcome_gen),
                                                        );
                                                    }));
                                                    handle_async.emit(
                                                        "embedded-touch-result",
                                                        json!({
                                                            "ok": false,
                                                            "account_id": acc_id_async,
                                                            "canceled": false,
                                                            "error": msg,
                                                        }),
                                                    );
                                                    return;
                                                }
                                            };
                                            let open_res = open_account_vault(
                                                &state_async,
                                                &acc_id_async,
                                                &path_async,
                                                &password,
                                                VaultOpening {
                                                    create: false,
                                                    via_master_password: false,
                                                    ensure_personal: true,
                                                    totp_code: None,
                                                },
                                            )
                                            .await;
                                            let h = handle_async.clone();
                                            let _ = h.run_on_main_thread(Box::new(move || {
                                                macos_embedded_touch::unmount_on_main_thread(Some(
                                                    outcome_gen,
                                                ));
                                            }));
                                            if macos_embedded_touch::current_generation()
                                                != outcome_gen
                                            {
                                                return;
                                            }
                                            match open_res {
                                                Ok(_) => {
                                                    handle_async.emit(
                                                        "embedded-touch-result",
                                                        json!({
                                                            "ok": true,
                                                            "account_id": acc_id_async,
                                                        }),
                                                    );
                                                }
                                                Err(msg) => {
                                                    handle_async.emit(
                                                        "embedded-touch-result",
                                                        json!({
                                                            "ok": false,
                                                            "account_id": acc_id_async,
                                                            "canceled": false,
                                                            "error": msg,
                                                        }),
                                                    );
                                                }
                                            }
                                        }));
                                    }
                                    TouchOutcome::Failed { canceled, message } => {
                                        let h = handle_for_outcome.clone();
                                        let _ = h.run_on_main_thread(Box::new(move || {
                                            macos_embedded_touch::unmount_on_main_thread(Some(
                                                outcome_gen,
                                            ));
                                        }));
                                        if macos_embedded_touch::current_generation() != outcome_gen
                                        {
                                            return;
                                        }
                                        handle_for_outcome.emit(
                                            "embedded-touch-result",
                                            json!({
                                                "ok": false,
                                                "account_id": acc_id_for_outcome,
                                                "canceled": canceled,
                                                "error": message,
                                            }),
                                        );
                                    }
                                    TouchOutcome::Unavailable => {
                                        let h = handle_for_outcome.clone();
                                        let _ = h.run_on_main_thread(Box::new(move || {
                                            macos_embedded_touch::unmount_on_main_thread(Some(
                                                outcome_gen,
                                            ));
                                        }));
                                        handle_for_outcome.emit(
                                            "embedded-touch-result",
                                            json!({
                                                "ok": false,
                                                "account_id": acc_id_for_outcome,
                                                "canceled": false,
                                                "unavailable": true,
                                                "error": "Touch ID indisponible sur ce Mac.",
                                            }),
                                        );
                                    }
                                }
                            },
                        );
                    }));
                }));
            }))
            .map_err(|err| format!("Impossible d'initialiser Touch ID intégré : {err}"))?;

        Ok(true)
    }

    pub fn update_rect(app_handle: &Arc<dyn Host>, rect: EmbeddedTouchRect) {
        let handle_for_main = app_handle.clone();
        let view_rect = to_view_rect(rect);
        let _ = app_handle.run_on_main_thread(Box::new(move || {
            let Some(ns_win_ptr) = handle_for_main.main_window_ns_ptr() else {
                return;
            };
            macos_embedded_touch::update_rect_on_main_thread(ns_win_ptr, view_rect);
        }));
    }

    pub fn cancel(app_handle: &Arc<dyn Host>) {
        let _ = macos_embedded_touch::next_generation();
        let _ = app_handle.run_on_main_thread(Box::new(|| {
            macos_embedded_touch::unmount_on_main_thread(None);
        }));
    }
}

#[cfg(not(target_os = "macos"))]
mod imp {
    use std::path::PathBuf;
    use std::sync::Arc;
    use super::EmbeddedTouchRect;
    use crate::AppState;
    use crate::host::Host;

    pub fn is_available() -> bool {
        false
    }

    pub fn start(
        _app_handle: Arc<dyn Host>,
        _state: Arc<AppState>,
        _account_id: String,
        _resolved_path: PathBuf,
        _reason: String,
        _rect: EmbeddedTouchRect,
        _browser_request: Option<String>,
    ) -> Result<bool, String> {
        Ok(false)
    }

    pub fn update_rect(_app_handle: &Arc<dyn Host>, _rect: EmbeddedTouchRect) {}

    pub fn cancel(_app_handle: &Arc<dyn Host>) {}
}

pub fn is_available() -> bool {
    imp::is_available()
}

pub fn start(
    app_handle: Arc<dyn Host>,
    state: Arc<AppState>,
    account_id: String,
    resolved_path: PathBuf,
    reason: String,
    rect: EmbeddedTouchRect,
    browser_request: Option<String>,
) -> Result<bool, String> {
    imp::start(app_handle, state, account_id, resolved_path, reason, rect, browser_request)
}

pub fn update_rect(app_handle: &Arc<dyn Host>, rect: EmbeddedTouchRect) {
    imp::update_rect(app_handle, rect);
}

pub fn cancel(app_handle: &Arc<dyn Host>) {
    imp::cancel(app_handle);
}
