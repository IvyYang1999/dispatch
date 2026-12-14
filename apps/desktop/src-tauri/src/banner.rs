//! System notifications, and what clicking one opens.
//!
//! On macOS a click brings the app forward and says nothing else to it: which notification it
//! was reaches only the notification centre's delegate. (macOS used to "reopen" the app on a
//! click as well; macOS 27 does not, so an app waiting for that sees nothing at all.) So the app
//! delivers its notifications itself there, each carrying the message it is about, and answers
//! the click. Elsewhere, and when the app runs outside its bundle, the notification plugin shows
//! them and a click opens nothing in particular.

use tauri::AppHandle;
use tauri_plugin_notification::NotificationExt;

/// Show a notification. `message` is the dispatch it is about: what a click on it opens.
pub fn show(app: &AppHandle, title: &str, body: &str, message: Option<&str>) {
    #[cfg(target_os = "macos")]
    if mac::show(title, body, message) {
        return;
    }
    let _ = message;
    let _ = app.notification().builder().title(title).body(body).show();
}

/// Answer clicks from now on. Call once, on the main thread; `clicked` runs there with the
/// message of the notification the user clicked, if it was about one.
pub fn on_click(clicked: impl Fn(Option<String>) + Send + Sync + 'static) {
    #[cfg(target_os = "macos")]
    mac::listen(Box::new(clicked));
    #[cfg(not(target_os = "macos"))]
    drop(clicked);
}

/// What a notification is known by: unique among the app's notifications, and ending in the
/// message it is about. (One with the identifier of an earlier one would replace it.)
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
fn identifier(run: u128, n: u64, message: Option<&str>) -> String {
    format!("{run:x}-{n}|{}", message.unwrap_or(""))
}

/// The message a notification with this identifier is about.
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
fn message_of(identifier: &str) -> Option<String> {
    identifier.split_once('|').map(|(_, m)| m).filter(|m| !m.is_empty()).map(str::to_string)
}

#[cfg(target_os = "macos")]
#[allow(deprecated)] // NSUserNotification: what the notification plugin delivers with as well
mod mac {
    use super::{identifier, message_of};
    use objc2::rc::Retained;
    use objc2::runtime::{NSObject, NSObjectProtocol, ProtocolObject};
    use objc2::{define_class, msg_send, AllocAnyThread};
    use objc2_foundation::{NSBundle, NSString, NSUserNotification, NSUserNotificationCenter, NSUserNotificationCenterDelegate};
    use std::sync::atomic::{AtomicU64, Ordering};
    use std::sync::OnceLock;
    use std::time::{SystemTime, UNIX_EPOCH};

    type Clicked = Box<dyn Fn(Option<String>) + Send + Sync>;

    static CLICKED: OnceLock<Clicked> = OnceLock::new();
    static COUNT: AtomicU64 = AtomicU64::new(0);

    define_class!(
        // SAFETY: NSObject has no subclassing requirements, and `Clicks` does not implement Drop.
        #[unsafe(super(NSObject))]
        #[name = "DispatchNotificationClicks"]
        struct Clicks;

        unsafe impl NSObjectProtocol for Clicks {}

        unsafe impl NSUserNotificationCenterDelegate for Clicks {
            /// The user clicked a notification (or its button).
            #[unsafe(method(userNotificationCenter:didActivateNotification:))]
            fn activated(&self, center: Option<&NSUserNotificationCenter>, note: &NSUserNotification) {
                let id = note.identifier().map(|s| s.to_string()).unwrap_or_default();
                // answered: it does not stay in the notification centre
                if let Some(center) = center {
                    center.removeDeliveredNotification(note);
                }
                if let Some(clicked) = CLICKED.get() {
                    clicked(message_of(&id));
                }
            }
        }
    );

    impl Clicks {
        fn new() -> Retained<Self> {
            let this = Self::alloc().set_ivars(());
            // SAFETY: NSObject's init, on a freshly allocated object
            unsafe { msg_send![super(this), init] }
        }
    }

    /// Whether this process is an app with an identifier of its own. One started outside a
    /// bundle (a development build, a test) has no notification centre to deliver to.
    fn bundled() -> bool {
        NSBundle::mainBundle().bundleIdentifier().is_some()
    }

    /// When this run of the app started, so that its notifications are not taken for those of
    /// an earlier run still listed in the notification centre.
    fn run() -> u128 {
        static RUN: OnceLock<u128> = OnceLock::new();
        *RUN.get_or_init(|| SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_millis()).unwrap_or(0))
    }

    pub fn listen(clicked: Clicked) {
        if !bundled() || CLICKED.set(clicked).is_err() {
            return;
        }
        let delegate = Clicks::new();
        // SAFETY: the centre keeps no reference of its own to its delegate. This one is never
        // released, so it is there for as long as the app runs.
        unsafe { NSUserNotificationCenter::defaultUserNotificationCenter().setDelegate(Some(ProtocolObject::from_ref(&*delegate))) };
        std::mem::forget(delegate);
    }

    /// Deliver it; false when this process cannot (the caller shows it another way).
    pub fn show(title: &str, body: &str, message: Option<&str>) -> bool {
        if !bundled() {
            return false;
        }
        let note = NSUserNotification::new();
        note.setTitle(Some(&NSString::from_str(title)));
        note.setInformativeText(Some(&NSString::from_str(body)));
        let n = COUNT.fetch_add(1, Ordering::Relaxed);
        note.setIdentifier(Some(&NSString::from_str(&identifier(run(), n, message))));
        NSUserNotificationCenter::defaultUserNotificationCenter().deliverNotification(&note);
        true
    }

    #[cfg(test)]
    mod tests {
        use super::*;
        use std::sync::Mutex;

        /// The delegate is a real Objective-C object: the system's own message to it, with a
        /// notification this app would have delivered, reaches the app with the message to open.
        #[test]
        fn a_click_says_which_message_it_was_about() {
            static SEEN: Mutex<Vec<Option<String>>> = Mutex::new(Vec::new());
            assert!(CLICKED.set(Box::new(|m| SEEN.lock().unwrap().push(m))).is_ok());
            let delegate = Clicks::new();
            for message in [Some("d-123"), None] {
                let note = NSUserNotification::new();
                note.setIdentifier(Some(&NSString::from_str(&identifier(run(), 7, message))));
                let none: Option<&NSUserNotificationCenter> = None;
                // SAFETY: the selector the class defines, with the argument types it declares
                let _: () = unsafe { msg_send![&*delegate, userNotificationCenter: none, didActivateNotification: &*note] };
            }
            assert_eq!(*SEEN.lock().unwrap(), vec![Some("d-123".to_string()), None]);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_notification_carries_the_message_it_is_about() {
        assert_eq!(message_of(&identifier(0x18f, 3, Some("abc-1"))).as_deref(), Some("abc-1"));
        assert_eq!(message_of(&identifier(0x18f, 3, None)), None);
        // two about the same message are still two notifications
        assert_ne!(identifier(1, 1, Some("a")), identifier(1, 2, Some("a")));
        assert_ne!(identifier(1, 1, Some("a")), identifier(2, 1, Some("a")));
        // what the plugin or an older version delivered says nothing
        assert_eq!(message_of("0A80DB54-1F2E"), None);
    }
}
