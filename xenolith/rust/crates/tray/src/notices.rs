//! Notifications on macOS. From Xenolith.app they are Xenolith's own, with its name and icon: macOS
//! asks once whether it may show them. A tray that runs outside its app has no identity to show, and
//! there osascript does it, in Script Editor's name.

use block2::RcBlock;
use objc2::runtime::Bool;
use objc2_foundation::{NSBundle, NSError, NSString};
use objc2_user_notifications::{UNAuthorizationOptions, UNMutableNotificationContent, UNNotificationRequest, UNUserNotificationCenter};
use std::sync::atomic::{AtomicBool, Ordering};

/// macOS wouldn't take notifications from this app at all (not: the person said no).
static UNUSABLE: AtomicBool = AtomicBool::new(false);

/// UNUserNotificationCenter ends a program that has no bundle, so this is asked first.
fn in_app() -> bool {
    NSBundle::mainBundle().bundleIdentifier().is_some()
}

/// Asks macOS to let Xenolith notify. The person sees the question once.
pub fn ask() {
    if !in_app() {
        return;
    }
    let done = RcBlock::new(|_granted: Bool, error: *mut NSError| {
        if !error.is_null() {
            // SAFETY: macOS gives an error object, or null.
            eprintln!("notifications: {}", unsafe { &*error }.localizedDescription());
        }
    });
    UNUserNotificationCenter::currentNotificationCenter().requestAuthorizationWithOptions_completionHandler(UNAuthorizationOptions::Alert, &done);
}

/// Shows a notification; false when osascript has to.
pub fn show(title: &str, text: &str) -> bool {
    if !in_app() || UNUSABLE.load(Ordering::Relaxed) {
        return false;
    }
    let content = UNMutableNotificationContent::new();
    content.setTitle(&NSString::from_str(title));
    content.setBody(&NSString::from_str(text));
    // One at a time: a later state of the service takes the place of the one before.
    let request = UNNotificationRequest::requestWithIdentifier_content_trigger(&NSString::from_str("dev.xenolith.notice"), &content, None);
    let done = RcBlock::new(|error: *mut NSError| {
        if !error.is_null() {
            // SAFETY: as above.
            let e = unsafe { &*error };
            eprintln!("notifications: {}", e.localizedDescription());
            // 1: the person turned them off, which is theirs to do.
            if e.code() != 1 {
                UNUSABLE.store(true, Ordering::Relaxed);
            }
        }
    });
    UNUserNotificationCenter::currentNotificationCenter().addNotificationRequest_withCompletionHandler(&request, Some(&done));
    true
}
