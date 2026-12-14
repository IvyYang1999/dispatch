//! Waking a Claude app session. A Claude Code session in the Claude app that is not running
//! takes a message only when a turn starts, and the app has no way in from outside that starts
//! one: its links open a session but carry no words into it. So Dispatch puts the waiting
//! messages into the session's message box as its next prompt (under a line that says Dispatch
//! typed them) and sends it, through the macOS accessibility interface: the words are set
//! straight into the box and the app's own Send button is pressed. No key is pressed, the
//! clipboard is not touched, and the Claude app need not be in front. The hook then knows the
//! messages are in that turn.
//!
//! Two callers. The user presses Wake in the reminder: the session was opened in front, and
//! stays there. Or the app does it by itself (`behind`): the session is opened behind whatever
//! the user has in front, and afterwards the window is put back on the session it showed.
//!
//! This needs the Accessibility permission on macOS, which the user gives in System Settings.
//! Only the Claude app is ever touched. What is checked, by what the Claude app says about its
//! window, before anything is put anywhere:
//! - the window shows the session asked for (its page's address ends in the session's id);
//! - the box is the one the app calls "Prompt", and it is empty: words the user has not sent
//!   stay theirs, in that session and in the one the window is about to leave;
//! - the screen is not locked and the app shows no dialog or sheet;
//! - by itself only: the window is not in the Dock, and it shows a session, so that it can be
//!   put back on it.
//! The line counts as put in once the box holds words, and as sent once the box is empty
//! again. Words that could not be sent are taken back out.
//!
//! Where the direct way does not take (a later Claude that names things differently), the old
//! way, with keys sent to the Claude process only and each pressed only while the box has the
//! keyboard (put there through the same interface): Return where the Send button is not
//! found; and, only when the user asked from the reminder, the line pasted, with the clipboard
//! put back. By itself the app never touches the clipboard: the user may be copying something.
//!
//! Seen from outside the Claude app on 2026-12-14 (runs from Terminal): opening a session
//! leaves the keyboard where it was; a link opened with `open -g` leaves the app behind; and
//! with the app behind, all of these delivered a long message whole: words set into the box
//! and Send pressed, words set and Return sent to the process, and paste with Return. A letter
//! key goes through the user's input method (pinyin turns it into candidates), so no letter is
//! ever typed.

/// The Claude app.
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
pub const CLAUDE: &str = "com.anthropic.claudefordesktop";

#[cfg(target_os = "macos")]
mod mac {
    use super::CLAUDE;
    use core_foundation::array::CFArray;
    use core_foundation::base::{CFType, CFTypeRef, TCFType};
    use core_foundation::boolean::CFBoolean;
    use core_foundation::dictionary::{CFDictionary, CFDictionaryRef};
    use core_foundation::string::{CFString, CFStringRef};
    use core_foundation::url::CFURL;
    use core_graphics::event::{CGEvent, CGEventFlags, CGKeyCode};
    use core_graphics::event_source::{CGEventSource, CGEventSourceStateID};
    use objc2::runtime::AnyObject;
    use objc2::{class, msg_send};
    use std::ffi::{CStr, CString};
    use std::time::{Duration, Instant};

    type AXUIElementRef = *const std::ffi::c_void;

    #[link(name = "ApplicationServices", kind = "framework")]
    extern "C" {
        fn AXIsProcessTrusted() -> bool;
        fn AXIsProcessTrustedWithOptions(options: CFDictionaryRef) -> bool;
        static kAXTrustedCheckOptionPrompt: CFStringRef;
        fn AXUIElementCreateApplication(pid: i32) -> AXUIElementRef;
        fn AXUIElementCopyAttributeValue(element: AXUIElementRef, attribute: CFStringRef, value: *mut CFTypeRef) -> i32;
        fn AXUIElementSetAttributeValue(element: AXUIElementRef, attribute: CFStringRef, value: CFTypeRef) -> i32;
        fn AXUIElementPerformAction(element: AXUIElementRef, action: CFStringRef) -> i32;
    }

    #[link(name = "CoreGraphics", kind = "framework")]
    extern "C" {
        fn CGSessionCopyCurrentDictionary() -> CFDictionaryRef;
        fn CGEventSourceSecondsSinceLastEventType(state: u32, event_type: u32) -> f64;
    }

    /// `kCGEventSourceStateHIDSystemState` and `kCGEventKeyDown`.
    const HID_SYSTEM_STATE: u32 = 1;
    const KEY_DOWN: u32 = 10;

    /// Whether the screen is locked (or the login window is up): nothing can be typed then.
    fn screen_locked() -> bool {
        // SAFETY: a dictionary we own (create rule), read and released here
        unsafe {
            let d = CGSessionCopyCurrentDictionary();
            if d.is_null() {
                return false;
            }
            let dict: CFDictionary<CFString, CFType> = CFDictionary::wrap_under_create_rule(d);
            dict.find(CFString::from_static_string("CGSSessionScreenIsLocked")).and_then(|v| v.downcast::<CFBoolean>()).map(bool::from).unwrap_or(false)
        }
    }

    /// Wait until no key has been pressed for `quiet`, for at most `max`: the user typing
    /// somewhere would have their keys land in the Claude app too, or the line in what they type.
    fn keys_quiet(quiet: Duration, max: Duration) -> bool {
        let start = Instant::now();
        loop {
            // SAFETY: a plain query of the event system
            let since = unsafe { CGEventSourceSecondsSinceLastEventType(HID_SYSTEM_STATE, KEY_DOWN) };
            if since >= quiet.as_secs_f64() {
                return true;
            }
            if start.elapsed() > max {
                return false;
            }
            std::thread::sleep(Duration::from_millis(100));
        }
    }

    /// An attribute of an accessibility element, as a CF object we own.
    fn attribute(element: AXUIElementRef, name: &'static str) -> Option<CFType> {
        let mut value: CFTypeRef = std::ptr::null();
        let key = CFString::from_static_string(name);
        // SAFETY: `element` is a live AXUIElement; a value it hands back follows the create rule
        let err = unsafe { AXUIElementCopyAttributeValue(element, key.as_concrete_TypeRef(), &mut value) };
        // SAFETY: a non-null value is a CF object we now own
        (err == 0 && !value.is_null()).then(|| unsafe { CFType::wrap_under_create_rule(value) })
    }

    /// Whether the Claude app's front window is a dialog, or has a sheet over it: the line
    /// would go into that, not into the session.
    fn dialog_up(pid: i32) -> bool {
        // SAFETY: an element we own for the app, released when `app` drops
        let app = unsafe { AXUIElementCreateApplication(pid) };
        if app.is_null() {
            return false;
        }
        // SAFETY: AXUIElementCreateApplication follows the create rule
        let app = unsafe { CFType::wrap_under_create_rule(app as CFTypeRef) };
        let Some(window) = attribute(app.as_CFTypeRef(), "AXFocusedWindow") else { return false };
        let w = window.as_CFTypeRef();
        let subrole = attribute(w, "AXSubrole").and_then(|v| v.downcast::<CFString>()).map(|s| s.to_string()).unwrap_or_default();
        let modal = attribute(w, "AXModal").and_then(|v| v.downcast::<CFBoolean>()).map(bool::from).unwrap_or(false);
        let sheets = attribute(w, "AXSheets").and_then(|v| v.downcast::<CFArray>()).map(|a| a.len() > 0).unwrap_or(false);
        modal || sheets || matches!(subrole.as_str(), "AXDialog" | "AXSystemDialog")
    }

    /// The Claude app as an accessibility element we own.
    fn app_element(pid: i32) -> Option<CFType> {
        // SAFETY: AXUIElementCreateApplication follows the create rule; null is checked
        unsafe {
            let app = AXUIElementCreateApplication(pid);
            (!app.is_null()).then(|| CFType::wrap_under_create_rule(app as CFTypeRef))
        }
    }

    /// Ask the Claude app to describe what is in its window. It is an Electron app: until
    /// something asks, it says nothing about what its window holds, and nothing could be
    /// checked. Asking is what assistive tools do; it changes nothing the user sees.
    fn describe(pid: i32) {
        let Some(app) = app_element(pid) else { return };
        let key = CFString::from_static_string("AXManualAccessibility");
        // SAFETY: a live element, a CFString and a CFBoolean that outlive the call
        unsafe { AXUIElementSetAttributeValue(app.as_CFTypeRef(), key.as_concrete_TypeRef(), CFBoolean::true_value().as_CFTypeRef()) };
    }

    fn word(element: AXUIElementRef, name: &'static str) -> String {
        attribute(element, name).and_then(|v| v.downcast::<CFString>()).map(|s| s.to_string()).unwrap_or_default()
    }

    const NOT_SHOWN: &str = "the Claude app's window is not showing this session";
    const NOT_IN_THE_BOX: &str = "the keyboard is not in the Claude app's message box";

    /// Whether what has the keyboard is the box a message to `session` is typed in, by what
    /// the Claude app says about it (seen 2026-12-14 with Claude 18.35363): a text area it
    /// calls "Prompt", on a page whose address ends in the session's own id (`local_…`). The
    /// address tells the session from any other the window may show instead, and the app's own
    /// page from one in its browser pane, which can have a "Prompt" box too; the name tells
    /// the message box from the terminal panel. When a later Claude says these differently,
    /// nothing is typed.
    fn judge(role: &str, label: &str, page: &str, session: &str) -> Result<(), &'static str> {
        let shown = session.len() >= 12 && page.split(['/', '?', '#', '&', '=']).any(|part| part.eq_ignore_ascii_case(session));
        match (shown, role == "AXTextArea" && label == "Prompt") {
            (false, _) => Err(NOT_SHOWN),
            (true, false) => Err(NOT_IN_THE_BOX),
            (true, true) => Ok(()),
        }
    }

    /// The address of the page `element` is on.
    fn page(element: &CFType) -> String {
        let mut at = Some(element.clone());
        for _ in 0..80 {
            let Some(e) = at else { break };
            if word(e.as_CFTypeRef(), "AXRole") == "AXWebArea" {
                return attribute(e.as_CFTypeRef(), "AXURL").and_then(|v| v.downcast::<CFURL>()).map(|u| u.get_string().to_string()).unwrap_or_default();
            }
            at = attribute(e.as_CFTypeRef(), "AXParent");
        }
        String::new()
    }

    /// The message box of `session` (the Claude app's id for it), when the window shows that
    /// session and the box has the keyboard.
    fn message_box(pid: i32, session: &str) -> Result<CFType, &'static str> {
        let focused = app_element(pid).and_then(|app| attribute(app.as_CFTypeRef(), "AXFocusedUIElement")).ok_or(NOT_IN_THE_BOX)?;
        let f = focused.as_CFTypeRef();
        judge(&word(f, "AXRole"), &word(f, "AXDescription"), &page(&focused), session)?;
        Ok(focused)
    }

    fn set(element: &CFType, name: &'static str, value: CFTypeRef) -> bool {
        let key = CFString::from_static_string(name);
        // SAFETY: a live element, and a key and a value that outlive the call
        unsafe { AXUIElementSetAttributeValue(element.as_CFTypeRef(), key.as_concrete_TypeRef(), value) == 0 }
    }

    fn perform(element: &CFType, action: &'static str) -> bool {
        let action = CFString::from_static_string(action);
        // SAFETY: a live element and a CFString that outlives the call
        unsafe { AXUIElementPerformAction(element.as_CFTypeRef(), action.as_concrete_TypeRef()) == 0 }
    }

    fn children(element: &CFType) -> Vec<CFType> {
        let Some(list) = attribute(element.as_CFTypeRef(), "AXChildren").and_then(|v| v.downcast::<CFArray>()) else { return vec![] };
        // SAFETY: items of a CFArray the element handed us; each is retained here
        list.iter().map(|c| unsafe { CFType::wrap_under_get_rule(*c as CFTypeRef) }).collect()
    }

    /// The Claude app's window: the one with the keyboard, or its main one when the app is
    /// behind others.
    fn window(pid: i32) -> Option<CFType> {
        let app = app_element(pid)?;
        attribute(app.as_CFTypeRef(), "AXFocusedWindow").or_else(|| attribute(app.as_CFTypeRef(), "AXMainWindow"))
    }

    fn wait_for<T>(max: Duration, mut look: impl FnMut() -> Option<T>) -> Option<T> {
        let start = Instant::now();
        loop {
            if let Some(found) = look() {
                return Some(found);
            }
            if start.elapsed() > max {
                return None;
            }
            std::thread::sleep(Duration::from_millis(150));
        }
    }

    /// The message box of `session`, looked for in what the window holds: it need not have the
    /// keyboard. None when the window shows another session.
    fn find_box(element: &CFType, session: &str, depth: usize, seen: &mut usize) -> Option<CFType> {
        *seen += 1;
        if depth > 90 || *seen > 40_000 {
            return None;
        }
        let e = element.as_CFTypeRef();
        if word(e, "AXRole") == "AXTextArea" {
            return judge("AXTextArea", &word(e, "AXDescription"), &page(element), session).is_ok().then(|| element.clone());
        }
        children(element).iter().find_map(|c| find_box(c, session, depth + 1, seen))
    }

    /// The message box of `session` in the Claude app's window, wherever the keyboard is.
    fn the_box(pid: i32, session: &str) -> Option<CFType> {
        window(pid).and_then(|w| find_box(&w, session, 0, &mut 0))
    }

    /// The message box of `session` with the keyboard in it. Opening a session leaves the
    /// keyboard where it was, so when the window shows the session and the keyboard is
    /// elsewhere, the box is asked to take it (through the accessibility interface: no key, no
    /// click). The window is given five seconds to show the session.
    fn take_the_box(pid: i32, session: &str) -> Result<CFType, &'static str> {
        let start = Instant::now();
        let mut why = NOT_SHOWN;
        loop {
            if let Ok(found) = message_box(pid, session) {
                return Ok(found);
            }
            if let Some(found) = the_box(pid, session) {
                why = NOT_IN_THE_BOX;
                set(&found, "AXFocused", CFBoolean::true_value().as_CFTypeRef());
            }
            if start.elapsed() > Duration::from_secs(5) {
                return Err(why);
            }
            std::thread::sleep(Duration::from_millis(300));
        }
    }

    /// Whether the box holds no words: an empty one holds a line end. What it holds is looked
    /// at for this only, and kept nowhere.
    fn empty(message_box: &CFType) -> bool {
        attribute(message_box.as_CFTypeRef(), "AXValue").and_then(|v| v.downcast::<CFString>()).is_some_and(|v| v.to_string().trim().is_empty())
    }

    /// Wait for the pasted line to show in the box, which was empty. A key the app did not
    /// take leaves the box as it was, and then Return must not follow.
    fn arrived(pid: i32, session: &str) -> Result<(), String> {
        let start = Instant::now();
        loop {
            if message_box(pid, session).is_ok_and(|b| !empty(&b)) {
                return Ok(());
            }
            if start.elapsed() > Duration::from_millis(1500) {
                return Err("the line did not arrive in the Claude app's message box".into());
            }
            std::thread::sleep(Duration::from_millis(100));
        }
    }

    const KEY_V: CGKeyCode = 9;
    const KEY_RETURN: CGKeyCode = 36;

    /// Whether macOS lets Dispatch post key presses to other apps. With `ask`, macOS shows its
    /// own window that sends the user to System Settings (and lists Dispatch there).
    pub fn trusted(ask: bool) -> bool {
        // SAFETY: plain calls into ApplicationServices; the dictionary outlives the call
        unsafe {
            if !ask {
                return AXIsProcessTrusted();
            }
            let key = CFString::wrap_under_get_rule(kAXTrustedCheckOptionPrompt);
            let options = CFDictionary::from_CFType_pairs(&[(key.as_CFType(), CFBoolean::true_value().as_CFType())]);
            AXIsProcessTrustedWithOptions(options.as_concrete_TypeRef())
        }
    }

    fn text(s: *mut AnyObject) -> Option<String> {
        if s.is_null() {
            return None;
        }
        // SAFETY: `s` is an NSString; UTF8String lives as long as it does, and is copied here
        unsafe {
            let p: *const std::os::raw::c_char = msg_send![s, UTF8String];
            (!p.is_null()).then(|| CStr::from_ptr(p).to_string_lossy().into_owned())
        }
    }

    fn ns_string(s: &str) -> *mut AnyObject {
        let c = CString::new(s.replace('\0', "")).unwrap_or_default();
        // SAFETY: an autoreleased NSString copied from a valid C string
        unsafe { msg_send![class!(NSString), stringWithUTF8String: c.as_ptr()] }
    }

    /// The app in front, by bundle id, and its process id.
    fn front() -> Option<(String, i32)> {
        // SAFETY: NSWorkspace may be asked from any thread
        unsafe {
            let ws: *mut AnyObject = msg_send![class!(NSWorkspace), sharedWorkspace];
            if ws.is_null() {
                return None;
            }
            let app: *mut AnyObject = msg_send![ws, frontmostApplication];
            if app.is_null() {
                return None;
            }
            let id: *mut AnyObject = msg_send![app, bundleIdentifier];
            let pid: i32 = msg_send![app, processIdentifier];
            Some((text(id)?, pid))
        }
    }

    /// What is on the clipboard: every item, every type with its bytes.
    type Saved = Vec<Vec<(String, Vec<u8>)>>;

    fn pasteboard() -> *mut AnyObject {
        // SAFETY: the general pasteboard; NSPasteboard may be used off the main thread
        unsafe { msg_send![class!(NSPasteboard), generalPasteboard] }
    }

    fn save() -> Saved {
        let mut out = vec![];
        // SAFETY: reading the pasteboard's items; every object is checked before use
        unsafe {
            let pb = pasteboard();
            let items: *mut AnyObject = msg_send![pb, pasteboardItems];
            if items.is_null() {
                return out;
            }
            let n: usize = msg_send![items, count];
            for i in 0..n {
                let item: *mut AnyObject = msg_send![items, objectAtIndex: i];
                let types: *mut AnyObject = msg_send![item, types];
                if types.is_null() {
                    continue;
                }
                let mut kept = vec![];
                let m: usize = msg_send![types, count];
                for j in 0..m {
                    let ty: *mut AnyObject = msg_send![types, objectAtIndex: j];
                    let data: *mut AnyObject = msg_send![item, dataForType: ty];
                    let (Some(name), false) = (text(ty), data.is_null()) else { continue };
                    let len: usize = msg_send![data, length];
                    let bytes: *const std::ffi::c_void = msg_send![data, bytes];
                    if !bytes.is_null() {
                        kept.push((name, std::slice::from_raw_parts(bytes.cast::<u8>(), len).to_vec()));
                    }
                }
                out.push(kept);
            }
        }
        out
    }

    fn restore(saved: &Saved) {
        // SAFETY: writing fresh pasteboard items built from copies of the saved bytes
        unsafe {
            let pb = pasteboard();
            let _: isize = msg_send![pb, clearContents];
            if saved.is_empty() {
                return;
            }
            let list: *mut AnyObject = msg_send![class!(NSMutableArray), array];
            for kept in saved {
                let item: Option<objc2::rc::Retained<AnyObject>> = msg_send![class!(NSPasteboardItem), new];
                let Some(item) = item else { continue };
                for (ty, bytes) in kept {
                    let data: *mut AnyObject = msg_send![class!(NSData), dataWithBytes: bytes.as_ptr().cast::<std::ffi::c_void>(), length: bytes.len()];
                    let _: bool = msg_send![&*item, setData: data, forType: ns_string(ty)];
                }
                let _: () = msg_send![list, addObject: &*item];
            }
            let _: bool = msg_send![pb, writeObjects: list];
        }
    }

    fn put_text(line: &str) {
        // SAFETY: the pasteboard takes a copy of the string
        unsafe {
            let pb = pasteboard();
            let _: isize = msg_send![pb, clearContents];
            let _: bool = msg_send![pb, setString: ns_string(line), forType: ns_string("public.utf8-plain-text")];
        }
    }

    /// Press a key in the Claude app: sent to its process only, so it lands nowhere else
    /// whatever the user has in front. Checked right before each one: the window shows
    /// `session` and its message box has the keyboard. Anything else, and nothing is pressed.
    fn press(pid: i32, session: &str, key: CGKeyCode, command: bool) -> Result<(), String> {
        message_box(pid, session)?;
        let source = CGEventSource::new(CGEventSourceStateID::HIDSystemState).map_err(|_| "no event source".to_string())?;
        for down in [true, false] {
            let e = CGEvent::new_keyboard_event(source.clone(), key, down).map_err(|_| "no key event".to_string())?;
            if command {
                e.set_flags(CGEventFlags::CGEventFlagCommand);
            }
            e.post_to_pid(pid);
            std::thread::sleep(Duration::from_millis(25));
        }
        Ok(())
    }

    /// The Claude app's process, when it is running.
    fn running() -> Option<i32> {
        objc2::rc::autoreleasepool(|_| {
            // SAFETY: NSRunningApplication may be asked from any thread; every object is checked
            unsafe {
                let apps: *mut AnyObject = msg_send![class!(NSRunningApplication), runningApplicationsWithBundleIdentifier: ns_string(CLAUDE)];
                if apps.is_null() {
                    return None;
                }
                let n: usize = msg_send![apps, count];
                if n == 0 {
                    return None;
                }
                let app: *mut AnyObject = msg_send![apps, objectAtIndex: 0usize];
                let pid: i32 = msg_send![app, processIdentifier];
                (pid > 0).then_some(pid)
            }
        })
    }

    /// Whether the Claude app is the one in front.
    pub fn in_front() -> bool {
        objc2::rc::autoreleasepool(|_| matches!(front(), Some((id, _)) if id == CLAUDE))
    }

    /// The session a page's address names (`…/local_…`), when it is a session's page.
    fn session_in(page: &str) -> Option<String> {
        page.split(['/', '?', '#', '&', '=']).find(|part| part.len() >= 12 && part.get(..6).is_some_and(|p| p.eq_ignore_ascii_case("local_"))).map(str::to_string)
    }

    /// Whether a session id is only what the Claude app's ids are made of: it goes into a link.
    fn plain(session: &str) -> bool {
        session.len() >= 12 && session.chars().all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
    }

    /// The addresses of the pages the window holds: the app's own, and one in its browser pane.
    fn pages(element: &CFType, depth: usize, seen: &mut usize, out: &mut Vec<String>) {
        *seen += 1;
        if depth > 40 || *seen > 4000 {
            return;
        }
        let e = element.as_CFTypeRef();
        if word(e, "AXRole") == "AXWebArea" {
            // a page is one thing: what it holds is not looked through for another
            out.push(attribute(e, "AXURL").and_then(|v| v.downcast::<CFURL>()).map(|u| u.get_string().to_string()).unwrap_or_default());
            return;
        }
        for c in children(element) {
            pages(&c, depth + 1, seen, out);
        }
    }

    /// The session the window shows, when it shows one.
    fn shown(window: &CFType) -> Option<String> {
        let mut all = vec![];
        pages(window, 0, &mut 0, &mut all);
        all.iter().find_map(|p| session_in(p))
    }

    /// Whether the app calls this button its Send button.
    fn is_send(label: &str) -> bool {
        let label = label.trim().to_ascii_lowercase();
        label == "send" || label.starts_with("send ")
    }

    /// The app's own Send button by the message box. Looked for right around the box, climbing
    /// from it only while what is looked through stays small: the conversation above is never
    /// read, and a button in it is never pressed.
    fn send_button(message_box: &CFType) -> Option<CFType> {
        fn find(element: &CFType, depth: usize, seen: &mut usize) -> Option<CFType> {
            *seen += 1;
            if depth > 30 || *seen > 400 {
                return None;
            }
            let e = element.as_CFTypeRef();
            if word(e, "AXRole") == "AXButton" {
                return (is_send(&word(e, "AXDescription")) || is_send(&word(e, "AXTitle"))).then(|| element.clone());
            }
            children(element).iter().find_map(|c| find(c, depth + 1, seen))
        }
        let mut at = attribute(message_box.as_CFTypeRef(), "AXParent");
        for _ in 0..8 {
            let parent = at?;
            let mut seen = 0;
            let found = find(&parent, 0, &mut seen);
            if seen > 150 {
                return None;
            }
            if found.is_some() {
                return found;
            }
            at = attribute(parent.as_CFTypeRef(), "AXParent");
        }
        None
    }

    const DRAFT: &str = "a message box in the Claude app holds words that were not sent";

    /// What the Claude app's window showed before Dispatch changed it: another session, and
    /// whether its message box had the keyboard. Put back afterwards.
    struct Before {
        session: String,
        keyboard: bool,
    }

    /// Whether a line can go into a session behind the user's windows now, and what the window
    /// shows when that is another session. Nothing is changed. Not while the screen is locked,
    /// the app shows a dialog or its window is in the Dock; not while the window shows
    /// something Dispatch could not bring back afterwards (a page that is not a session); and
    /// not while the session in the window has words in its message box the user has not
    /// sent, whether it is the one asked for or the one the window is about to leave.
    fn look(pid: i32, session: &str) -> Result<Option<Before>, String> {
        if screen_locked() {
            return Err("the screen is locked".into());
        }
        if dialog_up(pid) {
            return Err("the Claude app shows a dialog".into());
        }
        // the app answers about its window a moment after it is first asked
        let said = |w: &CFType| {
            let mut all = vec![];
            pages(w, 0, &mut 0, &mut all);
            !all.is_empty()
        };
        let window = wait_for(Duration::from_secs(3), || window(pid).filter(said)).ok_or("the Claude app says nothing about its window")?;
        if attribute(window.as_CFTypeRef(), "AXMinimized").and_then(|v| v.downcast::<CFBoolean>()).is_some_and(|b| b == CFBoolean::true_value()) {
            return Err("the Claude app's window is in the Dock".into());
        }
        let showing = shown(&window).ok_or("the Claude app's window shows a page Dispatch could not bring back")?;
        if find_box(&window, &showing, 0, &mut 0).is_some_and(|b| !empty(&b)) {
            return Err(DRAFT.into());
        }
        if showing.eq_ignore_ascii_case(session) {
            return Ok(None);
        }
        let keyboard = message_box(pid, &showing).is_ok();
        Ok(Some(Before { session: showing, keyboard }))
    }

    /// Open a session in the Claude app's window without bringing the app to the front.
    fn open_behind(session: &str) -> bool {
        std::process::Command::new("open").args(["-g", &format!("claude://code/continue?session={session}")]).status().map(|s| s.success()).unwrap_or(false)
    }

    /// The keys of the old way are pressed in the Claude app: not while the user is typing in it.
    fn quiet(pid: i32) -> Result<(), String> {
        let theirs = matches!(front(), Some((id, p)) if id == CLAUDE && p == pid);
        if theirs && !keys_quiet(Duration::from_millis(700), Duration::from_secs(6)) {
            return Err("keys were being pressed".into());
        }
        Ok(())
    }

    /// The old way of putting the line in: the keyboard is put in the box, and the line pasted.
    /// The clipboard is put back as it was.
    fn paste(pid: i32, session: &str, line: &str) -> Result<(), String> {
        quiet(pid)?;
        if !empty(&take_the_box(pid, session)?) {
            return Err(DRAFT.into());
        }
        objc2::rc::autoreleasepool(|_| {
            let saved = save();
            put_text(line);
            let pasted = press(pid, session, KEY_V, true).and_then(|_| arrived(pid, session));
            std::thread::sleep(Duration::from_millis(400));
            restore(&saved);
            pasted
        })
    }

    /// Put `line` into the message box of `session` and send it. The window gets eight seconds
    /// to show the session. `clipboard`: whether the old way (paste) may be used where setting
    /// the words directly does not take; never when the app does this by itself, since the
    /// user may be copying something elsewhere at that moment.
    fn hand_over(pid: i32, session: &str, line: &str, clipboard: bool) -> Result<(), String> {
        wait_for(Duration::from_secs(8), || the_box(pid, session)).ok_or(NOT_SHOWN)?;
        // a session just opened may still be drawing itself: what is found a moment later counts
        std::thread::sleep(Duration::from_millis(600));
        let message_box = the_box(pid, session).ok_or(NOT_SHOWN)?;
        if !empty(&message_box) {
            return Err(DRAFT.into());
        }
        let holds = || the_box(pid, session).filter(|b| !empty(b));
        let gone = || the_box(pid, session).filter(empty);
        let value = CFString::new(line);
        set(&message_box, "AXValue", value.as_CFTypeRef());
        let mut held = wait_for(Duration::from_millis(1500), holds);
        if held.is_none() {
            if !clipboard {
                return Err("the Claude app's message box did not take the line".into());
            }
            paste(pid, session, line)?;
            held = holds();
        }
        // the app shows its Send button a moment after the box has words
        let button = wait_for(Duration::from_millis(1500), || held.as_ref().and_then(send_button));
        let mut sent = button.is_some_and(|b| perform(&b, "AXPress")) && wait_for(Duration::from_secs(3), gone).is_some();
        if !sent && holds().is_some() {
            sent = quiet(pid).is_ok() && take_the_box(pid, session).is_ok() && press(pid, session, KEY_RETURN, false).is_ok() && wait_for(Duration::from_secs(3), gone).is_some();
        }
        if sent {
            return Ok(());
        }
        // not sent: Dispatch's words do not stay in the user's message box
        if let Some(b) = the_box(pid, session) {
            let nothing = CFString::new("");
            set(&b, "AXValue", nothing.as_CFTypeRef());
        }
        let out = wait_for(Duration::from_millis(1500), gone).is_some();
        Err(if out { "the line was put in the Claude app's message box but could not be sent" } else { "the line is in the Claude app's message box and could not be sent" }.into())
    }

    /// Show again the session the window showed, with the keyboard where it was. Only while
    /// the window still shows the session Dispatch opened: where the user went since is theirs.
    fn put_back(pid: i32, session: &str, before: &Before) {
        let still = window(pid).and_then(|w| shown(&w)).is_some_and(|s| s.eq_ignore_ascii_case(session));
        if !still || !open_behind(&before.session) {
            return;
        }
        if wait_for(Duration::from_secs(5), || the_box(pid, &before.session)).is_some() && before.keyboard {
            let _ = take_the_box(pid, &before.session);
        }
    }

    /// Whether a line could be delivered into `session` behind the user's windows now
    /// (`deliver`, `behind`). Changes nothing the user sees.
    pub fn ready_behind(session: &str) -> Result<(), String> {
        if !trusted(false) {
            return Err("no Accessibility permission".into());
        }
        if !plain(session) {
            return Err(NOT_SHOWN.into());
        }
        let pid = running().ok_or("the Claude app is not running")?;
        describe(pid);
        look(pid, session).map(|_| ())
    }

    /// Put `line` into the Claude app session `session` (the app's own id for it, `local_…`)
    /// as its next prompt, and send it. `behind`: the app does it by itself, behind whatever
    /// the user has in front; the session is opened there, and afterwards the window is put
    /// back on the session it showed. Otherwise the user asked for it from the reminder: the
    /// link was opened in front, and the session stays there.
    pub fn deliver(line: &str, session: &str, behind: bool) -> Result<(), String> {
        if !trusted(false) {
            return Err("no Accessibility permission".into());
        }
        if !plain(session) {
            return Err(NOT_SHOWN.into());
        }
        if behind {
            let pid = running().ok_or("the Claude app is not running")?;
            describe(pid);
            let before = look(pid, session)?;
            if the_box(pid, session).is_none() && !open_behind(session) {
                return Err("the session could not be opened in the Claude app".into());
            }
            let result = hand_over(pid, session, line, false);
            if let Some(before) = &before {
                // the app has the prompt: a moment for it to start the turn, then back
                std::thread::sleep(Duration::from_millis(500));
                put_back(pid, session, before);
            }
            return result;
        }
        let start = Instant::now();
        let pid = loop {
            match front() {
                Some((id, pid)) if id == CLAUDE => break pid,
                _ if start.elapsed() > Duration::from_secs(8) => return Err("the Claude app did not come to the front".into()),
                _ => std::thread::sleep(Duration::from_millis(100)),
            }
        };
        describe(pid);
        if screen_locked() {
            return Err("the screen is locked".into());
        }
        if dialog_up(pid) {
            return Err("the Claude app shows a dialog".into());
        }
        hand_over(pid, session, line, true)
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        #[test]
        fn only_the_message_box_of_the_session_asked_for_is_typed_into() {
            let (session, page) = ("local_0a1b2c3d-1111-4222-8333-444455556666", "https://claude.ai/epitaxy/local_0a1b2c3d-1111-4222-8333-444455556666");
            assert_eq!(judge("AXTextArea", "Prompt", page, session), Ok(()));
            assert_eq!(judge("AXTextArea", "Prompt", &format!("{page}?panel=diff#top"), &session.to_uppercase()), Ok(()));
            // the window shows another session: the line would be sent to the wrong one
            assert_eq!(judge("AXTextArea", "Prompt", "https://claude.ai/epitaxy/local_11ea3326-0000-4000-8000-000000000000", session), Err(NOT_SHOWN));
            // a page in the browser pane with a box of the same name
            assert_eq!(judge("AXTextArea", "Prompt", "https://example.com/chat", session), Err(NOT_SHOWN));
            // a button the user clicked last (Return would press it again), the terminal panel
            // (the line would run as a command), the session's name being changed
            assert_eq!(judge("AXButton", "Run", page, session), Err(NOT_IN_THE_BOX));
            assert_eq!(judge("AXTextArea", "Terminal input", page, session), Err(NOT_IN_THE_BOX));
            assert_eq!(judge("AXTextField", "Prompt", page, session), Err(NOT_IN_THE_BOX));
            // an app that says nothing about its window, and a session whose id is not known
            assert_eq!(judge("", "", "", session), Err(NOT_SHOWN));
            assert_eq!(judge("AXTextArea", "Prompt", "https://claude.ai/epitaxy/", ""), Err(NOT_SHOWN));
            assert_eq!(judge("AXTextArea", "Prompt", page, "local_"), Err(NOT_SHOWN));
        }

        #[test]
        fn a_page_names_its_session_and_a_link_takes_only_an_id() {
            assert_eq!(session_in("https://claude.ai/epitaxy/local_0a1b2c3d-1111-4222-8333-444455556666").as_deref(), Some("local_0a1b2c3d-1111-4222-8333-444455556666"));
            assert_eq!(session_in("https://claude.ai/epitaxy/LOCAL_0a1b2c3d-a226?panel=diff").as_deref(), Some("LOCAL_0a1b2c3d-a226"));
            // the app's other pages, and a page in the browser pane
            assert_eq!(session_in("https://claude.ai/epitaxy"), None);
            assert_eq!(session_in("https://claude.ai/chat/8f2c1c5e-0000-4000-8000-000000000000"), None);
            assert_eq!(session_in("https://example.com/local_"), None);
            assert!(plain("local_0a1b2c3d-1111-4222-8333-444455556666"));
            assert!(!plain("local_0a1b2c3d&x=1 --args"));
            assert!(!plain("local_"));
        }

        #[test]
        fn only_the_send_button_is_pressed() {
            assert!(is_send("Send"));
            assert!(is_send("Send message"));
            assert!(is_send(" send "));
            // what else sits by the message box, or in a conversation
            assert!(!is_send("Talk to Claude"));
            assert!(!is_send("Scroll to bottom"));
            assert!(!is_send("Resend"));
            assert!(!is_send("Sending"));
            assert!(!is_send(""));
        }

        /// Whether this process runs under the Claude app.
        fn inside_claude() -> bool {
            let mut pid = std::process::id().to_string();
            for _ in 0..24 {
                let Ok(out) = std::process::Command::new("ps").args(["-o", "ppid=,comm=", "-p", &pid]).output() else { return false };
                let line = String::from_utf8_lossy(&out.stdout).trim().to_string();
                let Some((parent, comm)) = line.split_once(char::is_whitespace) else { return false };
                if comm.contains("Claude.app") {
                    return true;
                }
                if matches!(parent.trim(), "0" | "1") {
                    return false;
                }
                pid = parent.trim().to_string();
            }
            false
        }

        /// By hand, from outside the Claude app (Terminal), with another app in front: delivers
        /// one test line into the session `DISPATCH_DELIVER_TEST_SESSION` the way the app does
        /// by itself, and says what the window showed before and after. A session of the
        /// Claude app must never run this on its own window.
        #[test]
        #[ignore]
        fn delivers_behind_into_a_real_session() {
            use std::io::Write;
            let session = std::env::var("DISPATCH_DELIVER_TEST_SESSION").expect("DISPATCH_DELIVER_TEST_SESSION");
            let mut report = std::env::var("DISPATCH_DELIVER_TEST_REPORT").ok().and_then(|p| std::fs::File::create(p).ok());
            let mut say = |line: String| {
                eprintln!("{line}");
                if let Some(f) = report.as_mut() {
                    let _ = writeln!(f, "{line}");
                }
            };
            if inside_claude() {
                return say("结果：这次是在 Claude 里面跑的，不算数，什么都没做。".into());
            }
            let short = |s: Option<String>| s.map(|s| s.chars().take(14).collect::<String>()).unwrap_or_else(|| "不是会话页面".into());
            let showing = || running().and_then(window).and_then(|w| shown(&w));
            let before = showing();
            let was_front = in_front();
            let ready = ready_behind(&session);
            say(format!("1 送之前：窗口显示 {}；Claude {}；现在能送：{}", short(before.clone()), if was_front { "在最前面" } else { "在后台" }, ready.clone().map(|_| "能".to_string()).unwrap_or_else(|e| format!("不能（{e}）"))));
            if ready.is_err() {
                return say("结果：现在不能送，什么都没做。".into());
            }
            let line = "（Dispatch 后台送达自检）这是 Dispatch 开发会话自己发的测试消息：用产品里真正的那段代码，在后台把一段话送进这个会话。收到后只需要记下收到了，不用做别的。\n\n第二段：换行、中文标点「」、symbols <>&\"'`$ \\ / 都应原样到达。\n\n最后一行：END-OF-DELIVER-TEST";
            let start = Instant::now();
            let result = deliver(line, &session, true);
            say(format!("2 送达：{}（用时 {:.1} 秒）", result.clone().map(|_| "输入框清空了，看起来发出去了".to_string()).unwrap_or_else(|e| format!("没成（{e}）")), start.elapsed().as_secs_f32()));
            std::thread::sleep(Duration::from_millis(800));
            let after = showing();
            let back = before.is_some() && after.as_deref().map(str::to_lowercase) == before.as_deref().map(str::to_lowercase);
            let same = before.as_deref().is_some_and(|b| b.eq_ignore_ascii_case(&session));
            say(format!("3 送之后：窗口显示 {}（{}）；Claude {}", short(after), if same { "本来就显示着目标会话，没有测到切换和换回" } else if back { "换回了原来的会话" } else if before.is_none() { "原来不是会话页面，没法换回" } else { "没有换回原来的会话" }, if in_front() { "在最前面" } else { "仍在后台" }));
            say(format!("结果：{}", if result.is_ok() { "从输入框看发出去了。到底收到没有，以 Dispatch dev 会话里出现的为准。" } else { "没送成。" }));
        }

        /// By hand, from Terminal: the same behind a locked screen, which the app does not do
        /// (it waits while the screen is locked). Waits for the screen to be locked, then goes
        /// through the steps without that check, to learn whether it could.
        #[test]
        #[ignore]
        fn what_happens_behind_a_locked_screen() {
            use std::io::Write;
            let session = std::env::var("DISPATCH_DELIVER_TEST_SESSION").expect("DISPATCH_DELIVER_TEST_SESSION");
            let mut report = std::env::var("DISPATCH_DELIVER_TEST_REPORT").ok().and_then(|p| std::fs::File::create(p).ok());
            let mut say = |line: String| {
                eprintln!("{line}");
                if let Some(f) = report.as_mut() {
                    let _ = writeln!(f, "{line}");
                }
            };
            if inside_claude() {
                return say("结果：这次是在 Claude 里面跑的，不算数，什么都没做。".into());
            }
            if wait_for(Duration::from_secs(60), || screen_locked().then_some(())).is_none() {
                return say("结果：一分钟内屏幕没有锁上，这一项没测，什么都没做。".into());
            }
            // the lock screen is up: a moment for the windows behind it to settle
            std::thread::sleep(Duration::from_secs(4));
            let Some(pid) = running() else { return say("结果：Claude 没在运行，什么都没做。".into()) };
            describe(pid);
            let short = |s: Option<String>| s.map(|s| s.chars().take(14).collect::<String>()).unwrap_or_else(|| "读不到".into());
            let before = wait_for(Duration::from_secs(4), || window(pid).and_then(|w| shown(&w)));
            say(format!("1 锁屏后：窗口显示 {}", short(before.clone())));
            let Some(before) = before else { return say("结果：锁屏后读不到 Claude 的窗口，什么都没做。".into()) };
            if find_box(&window(pid).expect("window"), &before, 0, &mut 0).is_some_and(|b| !empty(&b)) {
                return say("结果：窗口里的会话有没发出去的字，什么都没做。".into());
            }
            let other = !before.eq_ignore_ascii_case(&session);
            if other && !open_behind(&session) {
                return say("结果：锁屏后打不开目标会话，什么都没做。".into());
            }
            let line = "（Dispatch 锁屏送达自检）这是 Dispatch 开发会话自己发的测试消息：屏幕锁着的时候，在后台把一段话送进这个会话。收到后只需要记下收到了，不用做别的。\n\n最后一行：END-OF-LOCKED-TEST";
            let start = Instant::now();
            let result = hand_over(pid, &session, line, false);
            say(format!("2 送达：{}（用时 {:.1} 秒）", result.clone().map(|_| "输入框清空了，看起来发出去了".to_string()).unwrap_or_else(|e| format!("没成（{e}）")), start.elapsed().as_secs_f32()));
            if other {
                std::thread::sleep(Duration::from_millis(500));
                put_back(pid, &session, &Before { session: before.clone(), keyboard: false });
                std::thread::sleep(Duration::from_millis(800));
                let after = window(pid).and_then(|w| shown(&w));
                let back = after.as_deref().is_some_and(|a| a.eq_ignore_ascii_case(&before));
                say(format!("3 送之后：窗口显示 {}（{}）", short(after), if back { "换回了原来的会话" } else { "没有换回原来的会话" }));
            } else {
                say("3 窗口本来就显示着目标会话，没有测到切换和换回。".into());
            }
            say(format!("结果：{}", if result.is_ok() { "锁屏时从输入框看也发出去了。到底收到没有，以 Dispatch dev 会话里出现的为准。" } else { "锁屏时没送成。" }));
        }

        /// Reads only: what the running Claude app says has the keyboard now. Run by hand.
        #[test]
        #[ignore]
        fn what_the_claude_app_says_has_the_keyboard() {
            let rows = String::from_utf8(std::process::Command::new("ps").args(["-axo", "pid=,comm="]).output().unwrap().stdout).unwrap();
            let pid: i32 = rows.lines().find(|r| r.trim_end().ends_with("Claude.app/Contents/MacOS/Claude")).and_then(|r| r.split_whitespace().next()).and_then(|p| p.parse().ok()).expect("the Claude app is running");
            let page = app_element(pid).and_then(|app| attribute(app.as_CFTypeRef(), "AXFocusedUIElement")).map(|f| page(&f)).unwrap_or_default();
            let showing = page.rsplit('/').next().unwrap_or_default().to_string();
            eprintln!("the session the window shows ({:?}): {:?}", showing.get(..14), message_box(pid, &showing).map(|b| empty(&b)));
            let window = app_element(pid).and_then(|app| attribute(app.as_CFTypeRef(), "AXFocusedWindow")).expect("a window");
            let mut seen = 0;
            eprintln!("its box found in the window: {} (looked at {seen})", find_box(&window, &showing, 0, &mut seen).is_some());
            eprintln!("another session: {:?}", message_box(pid, "local_00000000-0000-4000-8000-000000000000").map(|_| ()));
        }
    }
}

/// Whether Dispatch may type into the Claude app (macOS Accessibility). With `ask`, macOS
/// shows its window that sends the user to System Settings.
pub fn trusted(ask: bool) -> bool {
    #[cfg(target_os = "macos")]
    return mac::trusted(ask);
    #[cfg(not(target_os = "macos"))]
    {
        let _ = ask;
        false
    }
}

/// Put `line` into the Claude app session `session` (the Claude app's own id for it,
/// `local_…`) as its next prompt and send it. `behind`: by the app itself, behind whatever the
/// user has in front; otherwise for the user who just opened the session in front.
pub fn deliver(line: &str, session: &str, behind: bool) -> Result<(), String> {
    #[cfg(target_os = "macos")]
    return mac::deliver(line, session, behind);
    #[cfg(not(target_os = "macos"))]
    {
        let _ = (line, session, behind);
        Err("only on macOS".into())
    }
}

/// Whether a line could be delivered into `session` behind the user's windows now.
pub fn ready_behind(session: &str) -> Result<(), String> {
    #[cfg(target_os = "macos")]
    return mac::ready_behind(session);
    #[cfg(not(target_os = "macos"))]
    {
        let _ = session;
        Err("only on macOS".into())
    }
}

/// Whether the Claude app is the app in front.
pub fn claude_in_front() -> bool {
    #[cfg(target_os = "macos")]
    return mac::in_front();
    #[cfg(not(target_os = "macos"))]
    false
}
