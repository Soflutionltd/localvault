use std::ffi::c_void;

#[cfg(target_os = "macos")]
pub mod toolbar;

#[derive(Debug, Clone, Copy)]
pub struct ViewRect {
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
}

#[derive(Debug, Clone)]
pub enum TouchOutcome {
    Success,
    Failed { canceled: bool, message: String },
    Unavailable,
}

#[cfg(target_os = "macos")]
mod imp {
    use std::cell::RefCell;
    use std::ffi::c_void;
    use std::sync::atomic::{AtomicU64, Ordering};

    use block2::RcBlock;
    use objc2::rc::Retained;
    use objc2::runtime::Bool;
    use objc2::{MainThreadMarker, MainThreadOnly};
    use objc2_app_kit::{NSApplication, NSControlSize, NSView, NSWindow, NSWindowOrderingMode};
    use objc2_core_foundation::{CGPoint, CGRect, CGSize};
    use objc2_foundation::{NSError, NSString};
    use objc2_local_authentication::{LAContext, LAError, LAPolicy};
    use objc2_local_authentication_embedded_ui::LAAuthenticationView;

    use super::{TouchOutcome, ViewRect};

    struct ActiveEmbedded {
        generation: u64,
        context: Retained<LAContext>,
        container: Retained<NSView>,
        _view: Retained<LAAuthenticationView>,
    }

    static EMBEDDED_GEN: AtomicU64 = AtomicU64::new(1);

    thread_local! {
        static ACTIVE_EMBEDDED: RefCell<Option<ActiveEmbedded>> = const { RefCell::new(None) };
    }

    fn css_to_appkit_rect(content_view: &NSView, rect: ViewRect) -> CGRect {
        let bounds = content_view.bounds();
        let w = rect.width.max(32.0);
        let h = rect.height.max(32.0);
        let appkit_y = if content_view.isFlipped() {
            rect.y
        } else {
            bounds.size.height - rect.y - h
        };
        CGRect::new(CGPoint::new(rect.x, appkit_y), CGSize::new(w, h))
    }

    fn classify_la_error(err: &NSError) -> (bool, String) {
        let code = err.code();
        if code == LAError::UserCancel.0
            || code == LAError::AppCancel.0
            || code == LAError::SystemCancel.0
            || code == LAError::UserFallback.0
        {
            return (true, "Saisissez votre mot de passe.".to_string());
        }
        if code == LAError::AuthenticationFailed.0 {
            return (
                false,
                "Empreinte non reconnue. Réessayez ou saisissez votre mot de passe."
                    .to_string(),
            );
        }
        if code == LAError::BiometryLockout.0 {
            return (
                false,
                "Touch ID est temporairement verrouillé après trop d'essais. Saisissez votre mot de passe."
                    .to_string(),
            );
        }
        if code == LAError::BiometryNotEnrolled.0 {
            return (
                false,
                "Aucune empreinte Touch ID enregistrée sur ce Mac.".to_string(),
            );
        }
        if code == LAError::BiometryNotAvailable.0 || code == LAError::BiometryDisconnected.0 {
            return (
                false,
                "Touch ID indisponible sur ce Mac. Saisissez votre mot de passe.".to_string(),
            );
        }
        (
            false,
            "Impossible de vérifier Touch ID. Saisissez votre mot de passe.".to_string(),
        )
    }

    pub fn next_generation() -> u64 {
        EMBEDDED_GEN.fetch_add(1, Ordering::SeqCst) + 1
    }

    pub fn current_generation() -> u64 {
        EMBEDDED_GEN.load(Ordering::SeqCst)
    }

    pub fn is_available() -> bool {
        // SAFETY: LAContext::new and canEvaluatePolicy_error are safe to call from any thread
        // for a quick preflight check without presenting UI.
        unsafe {
            let ctx = LAContext::new();
            ctx.canEvaluatePolicy_error(LAPolicy::DeviceOwnerAuthenticationWithBiometrics)
                .is_ok()
        }
    }

    pub fn unmount_on_main_thread(expected_generation: Option<u64>) {
        if MainThreadMarker::new().is_none() {
            return;
        }
        ACTIVE_EMBEDDED.with(|slot| {
            let should_remove = match slot.borrow().as_ref() {
                None => false,
                Some(active) => expected_generation.is_none_or(|g| active.generation == g),
            };
            if should_remove && let Some(active) = slot.borrow_mut().take() {
                // SAFETY: Context is retained and invalidated on the main thread before dropping.
                unsafe {
                    active.context.invalidate();
                }
                active.container.removeFromSuperview();
            }
        });
    }

    /// Mount the native `LAAuthenticationView` inside a clipped, centered container view.
    /// Returns `true` if mounted and ready for `evaluate_on_main_thread`.
    pub fn mount_on_main_thread(
        ns_window_ptr: *mut c_void,
        generation: u64,
        rect: ViewRect,
    ) -> bool {
        let Some(mtm) = MainThreadMarker::new() else {
            return false;
        };
        if EMBEDDED_GEN.load(Ordering::SeqCst) != generation {
            return false;
        }
        unmount_on_main_thread(None);

        if ns_window_ptr.is_null() {
            return false;
        }

        // SAFETY: Caller runs this on the macOS main thread with a live NSWindow pointer from Tauri.
        let ns_window: &NSWindow = unsafe { &*(ns_window_ptr as *const NSWindow) };
        let Some(content_view) = ns_window.contentView() else {
            return false;
        };

        // SAFETY: LAContext creation and preflight check on the main thread.
        let context = unsafe { LAContext::new() };
        if unsafe {
            context.canEvaluatePolicy_error(LAPolicy::DeviceOwnerAuthenticationWithBiometrics)
        }
        .is_err()
        {
            return false;
        }

        // Measured intrinsic sizes on macOS: Regular = 64x64 pt, Small = 32x32 pt (Large = 128x128 pt).
        let control_size = if rect.width >= 60.0 && rect.height >= 60.0 {
            NSControlSize::Regular
        } else {
            NSControlSize::Small
        };

        // SAFETY: LAAuthenticationView is allocated on the main thread and paired with `context`.
        let auth_view = unsafe {
            LAAuthenticationView::initWithContext_controlSize(
                LAAuthenticationView::alloc(mtm),
                &context,
                control_size,
            )
        };

        let frame = css_to_appkit_rect(&content_view, rect);
        let container = NSView::initWithFrame(NSView::alloc(mtm), frame);
        container.setClipsToBounds(true);
        container.addSubview(&auth_view);

        // LAAuthenticationView ships with translatesAutoresizingMaskIntoConstraints = false
        // and internal width/aspect constraints, so center it cleanly inside `container`.
        auth_view
            .centerXAnchor()
            .constraintEqualToAnchor(&container.centerXAnchor())
            .setActive(true);
        auth_view
            .centerYAnchor()
            .constraintEqualToAnchor(&container.centerYAnchor())
            .setActive(true);

        content_view.addSubview_positioned_relativeTo(
            &container,
            NSWindowOrderingMode::Above,
            None,
        );
        content_view.layoutSubtreeIfNeeded();

        let app = NSApplication::sharedApplication(mtm);
        if app.isActive() && !ns_window.isKeyWindow() {
            ns_window.makeKeyAndOrderFront(None);
        }

        ACTIVE_EMBEDDED.with(|slot| {
            *slot.borrow_mut() = Some(ActiveEmbedded {
                generation,
                context,
                container,
                _view: auth_view,
            });
        });

        true
    }

    /// Start biometric evaluation on the already-mounted and laid-out `LAAuthenticationView`.
    pub fn evaluate_on_main_thread(
        ns_window_ptr: *mut c_void,
        generation: u64,
        reason: &str,
        on_outcome: impl Fn(u64, TouchOutcome) + Send + Sync + 'static,
    ) {
        let Some(mtm) = MainThreadMarker::new() else {
            return;
        };
        if EMBEDDED_GEN.load(Ordering::SeqCst) != generation {
            return;
        }

        let context_opt = ACTIVE_EMBEDDED.with(|slot| {
            let borrow = slot.borrow();
            let active = borrow.as_ref()?;
            if active.generation != generation {
                return None;
            }
            active.container.layoutSubtreeIfNeeded();
            Some(active.context.clone())
        });

        let Some(context) = context_opt else {
            return;
        };

        let app = NSApplication::sharedApplication(mtm);
        if !app.isActive() {
            on_outcome(
                generation,
                TouchOutcome::Failed {
                    canceled: true,
                    message: "Fenêtre inactive.".to_string(),
                },
            );
            return;
        }

        if !ns_window_ptr.is_null() {
            // SAFETY: Caller runs this on the macOS main thread with a live NSWindow pointer from Tauri.
            let ns_window: &NSWindow = unsafe { &*(ns_window_ptr as *const NSWindow) };
            if !ns_window.isKeyWindow() {
                ns_window.makeKeyAndOrderFront(None);
            }
        }

        let reply = RcBlock::new(move |success: Bool, err_ptr: *mut NSError| {
            if EMBEDDED_GEN.load(Ordering::SeqCst) != generation {
                return;
            }
            if success.as_bool() {
                on_outcome(generation, TouchOutcome::Success);
            } else {
                let (canceled, message) = if !err_ptr.is_null() {
                    // SAFETY: `err_ptr` is non-null and valid for the duration of the ObjC reply block.
                    let ns_err = unsafe { &*err_ptr };
                    classify_la_error(ns_err)
                } else {
                    (
                        false,
                        "Vérification Touch ID refusée. Saisissez votre mot de passe."
                            .to_string(),
                    )
                };
                on_outcome(generation, TouchOutcome::Failed { canceled, message });
            }
        });

        let ns_reason = NSString::from_str(reason);
        // SAFETY: `context` is retained in `ACTIVE_EMBEDDED` for the entire evaluation lifetime,
        // and `LAAuthenticationView` is attached, laid out, and visible in `content_view`.
        unsafe {
            context.evaluatePolicy_localizedReason_reply(
                LAPolicy::DeviceOwnerAuthenticationWithBiometrics,
                &ns_reason,
                &reply,
            );
        }
    }

    pub fn update_rect_on_main_thread(ns_window_ptr: *mut c_void, rect: ViewRect) {
        if MainThreadMarker::new().is_none() || ns_window_ptr.is_null() {
            return;
        }
        // SAFETY: Caller runs this on the macOS main thread with a live NSWindow pointer from Tauri.
        let ns_window: &NSWindow = unsafe { &*(ns_window_ptr as *const NSWindow) };
        let Some(content_view) = ns_window.contentView() else {
            return;
        };
        let frame = css_to_appkit_rect(&content_view, rect);
        ACTIVE_EMBEDDED.with(|slot| {
            if let Some(active) = slot.borrow().as_ref() {
                active.container.setFrame(frame);
                active.container.layoutSubtreeIfNeeded();
            }
        });
    }
}

#[cfg(not(target_os = "macos"))]
mod imp {
    use std::ffi::c_void;

    use super::{TouchOutcome, ViewRect};

    pub fn next_generation() -> u64 {
        0
    }

    pub fn current_generation() -> u64 {
        0
    }

    pub fn is_available() -> bool {
        false
    }

    pub fn unmount_on_main_thread(_expected_generation: Option<u64>) {}

    pub fn mount_on_main_thread(
        _ns_window_ptr: *mut c_void,
        _generation: u64,
        _rect: ViewRect,
    ) -> bool {
        false
    }

    pub fn evaluate_on_main_thread(
        _ns_window_ptr: *mut c_void,
        generation: u64,
        _reason: &str,
        on_outcome: impl Fn(u64, TouchOutcome) + Send + Sync + 'static,
    ) {
        on_outcome(generation, TouchOutcome::Unavailable);
    }

    pub fn update_rect_on_main_thread(_ns_window_ptr: *mut c_void, _rect: ViewRect) {}
}

pub fn next_generation() -> u64 {
    imp::next_generation()
}

pub fn current_generation() -> u64 {
    imp::current_generation()
}

pub fn is_available() -> bool {
    imp::is_available()
}

pub fn unmount_on_main_thread(expected_generation: Option<u64>) {
    imp::unmount_on_main_thread(expected_generation);
}

pub fn mount_on_main_thread(
    ns_window_ptr: *mut c_void,
    generation: u64,
    rect: ViewRect,
) -> bool {
    imp::mount_on_main_thread(ns_window_ptr, generation, rect)
}

pub fn evaluate_on_main_thread(
    ns_window_ptr: *mut c_void,
    generation: u64,
    reason: &str,
    on_outcome: impl Fn(u64, TouchOutcome) + Send + Sync + 'static,
) {
    imp::evaluate_on_main_thread(ns_window_ptr, generation, reason, on_outcome);
}

pub fn update_rect_on_main_thread(ns_window_ptr: *mut c_void, rect: ViewRect) {
    imp::update_rect_on_main_thread(ns_window_ptr, rect);
}
