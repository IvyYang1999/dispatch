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
    use core_graphics::event::{CGEvent, CGEventFlags, CGEventTapLocation, CGKeyCode};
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

    /// Whether the Claude app's input box has the keyboard: what is typed goes there.
    fn input_focused(pid: i32) -> bool {
        // SAFETY: an element we own for the app, released when `app` drops
        let app = unsafe { AXUIElementCreateApplication(pid) };
        if app.is_null() {
            return false;
        }
        // SAFETY: AXUIElementCreateApplication follows the create rule
        let app = unsafe { CFType::wrap_under_create_rule(app as CFTypeRef) };
        let Some(focused) = attribute(app.as_CFTypeRef(), "AXFocusedUIElement") else { return false };
        let role = attribute(focused.as_CFTypeRef(), "AXRole").and_then(|v| v.downcast::<CFString>()).map(|s| s.to_string()).unwrap_or_default();
        matches!(role.as_str(), "AXTextArea" | "AXTextField")
    }

    /// Press a key in the Claude app, its input box holding the keyboard. The key goes the way
    /// the user's own would, to the app in front: Claude takes no key sent to its process alone.
    /// So it is checked again right before, and nothing is pressed once anything else has it.
    fn press(pid: i32, key: CGKeyCode, command: bool) -> Result<(), String> {
        match front() {
            Some((id, p)) if id == CLAUDE && p == pid => {}
            _ => return Err("the Claude app is no longer in front".into()),
        }
        if !input_focused(pid) {
            return Err("the Claude app's input box does not have the keyboard".into());
        }
        let source = CGEventSource::new(CGEventSourceStateID::HIDSystemState).map_err(|_| "no event source".to_string())?;
        for down in [true, false] {
            let e = CGEvent::new_keyboard_event(source.clone(), key, down).map_err(|_| "no key event".to_string())?;
            if command {
                e.set_flags(CGEventFlags::CGEventFlagCommand);
            }
            e.post(CGEventTapLocation::HID);
            std::thread::sleep(Duration::from_millis(25));
        }
        Ok(())
    }

    // LOCAL ONLY, not committed: what has focus in the Claude app, by role only (no text).
    #[cfg(test)]
    mod probe {
        use super::*;

        extern "C" {
            fn AXUIElementSetAttributeValue(element: AXUIElementRef, attribute: CFStringRef, value: CFTypeRef) -> i32;
        }

        fn s(e: AXUIElementRef, name: &'static str) -> String {
            attribute(e, name).and_then(|v| v.downcast::<CFString>()).map(|v| v.to_string()).unwrap_or_default()
        }

        fn b(e: AXUIElementRef, name: &'static str) -> Option<bool> {
            attribute(e, name).and_then(|v| v.downcast::<CFBoolean>()).map(bool::from)
        }

        fn walk(e: AXUIElementRef, depth: usize, seen: &mut usize, out: &mut Vec<String>) {
            *seen += 1;
            if depth > 60 || *seen > 20000 {
                return;
            }
            let role = s(e, "AXRole");
            if matches!(role.as_str(), "AXTextArea" | "AXTextField" | "AXComboBox") {
                out.push(format!("{role} sub={} desc={:?} placeholder={:?} focused={:?} depth={depth}", s(e, "AXSubrole"), s(e, "AXDescription"), s(e, "AXPlaceholderValue"), b(e, "AXFocused")));
            }
            let Some(kids) = attribute(e, "AXChildren").and_then(|v| v.downcast::<CFArray>()) else { return };
            for k in kids.iter() {
                walk(*k as AXUIElementRef, depth + 1, seen, out);
            }
        }

        fn focus_report(app: AXUIElementRef, label: &str) {
            match attribute(app, "AXFocusedUIElement") {
                Some(f) => eprintln!("{label}: focused role={} sub={} desc={:?} placeholder={:?} chars={:?}", s(f.as_CFTypeRef(), "AXRole"), s(f.as_CFTypeRef(), "AXSubrole"), s(f.as_CFTypeRef(), "AXDescription"), s(f.as_CFTypeRef(), "AXPlaceholderValue"), attribute(f.as_CFTypeRef(), "AXNumberOfCharacters").and_then(|v| v.downcast::<core_foundation::number::CFNumber>()).and_then(|n| n.to_i64())),
                None => eprintln!("{label}: no focused element"),
            }
        }

        /// The count of characters in Claude's input box, only while Claude is in front and that
        /// box ("Prompt") has the keyboard; None otherwise.
        fn prompt_chars(pid: i32) -> Option<i64> {
            match front() {
                Some((id, p)) if id == CLAUDE && p == pid => {}
                _ => return None,
            }
            // SAFETY: an element we own for the app
            let app = unsafe { CFType::wrap_under_create_rule(AXUIElementCreateApplication(pid) as CFTypeRef) };
            let f = attribute(app.as_CFTypeRef(), "AXFocusedUIElement")?;
            if s(f.as_CFTypeRef(), "AXRole") != "AXTextArea" || s(f.as_CFTypeRef(), "AXDescription") != "Prompt" {
                return None;
            }
            attribute(f.as_CFTypeRef(), "AXNumberOfCharacters").and_then(|v| v.downcast::<core_foundation::number::CFNumber>()).and_then(|n| n.to_i64())
        }

        fn key_front(code: CGKeyCode) {
            let source = CGEventSource::new(CGEventSourceStateID::HIDSystemState).unwrap();
            for down in [true, false] {
                CGEvent::new_keyboard_event(source.clone(), code, down).unwrap().post(CGEventTapLocation::HID);
                std::thread::sleep(Duration::from_millis(30));
            }
        }

        #[test]
        #[ignore]
        fn one_key_into_claude() {
            let session = std::env::var("DISPATCH_TYPE_TEST_SESSION").expect("DISPATCH_TYPE_TEST_SESSION");
            assert!(std::process::Command::new("open").arg(format!("claude://code/continue?session={session}")).status().unwrap().success());
            std::thread::sleep(Duration::from_millis(1500));
            let (_, pid) = front().filter(|(id, _)| id == CLAUDE).expect("Claude in front");
            let base = prompt_chars(pid).expect("Claude's Prompt box has the keyboard");
            eprintln!("before: {base}");
            key_front(7); // x
            std::thread::sleep(Duration::from_millis(400));
            let after = prompt_chars(pid);
            eprintln!("after x: {after:?}");
            // put it back: drop an input method's unfinished text, then delete what is left
            if after.is_some_and(|n| n > base) {
                if prompt_chars(pid).is_some() {
                    key_front(53); // escape
                    std::thread::sleep(Duration::from_millis(300));
                }
                for _ in 0..4 {
                    match prompt_chars(pid) {
                        Some(n) if n > base => key_front(51), // backspace
                        _ => break,
                    }
                    std::thread::sleep(Duration::from_millis(200));
                }
            }
            eprintln!("end: {:?}", prompt_chars(pid));
        }

        #[test]
        #[ignore]
        fn what_has_focus_in_claude() {
            let session = std::env::var("DISPATCH_TYPE_TEST_SESSION").expect("DISPATCH_TYPE_TEST_SESSION");
            assert!(std::process::Command::new("open").arg(format!("claude://code/continue?session={session}")).status().unwrap().success());
            std::thread::sleep(Duration::from_millis(1500));
            let (id, pid) = front().expect("front");
            eprintln!("front: {id} pid {pid}");
            assert_eq!(id, CLAUDE);
            // SAFETY: an element we own for the app
            let app = unsafe { CFType::wrap_under_create_rule(AXUIElementCreateApplication(pid) as CFTypeRef) };
            let a = app.as_CFTypeRef();
            eprintln!("manual accessibility before: {:?}", b(a, "AXManualAccessibility"));
            focus_report(a, "before");
            let key = CFString::from_static_string("AXManualAccessibility");
            // SAFETY: a CFBoolean for a live element
            let err = unsafe { AXUIElementSetAttributeValue(a, key.as_concrete_TypeRef(), CFBoolean::true_value().as_CFTypeRef()) };
            eprintln!("set manual accessibility: {err}");
            std::thread::sleep(Duration::from_millis(800));
            focus_report(a, "after");
            if let Some(w) = attribute(a, "AXFocusedWindow") {
                let mut out = vec![];
                let mut seen = 0;
                walk(w.as_CFTypeRef(), 0, &mut seen, &mut out);
                eprintln!("window: {seen} elements, {} text inputs", out.len());
                for o in out {
                    eprintln!("  {o}");
                }
            }
        }
    }

    /// Wait for the Claude app to come to the front with the session the link opened, then
    /// paste `line` into it and press Return. The clipboard is put back as it was.
    pub fn type_line(line: &str) -> Result<(), String> {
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
        objc2::rc::autoreleasepool(|_| {
            let saved = save();
            put_text(line);
            let typed = press(pid, KEY_V, true).and_then(|_| {
                std::thread::sleep(Duration::from_millis(200));
                press(pid, KEY_RETURN, false)
            });
            std::thread::sleep(Duration::from_millis(400));
            restore(&saved);
            typed
        })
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

/// Type `line` into the Claude app once it is in front with the session just opened.
pub fn type_line(line: &str) -> Result<(), String> {
    #[cfg(target_os = "macos")]
    return mac::type_line(line);
    #[cfg(not(target_os = "macos"))]
    {
        let _ = line;
        Err("only on macOS".into())
    }
}

// LOCAL ONLY, not committed: a by-hand check of Wake against the real Claude app.
#[cfg(all(test, target_os = "macos"))]
mod real_app {
    use dispatch_core::store::{Letter, Store, UNREAD};

    /// Opens the Claude session `DISPATCH_TYPE_TEST_SESSION` (its `local_` id), then types a
    /// long test message into it as Wake does. `DISPATCH_HOME` must be a scratch folder.
    #[test]
    #[ignore]
    fn wake_types_into_a_real_claude_session() {
        let session = std::env::var("DISPATCH_TYPE_TEST_SESSION").expect("DISPATCH_TYPE_TEST_SESSION");
        let to = std::env::var("DISPATCH_TYPE_TEST_TO").expect("DISPATCH_TYPE_TEST_TO");
        let out = std::env::var("DISPATCH_TYPE_TEST_OUT").expect("DISPATCH_TYPE_TEST_OUT");
        assert!(std::env::var("DISPATCH_HOME").is_ok_and(|h| h.contains("scratchpad")), "a scratch store only");
        let s = Store::open();
        let mut body = String::from("【唤醒粘贴测试】这是 Dispatch 开发会话自己发的测试消息，用来检查 Wake 把整段正文贴进 Claude 输入框的效果。收到后什么都不用做，不要运行任何命令，也不要回复发信人。\n\n");
        for i in 1..=12 {
            body.push_str(&format!("第 {i} 段：长消息要原样到达，包括换行、中文标点「」、English words, numbers 0123456789, and symbols <>&\"'`$ \\ /。\n"));
        }
        body.push_str("\n```rust\nfn main() {\n    println!(\"code block survives the paste\");\n}\n```\n\n最后一行：END-OF-WAKE-TEST");
        let mut l = Letter {
            id: "cccfea12-9b0b-4913-9db5-9676e108f252".into(),
            dispatch_id: "e1ce52ad-4b0b-494f-a197-d24a1b7f6b99".into(),
            from: "cli".into(),
            from_name: "唤醒测试".into(),
            to: to.clone(),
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
        let text = dispatch_core::hook::typed_text(&s, &[l.id.clone()]).expect("the text to type");
        std::fs::write(&out, &text).unwrap();
        let url = format!("claude://code/continue?session={session}");
        assert!(std::process::Command::new("open").arg(&url).status().unwrap().success());
        let t = std::time::Instant::now();
        let r = super::type_line(&text);
        eprintln!("type_line: {r:?} after {:?}, {} chars", t.elapsed(), text.chars().count());
        r.unwrap();
    }
}
