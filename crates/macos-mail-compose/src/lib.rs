//! Opens a new message in the user's default mail app, with recipients, subject, body and
//! attached files, through the system "compose email" sharing service. Nothing is sent: the
//! person reviews the message and sends it themselves.

use std::path::Path;

/// Why a message could not be opened.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ComposeError {
    /// No mail app is set up to compose a message.
    NoMailApp,
    /// Not called on the main thread.
    NotMainThread,
    /// This platform has no such service.
    Unsupported,
}

#[cfg(target_os = "macos")]
mod imp {
    use std::path::Path;

    use objc2::MainThreadMarker;
    use objc2::rc::Retained;
    use objc2::runtime::AnyObject;
    use objc2_app_kit::{NSSharingService, NSSharingServiceNameComposeEmail};
    use objc2_foundation::{NSArray, NSString, NSURL};

    use super::ComposeError;

    pub fn compose(
        to: &[&str],
        subject: &str,
        body: &str,
        attachments: &[&Path],
    ) -> Result<(), ComposeError> {
        if MainThreadMarker::new().is_none() {
            return Err(ComposeError::NotMainThread);
        }
        // SAFETY: the name is a constant exported by AppKit.
        let name = unsafe { NSSharingServiceNameComposeEmail };
        let service = NSSharingService::sharingServiceNamed(name).ok_or(ComposeError::NoMailApp)?;
        let recipients: Vec<Retained<NSString>> = to.iter().map(|addr| NSString::from_str(addr)).collect();
        service.setRecipients(Some(&NSArray::from_retained_slice(&recipients)));
        service.setSubject(Some(&NSString::from_str(subject)));
        let mut items: Vec<Retained<AnyObject>> = vec![Retained::into_super(Retained::into_super(
            NSString::from_str(body),
        ))];
        for path in attachments {
            let url = NSURL::fileURLWithPath(&NSString::from_str(&path.to_string_lossy()));
            items.push(Retained::into_super(Retained::into_super(url)));
        }
        let items = NSArray::from_retained_slice(&items);
        // SAFETY: every item is an NSString or a file NSURL, both of which the compose service
        // accepts (they conform to NSPasteboardWriting), and we are on the main thread.
        if !unsafe { service.canPerformWithItems(Some(&items)) } {
            return Err(ComposeError::NoMailApp);
        }
        // SAFETY: same items as above, checked by canPerformWithItems.
        unsafe { service.performWithItems(&items) };
        Ok(())
    }
}

/// Opens a new message. Must run on the main thread on macOS.
pub fn compose(
    to: &[&str],
    subject: &str,
    body: &str,
    attachments: &[&Path],
) -> Result<(), ComposeError> {
    #[cfg(target_os = "macos")]
    {
        imp::compose(to, subject, body, attachments)
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = (to, subject, body, attachments);
        Err(ComposeError::Unsupported)
    }
}

#[cfg(target_os = "macos")]
pub mod courly;
