//! System notifications on a Mac, through the Notification Center's own API (UserNotifications).
//!
//! macOS lists an app under System Settings > Notifications once it has asked to send notifications, and only an app
//! running from its bundle (Leeway.app) can ask. The notification plugin uses the older API, which never asks, so
//! Leeway never showed up there. Here the app asks at launch (macOS shows its question once), and sends every
//! notification itself. A binary run outside the bundle (`cargo run`) can't ask; it goes on using the plugin.

use block2::RcBlock;
use objc2::rc::Retained;
use objc2::runtime::{Bool, NSObject, NSObjectProtocol, ProtocolObject};
use objc2::{define_class, msg_send, AnyThread};
use objc2_foundation::{NSBundle, NSError, NSString};
use objc2_user_notifications::{
    UNAuthorizationOptions, UNMutableNotificationContent, UNNotification, UNNotificationPresentationOptions,
    UNNotificationRequest, UNNotificationSound, UNUserNotificationCenter, UNUserNotificationCenterDelegate,
};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::OnceLock;

define_class!(
    // Shows Leeway's notifications while Leeway is the app in front too (macOS hides them then by default).
    #[unsafe(super(NSObject))]
    #[name = "LeewayNotificationDelegate"]
    struct Delegate;

    unsafe impl NSObjectProtocol for Delegate {}

    unsafe impl UNUserNotificationCenterDelegate for Delegate {
        #[unsafe(method(userNotificationCenter:willPresentNotification:withCompletionHandler:))]
        fn will_present(
            &self,
            _center: &UNUserNotificationCenter,
            _notification: &UNNotification,
            handler: &block2::DynBlock<dyn Fn(UNNotificationPresentationOptions)>,
        ) {
            handler.call((UNNotificationPresentationOptions::Banner
                | UNNotificationPresentationOptions::List
                | UNNotificationPresentationOptions::Sound,));
        }
    }
);

impl Delegate {
    fn new() -> Retained<Self> {
        let this = Self::alloc().set_ivars(());
        // SAFETY: NSObject's `init` on a freshly allocated object.
        unsafe { msg_send![super(this), init] }
    }
}

/// Whether this process runs from an app bundle with an identifier: only then does the Notification Center take it.
fn bundled() -> bool {
    static BUNDLED: OnceLock<bool> = OnceLock::new();
    *BUNDLED.get_or_init(|| {
        let main = NSBundle::mainBundle();
        main.bundleIdentifier().is_some() && main.bundlePath().to_string().ends_with(".app")
    })
}

/// Asks macOS once to let Leeway send notifications, which also lists Leeway under System Settings > Notifications.
/// Called at launch; does nothing outside the bundle.
pub fn setup() {
    if !bundled() {
        return;
    }
    let center = UNUserNotificationCenter::currentNotificationCenter();
    // The center keeps only a weak reference, so the delegate lives as long as the app.
    let delegate = Box::leak(Box::new(Delegate::new()));
    center.setDelegate(Some(ProtocolObject::from_ref(&**delegate)));
    let done = RcBlock::new(|_granted: Bool, error: *mut NSError| {
        // SAFETY: the error the center passes is either null or a valid NSError for the length of the call.
        if let Some(e) = unsafe { error.as_ref() } {
            tracing::warn!("asking to send notifications: {}", e.localizedDescription());
        }
    });
    center.requestAuthorizationWithOptions_completionHandler(
        UNAuthorizationOptions::Alert | UNAuthorizationOptions::Sound | UNAuthorizationOptions::Badge,
        &done,
    );
}

/// Shows a notification through the Notification Center. `false` when this process isn't the bundled app, so the
/// caller shows it another way.
pub fn show(title: &str, body: &str) -> bool {
    if !bundled() {
        return false;
    }
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let content = UNMutableNotificationContent::new();
    content.setTitle(&NSString::from_str(title));
    content.setBody(&NSString::from_str(body));
    content.setSound(Some(&UNNotificationSound::defaultSound()));
    let id = format!("leeway-{}-{}", std::process::id(), NEXT.fetch_add(1, Ordering::Relaxed));
    let request =
        UNNotificationRequest::requestWithIdentifier_content_trigger(&NSString::from_str(&id), &content, None);
    let done = RcBlock::new(|error: *mut NSError| {
        // SAFETY: as in `setup`.
        if let Some(e) = unsafe { error.as_ref() } {
            tracing::warn!("showing a notification: {}", e.localizedDescription());
        }
    });
    UNUserNotificationCenter::currentNotificationCenter()
        .addNotificationRequest_withCompletionHandler(&request, Some(&done));
    true
}
