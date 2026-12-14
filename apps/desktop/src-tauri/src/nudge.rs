//! Waking a Claude app session for the user. A Claude Code session in the Claude app that is
//! not running takes a message only when a turn starts, and the app has no way in from outside
//! that starts one: its links open a session but carry no words into it. So when the user asks
//! Dispatch to wake one, Dispatch opens the session and types one line into it for them, as
//! they would: it pastes the line (which says Dispatch typed it) and presses Return. The hook
//! then hands the session its messages with that turn.
//!
//! This needs the Accessibility permission on macOS, which the user gives in System Settings.
//! Only the Claude app is ever typed into, and only right after the user asked for it. Nothing
//! is typed while the screen is locked, while the user is typing, or while the Claude app shows
//! a dialog or a sheet: the line would land in the wrong place, or mix with theirs.
//!
//! Opening a session does not put the keyboard in its message box: it stays where the user
//! left it, which can be a button, the terminal panel or a page in the browser pane. And the
//! window may show another session than the one asked for. So every key is pressed only while
//! the Claude app says its window shows that session and its message box has the keyboard, the
//! line is pasted only into an empty box (words the user has not sent stay theirs), and Return
//! is pressed only once the line is seen to be in the box.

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
    use core_foundation::number::CFNumber;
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

    /// How many characters the box holds.
    fn held(message_box: &CFType) -> Option<i64> {
        attribute(message_box.as_CFTypeRef(), "AXNumberOfCharacters").and_then(|v| v.downcast::<CFNumber>()).and_then(|n| n.to_i64())
    }

    /// Whether the box holds no words: an empty one holds a line end. What it holds is looked
    /// at for this only, and kept nowhere.
    fn empty(message_box: &CFType) -> bool {
        attribute(message_box.as_CFTypeRef(), "AXValue").and_then(|v| v.downcast::<CFString>()).is_some_and(|v| v.to_string().trim().is_empty())
    }

    /// Wait for the pasted line to show in the box, which held `before` characters. A key the
    /// app did not take leaves the box as it was, and then Return must not follow.
    fn arrived(pid: i32, session: &str, before: Option<i64>) -> Result<(), String> {
        let start = Instant::now();
        loop {
            let now = message_box(pid, session).ok().as_ref().and_then(held);
            if matches!((before, now), (Some(before), Some(now)) if now > before) {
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

    /// Press a key in the Claude app. Checked right before each one: the app is in front, its
    /// window shows `session`, and the message box has the keyboard. Anything else, and
    /// nothing is pressed.
    fn press(pid: i32, session: &str, key: CGKeyCode, command: bool) -> Result<(), String> {
        match front() {
            Some((id, p)) if id == CLAUDE && p == pid => {}
            _ => return Err("the Claude app is no longer in front".into()),
        }
        message_box(pid, session)?;
        let source = CGEventSource::new(CGEventSourceStateID::HIDSystemState).map_err(|_| "no event source".to_string())?;
        for down in [true, false] {
            let e = CGEvent::new_keyboard_event(source.clone(), key, down).map_err(|_| "no key event".to_string())?;
            if command {
                e.set_flags(CGEventFlags::CGEventFlagCommand);
            }
            // to the Claude app only, wherever the user clicks meanwhile
            e.post_to_pid(pid);
            std::thread::sleep(Duration::from_millis(25));
        }
        Ok(())
    }

    /// Wait for the Claude app to come to the front with the session the link opened (`session`:
    /// the app's own id for it, `local_…`), then paste `line` into it and press Return. The
    /// clipboard is put back as it was.
    pub fn type_line(line: &str, session: &str) -> Result<(), String> {
        if !trusted(false) {
            return Err("no Accessibility permission".into());
        }
        let start = Instant::now();
        let pid = loop {
            match front() {
                Some((id, pid)) if id == CLAUDE => break pid,
                _ if start.elapsed() > Duration::from_secs(8) => return Err("the Claude app did not come to the front".into()),
                _ => std::thread::sleep(Duration::from_millis(100)),
            }
        };
        // asked now, so that it has an answer once the session shows
        describe(pid);
        // the link switches the window to the session: give it a moment to show it
        std::thread::sleep(Duration::from_millis(1500));
        if screen_locked() {
            return Err("the screen is locked".into());
        }
        if !keys_quiet(Duration::from_millis(700), Duration::from_secs(6)) {
            return Err("keys were being pressed".into());
        }
        if dialog_up(pid) {
            return Err("the Claude app shows a dialog".into());
        }
        match front() {
            Some((id, p)) if id == CLAUDE && p == pid => {}
            _ => return Err("the Claude app is no longer in front".into()),
        }
        let message_box = message_box(pid, session)?;
        if !empty(&message_box) {
            return Err("the Claude app's message box holds words that were not sent".into());
        }
        let before = held(&message_box);
        objc2::rc::autoreleasepool(|_| {
            let saved = save();
            put_text(line);
            let typed = press(pid, session, KEY_V, true).and_then(|_| arrived(pid, session, before)).and_then(|_| press(pid, session, KEY_RETURN, false));
            std::thread::sleep(Duration::from_millis(400));
            restore(&saved);
            typed
        })
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        #[test]
        fn only_the_message_box_of_the_session_asked_for_is_typed_into() {
            let (session, page) = ("local_c2f77331-a226-4d8a-8c83-29a77675bc02", "https://claude.ai/epitaxy/local_c2f77331-a226-4d8a-8c83-29a77675bc02");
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

        /// Reads only: what the running Claude app says has the keyboard now. Run by hand.
        #[test]
        #[ignore]
        fn what_the_claude_app_says_has_the_keyboard() {
            let rows = String::from_utf8(std::process::Command::new("ps").args(["-axo", "pid=,comm="]).output().unwrap().stdout).unwrap();
            let pid: i32 = rows.lines().find(|r| r.trim_end().ends_with("Claude.app/Contents/MacOS/Claude")).and_then(|r| r.split_whitespace().next()).and_then(|p| p.parse().ok()).expect("the Claude app is running");
            let page = app_element(pid).and_then(|app| attribute(app.as_CFTypeRef(), "AXFocusedUIElement")).map(|f| page(&f)).unwrap_or_default();
            let showing = page.rsplit('/').next().unwrap_or_default().to_string();
            eprintln!("the session the window shows ({:?}): {:?}", showing.get(..14), message_box(pid, &showing).map(|b| (held(&b), empty(&b))));
            eprintln!("another session: {:?}", message_box(pid, "local_00000000-0000-4000-8000-000000000000").map(|_| ()));
        }
    }

    // NOT FOR MAIN. Against the real Claude app: which way does a line get into a session?
    // Run from outside the Claude app (Terminal). Every step is checked by what the app says
    // its message box holds, and written to a report in plain words for the user.
    #[cfg(test)]
    mod routes {
        use super::*;
        use core_graphics::event::CGEventTapLocation;
        use dispatch_core::store::{Letter, Store, UNREAD};
        use std::io::Write;

        extern "C" {
            fn AXUIElementPerformAction(element: AXUIElementRef, action: CFStringRef) -> i32;
        }

        const KEY_X: CGKeyCode = 7;
        const KEY_DELETE: CGKeyCode = 51;

        struct Report(Option<std::fs::File>);

        impl Report {
            fn say(&mut self, line: impl AsRef<str>) {
                eprintln!("{}", line.as_ref());
                if let Some(f) = self.0.as_mut() {
                    let _ = writeln!(f, "{}", line.as_ref());
                }
            }
        }

        #[derive(Clone, Copy, PartialEq)]
        enum Route {
            Pid,
            Hid,
        }

        fn name(route: Route) -> &'static str {
            match route {
                Route::Pid => "只发给 Claude 这个程序",
                Route::Hid => "像真键盘一样发给最前面的 App",
            }
        }

        fn yes(b: bool) -> &'static str {
            if b {
                "是"
            } else {
                "否"
            }
        }

        /// Whether this process runs under the Claude app: then the run says nothing.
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

        fn kids(e: AXUIElementRef) -> Vec<CFType> {
            let Some(list) = attribute(e, "AXChildren").and_then(|v| v.downcast::<CFArray>()) else { return vec![] };
            // SAFETY: items of a CFArray the element handed us; each is retained here
            list.iter().map(|k| unsafe { CFType::wrap_under_get_rule(*k as CFTypeRef) }).collect()
        }

        /// The message box of `session`, looked for in what the window holds (it need not have
        /// the keyboard). None when the window shows another session.
        fn find_box(e: &CFType, session: &str, depth: usize, seen: &mut usize) -> Option<CFType> {
            *seen += 1;
            if depth > 90 || *seen > 40000 {
                return None;
            }
            let r = e.as_CFTypeRef();
            if word(r, "AXRole") == "AXTextArea" {
                return judge("AXTextArea", &word(r, "AXDescription"), &page(e), session).is_ok().then(|| e.clone());
            }
            kids(r).iter().find_map(|k| find_box(k, session, depth + 1, seen))
        }

        fn buttons(e: &CFType, depth: usize, seen: &mut usize, out: &mut Vec<(String, CFType)>) {
            *seen += 1;
            if depth > 30 || *seen > 400 {
                return;
            }
            let r = e.as_CFTypeRef();
            if word(r, "AXRole") == "AXButton" {
                let label = [word(r, "AXDescription"), word(r, "AXTitle")].into_iter().find(|l| !l.is_empty()).unwrap_or_default();
                out.push((label, e.clone()));
                return;
            }
            for k in kids(r) {
                buttons(&k, depth + 1, seen, out);
            }
        }

        /// The buttons right around the message box, by what the app calls them: climbs from
        /// the box while what is found stays small, so the conversation above is never read.
        fn buttons_around(message_box: &CFType) -> Vec<(String, CFType)> {
            let mut best = vec![];
            let mut at = attribute(message_box.as_CFTypeRef(), "AXParent");
            for _ in 0..8 {
                let Some(parent) = at else { break };
                let (mut all, mut seen) = (vec![], 0);
                buttons(&parent, 0, &mut seen, &mut all);
                if seen > 150 {
                    break;
                }
                best = all;
                at = attribute(parent.as_CFTypeRef(), "AXParent");
            }
            best
        }

        fn set(e: &CFType, name: &'static str, value: CFTypeRef) -> i32 {
            let key = CFString::from_static_string(name);
            // SAFETY: a live element, and a key and value that outlive the call
            unsafe { AXUIElementSetAttributeValue(e.as_CFTypeRef(), key.as_concrete_TypeRef(), value) }
        }

        fn count(pid: i32, session: &str) -> Option<i64> {
            message_box(pid, session).ok().as_ref().and_then(held)
        }

        fn until(pid: i32, session: &str, max: Duration, want: impl Fn(i64) -> bool) -> bool {
            let start = Instant::now();
            loop {
                if count(pid, session).is_some_and(&want) {
                    return true;
                }
                if start.elapsed() > max {
                    return false;
                }
                std::thread::sleep(Duration::from_millis(80));
            }
        }

        /// One key by `route`, only while the Claude app is in front, shows `session`, and its
        /// message box has the keyboard. Checked right before each key.
        fn key(pid: i32, session: &str, route: Route, code: CGKeyCode, command: bool) -> Result<(), String> {
            match front() {
                Some((id, p)) if id == CLAUDE && p == pid => {}
                _ => return Err("Claude 不在最前面".into()),
            }
            message_box(pid, session).map_err(|e| if e == NOT_SHOWN { "窗口里不是这个会话" } else { "键盘不在输入框里" })?;
            let source = CGEventSource::new(CGEventSourceStateID::HIDSystemState).map_err(|_| "no event source".to_string())?;
            for down in [true, false] {
                let e = CGEvent::new_keyboard_event(source.clone(), code, down).map_err(|_| "no key event".to_string())?;
                if command {
                    e.set_flags(CGEventFlags::CGEventFlagCommand);
                }
                match route {
                    Route::Pid => e.post_to_pid(pid),
                    Route::Hid => e.post(CGEventTapLocation::HID),
                }
                std::thread::sleep(Duration::from_millis(25));
            }
            Ok(())
        }

        /// The line Wake would type for one long test message to the session `to`.
        fn test_line(to: &str) -> String {
            let s = Store::open();
            let mut body = String::from("【唤醒打字测试】这是 Dispatch 开发会话自己发的测试消息，用来检查 Dispatch 能不能从 Claude 外面把整段正文送进输入框并发出去。收到后只需要确认收到，不用做别的。\n\n");
            for i in 1..=12 {
                body.push_str(&format!("第 {i} 段：长消息要原样到达，包括换行、中文标点「」、English words, numbers 0123456789, and symbols <>&\"'`$ \\ /。\n"));
            }
            body.push_str("\n```rust\nfn main() {\n    println!(\"code block survives the paste\");\n}\n```\n\n最后一行：END-OF-WAKE-TEST");
            let mut l = Letter {
                id: "cccfea12-9b0b-4913-9db5-9676e108f252".into(),
                dispatch_id: "e1ce52ad-4b0b-494f-a197-d24a1b7f6b99".into(),
                from: "cli".into(),
                from_name: "唤醒测试".into(),
                to: to.to_string(),
                to_name: "Dispatch dev".into(),
                urgency: "普通".into(),
                wake: true,
                status: UNREAD.into(),
                created: dispatch_core::store::now_text(),
                deadline: Some("2999-01-01 00:00".into()),
                to_harness: Some("claude".into()),
                from_host: None,
                from_host_name: None,
                to_host: None,
                to_host_name: None,
                from_harness: Some("human".into()),
                signature: None,
                review: None,
                channel: None,
                body,
                path: String::new(),
            };
            s.write_letter(&mut l).unwrap();
            dispatch_core::hook::typed_text(&s, &[l.id.clone()]).expect("the text to type")
        }

        fn claude_pid() -> Option<i32> {
            let rows = String::from_utf8(std::process::Command::new("ps").args(["-axo", "pid=,comm="]).output().ok()?.stdout).ok()?;
            rows.lines().find(|r| r.trim_end().ends_with("Claude.app/Contents/MacOS/Claude")).and_then(|r| r.split_whitespace().next()).and_then(|p| p.parse().ok())
        }

        /// Reads only (no link opened, no key, nothing set): what the steps below would find in
        /// the Claude app as it is now, for the session its window shows. May be run anywhere.
        #[test]
        #[ignore]
        fn what_the_run_would_find() {
            let pid = claude_pid().expect("the Claude app is running");
            let app = app_element(pid).unwrap();
            let showing = attribute(app.as_CFTypeRef(), "AXFocusedUIElement").map(|f| page(&f)).unwrap_or_default().rsplit('/').next().unwrap_or_default().to_string();
            let window = attribute(app.as_CFTypeRef(), "AXFocusedWindow").or_else(|| attribute(app.as_CFTypeRef(), "AXMainWindow")).expect("a window");
            let mut seen = 0;
            let found = find_box(&window, &showing, 0, &mut seen);
            eprintln!("inside Claude: {} | keyboard in the box: {} | box found in the window: {} (looked at {seen})", inside_claude(), message_box(pid, &showing).is_ok(), found.is_some());
            let mut other = 0;
            eprintln!("box of another session found: {}", find_box(&window, "local_00000000-0000-4000-8000-000000000000", 0, &mut other).is_some());
            let Some(found) = found else { return };
            eprintln!("box holds {:?}, empty {}", held(&found), empty(&found));
            eprintln!("buttons around the box: {:?}", buttons_around(&found).iter().map(|(l, _)| l.as_str()).collect::<Vec<_>>());
        }

        #[test]
        #[ignore]
        fn which_way_a_line_gets_into_a_claude_session() {
            let session = std::env::var("DISPATCH_TYPE_TEST_SESSION").expect("DISPATCH_TYPE_TEST_SESSION");
            let to = std::env::var("DISPATCH_TYPE_TEST_TO").expect("DISPATCH_TYPE_TEST_TO");
            assert!(std::env::var("DISPATCH_HOME").is_ok_and(|h| h.contains("scratchpad")), "a scratch store only");
            let mut report = Report(std::env::var("DISPATCH_TYPE_TEST_REPORT").ok().and_then(|p| std::fs::File::create(p).ok()));
            if inside_claude() {
                return report.say("结果：这次是在 Claude 里面跑的，不算数，什么都没做。请打开 macOS 自带的「终端」App，在那里跑。");
            }
            if !trusted(true) {
                return report.say("结果：「终端」还没有辅助功能权限，什么都没做。系统设置 → 隐私与安全性 → 辅助功能 → 打开「终端」，然后再跑一次。测完可以关掉。");
            }
            let text = test_line(&to);
            assert!(std::process::Command::new("open").arg(format!("claude://code/continue?session={session}")).status().unwrap().success());
            let start = Instant::now();
            let pid = loop {
                match front() {
                    Some((id, pid)) if id == CLAUDE => break pid,
                    _ if start.elapsed() > Duration::from_secs(8) => return report.say("结果：打开会话的链接后，Claude 8 秒内没有来到最前面，什么都没做。"),
                    _ => std::thread::sleep(Duration::from_millis(100)),
                }
            };
            describe(pid);
            std::thread::sleep(Duration::from_millis(1500));
            if screen_locked() {
                return report.say("结果：屏幕锁着，什么都没做。");
            }
            if !keys_quiet(Duration::from_millis(700), Duration::from_secs(6)) {
                return report.say("结果：键盘一直有人在按，什么都没做。请跑的时候先别碰键盘。");
            }
            if dialog_up(pid) {
                return report.say("结果：Claude 正显示一个对话框，什么都没做。");
            }

            // 1. the window shows the session; where the keyboard is; putting it in the box
            let window = || app_element(pid).and_then(|app| attribute(app.as_CFTypeRef(), "AXFocusedWindow").or_else(|| attribute(app.as_CFTypeRef(), "AXMainWindow")));
            let look = || window().and_then(|w| find_box(&w, &session, 0, &mut 0));
            let start = Instant::now();
            let mut found = look();
            while found.is_none() && start.elapsed() < Duration::from_secs(5) {
                std::thread::sleep(Duration::from_millis(300));
                found = look();
            }
            let Some(found) = found else { return report.say("结果：打开链接后，Claude 的窗口没有切到这个会话（或读不到它的输入框），没有按任何键。") };
            report.say("1 Claude 的窗口切到了这个会话：是");
            let mut in_box = message_box(pid, &session).is_ok();
            report.say(format!("  键盘已经在它的输入框里：{}", yes(in_box)));
            if !in_box {
                let code = set(&found, "AXFocused", CFBoolean::true_value().as_CFTypeRef());
                let start = Instant::now();
                while !in_box && start.elapsed() < Duration::from_millis(1500) {
                    std::thread::sleep(Duration::from_millis(100));
                    in_box = message_box(pid, &session).is_ok();
                }
                report.say(format!("  不用键盘鼠标，直接把键盘放进输入框（返回 {code}）：{}", if in_box { "放进去了" } else { "没放进去" }));
                if !in_box {
                    return report.say("结果：键盘放不进输入框，没有按任何键。");
                }
            }
            let Ok(the_box) = message_box(pid, &session) else { return report.say("结果：输入框刚才还在，现在读不到了，没有按任何键。") };
            if !empty(&the_box) {
                return report.say("结果：输入框里有还没发出去的字，没有按任何键。请先清空再跑。");
            }
            let Some(base) = held(&the_box) else { return report.say("结果：读不到输入框里有多少字，没有按任何键。") };

            // 2. one character each way, each taken back out by the way that put it there
            let mut works = vec![];
            for route in [Route::Pid, Route::Hid] {
                let pressed = key(pid, &session, route, KEY_X, false);
                let got = pressed.is_ok() && until(pid, &session, Duration::from_millis(1200), |n| n == base + 1);
                report.say(format!("2 按一个键（{}）：{}{}", name(route), if got { "到了" } else { "没到" }, pressed.err().map(|e| format!("（{e}）")).unwrap_or_default()));
                if got {
                    let _ = key(pid, &session, route, KEY_DELETE, false);
                    if !until(pid, &session, Duration::from_millis(1200), |n| n == base) {
                        return report.say("结果：输入框里留下了一个 x，删不掉，请手动删。到此为止，后面没做。");
                    }
                    works.push(route);
                } else if count(pid, &session) != Some(base) {
                    return report.say("结果：输入框的字数变了，但不是预期的变法。到此为止，请看一眼输入框。");
                }
            }

            // 3. no key gets in: can the words be put in without keys?
            let Some(route) = works.first().copied() else {
                let value = CFString::new(&text);
                let code = set(&the_box, "AXValue", value.as_CFTypeRef());
                let put = until(pid, &session, Duration::from_millis(1500), |n| n > base + 100);
                report.say(format!("3 两种按键都进不去。不用按键，直接把整段字放进输入框（返回 {code}）：{}", if put { "放进去了" } else { "没放进去" }));
                std::thread::sleep(Duration::from_millis(400));
                let all = buttons_around(&the_box);
                report.say(format!("  输入框旁边的按钮：{:?}", all.iter().map(|(l, _)| l.as_str()).collect::<Vec<_>>()));
                if !put {
                    return report.say("结果：按键和直接放字都进不去。");
                }
                let send = all.iter().find(|(l, _)| l.to_lowercase().contains("send"));
                let sent = send.is_some_and(|(_, b)| {
                    let action = CFString::from_static_string("AXPress");
                    // SAFETY: a live element and a CFString that outlives the call
                    let code = unsafe { AXUIElementPerformAction(b.as_CFTypeRef(), action.as_concrete_TypeRef()) };
                    code == 0 && until(pid, &session, Duration::from_secs(3), |n| n == base)
                });
                if sent {
                    return report.say("结果：成功，全程没有按键：直接放字，再按发送按钮。消息已发出。");
                }
                let empty_value = CFString::new("");
                set(&the_box, "AXValue", empty_value.as_CFTypeRef());
                let cleared = until(pid, &session, Duration::from_millis(1500), |n| n == base);
                return report.say(format!("结果：字能直接放进去，但发不出去（{}）。{}", if send.is_some() { "按了发送按钮没反应" } else { "没找到发送按钮" }, if cleared { "测试文字已清掉。" } else { "测试文字还留在输入框里，请手动删掉。" }));
            };

            // 4. the whole line, by the first way that works
            objc2::rc::autoreleasepool(|_| {
                let saved = save();
                put_text(&text);
                let pasted = key(pid, &session, route, KEY_V, true).is_ok() && until(pid, &session, Duration::from_secs(2), |n| n > base + 100);
                report.say(format!("3 粘贴整段（{}，{} 个字）：{}", name(route), text.chars().count(), if pasted { "到了" } else { "没到" }));
                let sent = pasted && key(pid, &session, route, KEY_RETURN, false).is_ok() && until(pid, &session, Duration::from_secs(3), |n| n == base);
                if pasted {
                    report.say(format!("4 按回车发送：{}", if sent { "发出去了" } else { "没发出去" }));
                }
                std::thread::sleep(Duration::from_millis(400));
                restore(&saved);
                report.say(match (pasted, sent) {
                    (true, true) => format!("结果：成功。走通的方式：{}。{}", name(route), if works.len() == 2 { "两种按键方式都能用。" } else { "另一种按键方式进不去。" }),
                    (true, false) => "结果：整段贴进去了，但回车没把它发出去。测试文字还留在输入框里，请手动删掉。".to_string(),
                    _ => "结果：单个键能进去，但整段粘贴没进去。".to_string(),
                });
            });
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

/// Type `line` into the Claude app once it is in front with the session just opened
/// (`session`: the Claude app's own id for it, `local_…`).
pub fn type_line(line: &str, session: &str) -> Result<(), String> {
    #[cfg(target_os = "macos")]
    return mac::type_line(line, session);
    #[cfg(not(target_os = "macos"))]
    {
        let _ = (line, session);
        Err("only on macOS".into())
    }
}
