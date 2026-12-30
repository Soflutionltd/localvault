//! A non-activating panel over the extension's fingerprint slot. Only use
//! window metadata: no screen contents, window names or accessibility access.
use block2::RcBlock;
use objc2::{MainThreadMarker, MainThreadOnly, rc::Retained, runtime::Bool};
use objc2_app_kit::{
    NSBackingStoreType, NSColor, NSControlSize, NSPanel, NSPopUpMenuWindowLevel, NSScreen,
    NSWindowStyleMask, NSWorkspace,
};
use objc2_core_foundation::{
    CFArray, CFDictionary, CFNumber, CFString, CFType, CGPoint, CGRect, CGSize,
};
use objc2_core_graphics::{
    CGRectMakeWithDictionaryRepresentation, CGWindowListCopyWindowInfo, CGWindowListOption,
    kCGWindowBounds, kCGWindowNumber, kCGWindowOwnerPID,
};
use objc2_foundation::{NSError, NSString};
use objc2_local_authentication::{LAContext, LAPolicy};
use objc2_local_authentication_embedded_ui::LAAuthenticationView;
use std::cell::RefCell;

struct Prompt {
    window: Retained<NSPanel>,
    context: Retained<LAContext>,
    anchor: (i32, CGRect),
}

thread_local! {
    static PROMPT: RefCell<Option<Prompt>> = const { RefCell::new(None) };
}

fn anchor(width: f64, height: f64) -> Option<(i32, CGRect)> {
    let browser = NSWorkspace::sharedWorkspace().frontmostApplication()?;
    if !matches!(
        browser.bundleIdentifier()?.to_string().as_str(),
        "com.google.Chrome"
            | "com.google.Chrome.beta"
            | "com.google.Chrome.canary"
            | "org.chromium.Chromium"
            | "com.brave.Browser"
            | "com.microsoft.edgemac"
            | "company.thebrowser.Browser"
            | "com.vivaldi.Vivaldi"
            | "com.operasoftware.Opera"
    ) {
        return None;
    }
    let owner = browser.processIdentifier();
    let windows = CGWindowListCopyWindowInfo(CGWindowListOption::OptionOnScreenOnly, 0)?;
    // SAFETY: CoreGraphics returns an immutable array of window dictionaries
    // with CFString keys and CFType values, retained by `windows`.
    let list = unsafe {
        &*std::ptr::from_ref(&*windows).cast::<CFArray<CFDictionary<CFString, CFType>>>()
    };
    let mut matching = list.iter().filter_map(|entry| {
        // SAFETY: these exported constants are available since macOS 10.5.
        let (pid, bounds, number) =
            unsafe { (kCGWindowOwnerPID, kCGWindowBounds, kCGWindowNumber) };
        if entry.get(pid)?.downcast_ref::<CFNumber>()?.as_i32()? != owner {
            return None;
        }
        let dict = entry.get(bounds)?;
        let mut frame = CGRect::default();
        // SAFETY: the dictionary is retained and frame is valid writable storage.
        if !unsafe {
            CGRectMakeWithDictionaryRepresentation(
                Some(dict.downcast_ref::<CFDictionary>()?),
                &mut frame,
            )
        } {
            return None;
        }
        // Chromium includes its border and toolbar arrow in the outer frame.
        if !(0.0..=32.0).contains(&(frame.size.width - width))
            || !(0.0..=40.0).contains(&(frame.size.height - height))
        {
            return None;
        }
        Some((
            entry.get(number)?.downcast_ref::<CFNumber>()?.as_i32()?,
            frame,
        ))
    });
    let first = matching.next()?;
    matching.next().is_none().then_some(first)
}

fn placement(frame: CGRect, primary_height: f64, bottom: f64) -> CGRect {
    CGRect::new(
        CGPoint::new(
            frame.origin.x + frame.size.width / 2.0 - 32.0,
            primary_height - frame.origin.y - frame.size.height + bottom - 32.0,
        ),
        CGSize::new(64.0, 64.0),
    )
}

pub fn start(
    width: f64,
    height: f64,
    bottom: f64,
    reply: impl Fn(bool) + Send + Sync + 'static,
) -> bool {
    let Some(mtm) = MainThreadMarker::new() else {
        return false;
    };
    if !(300.0..=800.0).contains(&width)
        || !(240.0..=600.0).contains(&height)
        || !(32.0..=height - 32.0).contains(&bottom)
    {
        return false;
    }
    let Some(target) = anchor(width, height) else {
        return false;
    };
    let Some(primary) = NSScreen::screens(mtm).firstObject() else {
        return false;
    };
    let frame = placement(target.1, primary.frame().size.height, bottom);
    let panel = NSPanel::initWithContentRect_styleMask_backing_defer(
        NSPanel::alloc(mtm),
        frame,
        NSWindowStyleMask::NonactivatingPanel,
        NSBackingStoreType::Buffered,
        false,
    );
    panel.setHidesOnDeactivate(false);
    panel.setIgnoresMouseEvents(true);
    panel.setOpaque(false);
    panel.setBackgroundColor(Some(&NSColor::clearColor()));
    panel.setHasShadow(false);
    panel.setLevel(NSPopUpMenuWindowLevel + 1);
    // SAFETY: the context and its paired view are created on the main thread
    // and retained until finish invalidates the context and hides the panel.
    let context = unsafe { LAContext::new() };
    let view = unsafe {
        LAAuthenticationView::initWithContext_controlSize(
            LAAuthenticationView::alloc(mtm),
            &context,
            NSControlSize::Regular,
        )
    };
    panel.setContentView(Some(&view));
    panel.orderFrontRegardless();
    view.layoutSubtreeIfNeeded();
    PROMPT.with(|slot| {
        slot.replace(Some(Prompt {
            window: panel,
            context: context.clone(),
            anchor: target,
        }))
    });
    let callback = RcBlock::new(move |success: Bool, _: *mut NSError| reply(success.as_bool()));
    // SAFETY: LAContext copies the callback and owns the evaluation.
    unsafe {
        context.evaluatePolicy_localizedReason_reply(
            LAPolicy::DeviceOwnerAuthenticationWithBiometrics,
            &NSString::from_str("Unlock LocalVault"),
            &callback,
        );
    }
    true
}

pub fn visible(width: f64, height: f64) -> bool {
    PROMPT.with(|slot| {
        slot.borrow()
            .as_ref()
            .is_some_and(|p| anchor(width, height) == Some(p.anchor))
    })
}

pub fn finish() {
    PROMPT.with(|slot| {
        if let Some(prompt) = slot.take() {
            // SAFETY: the context is retained until invalidation on the main thread.
            unsafe {
                prompt.context.invalidate();
            }
            prompt.window.orderOut(None);
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn centres_on_displays_left_and_above_primary() {
        for (x, y) in [(-1200., 45.), (200., -900.), (700., 60.)] {
            let frame = CGRect::new(CGPoint::new(x, y), CGSize::new(602., 462.));
            let panel = placement(frame, 1000., 140.);
            assert_eq!(panel.origin.x + 32., x + 301.);
            assert_eq!(panel.origin.y + 32., 1000. - y - 462. + 140.);
        }
    }
}
