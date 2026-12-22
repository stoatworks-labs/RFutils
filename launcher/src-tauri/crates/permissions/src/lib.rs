//! Checks the macOS permissions an app needs when it starts, and asks for the
//! ones that are missing. Does nothing on other systems.
//!
//! The work is in `native/StoatworksPermissions.m`, which the C++ and Swift apps
//! compile as well. Its header comment says what macOS does and does not allow.
//!
//! Master copy: stoatworks-labs/av-launcher, `src-tauri/crates/permissions`.

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Permission {
    Microphone,
    Camera,
    ScreenRecording,
    Accessibility,
    LocalNetwork,
    /// Controlling another app with Apple Events.
    Automation {
        bundle_id: String,
        name: String,
    },
}

#[derive(Debug, Clone)]
pub struct Request {
    pub permission: Permission,
    /// One sentence, shown when the permission is off: what does not work without it.
    pub why: String,
}

impl Request {
    pub fn new(permission: Permission, why: impl Into<String>) -> Self {
        Request {
            permission,
            why: why.into(),
        }
    }
}

/// Returns at once; prompts are raised from a thread of their own.
#[cfg(target_os = "macos")]
pub fn check_at_launch(requests: &[Request]) {
    use std::ffi::{c_char, c_int, CString};
    use std::ptr::null;

    #[repr(C)]
    struct Raw {
        kind: c_int,
        why: *const c_char,
        target: *const c_char,
        target_name: *const c_char,
    }
    extern "C" {
        fn swp_check_at_launch(requests: *const Raw, count: c_int);
    }

    // An interior NUL would only come from a config typo; drop the NULs.
    let c = |s: &str| CString::new(s.replace('\0', "")).unwrap_or_default();
    type Held = (c_int, CString, Option<(CString, CString)>);
    let held: Vec<Held> = requests
        .iter()
        .map(|r| {
            let (kind, target) = match &r.permission {
                Permission::Microphone => (1, None),
                Permission::Camera => (2, None),
                Permission::ScreenRecording => (3, None),
                Permission::Accessibility => (4, None),
                Permission::LocalNetwork => (5, None),
                Permission::Automation { bundle_id, name } => (6, Some((c(bundle_id), c(name)))),
            };
            (kind, c(&r.why), target)
        })
        .collect();
    let raw: Vec<Raw> = held
        .iter()
        .map(|(kind, why, target)| Raw {
            kind: *kind,
            why: why.as_ptr(),
            target: target.as_ref().map_or(null(), |t| t.0.as_ptr()),
            target_name: target.as_ref().map_or(null(), |t| t.1.as_ptr()),
        })
        .collect();
    // SAFETY: the strings outlive the call, which copies what it keeps.
    unsafe { swp_check_at_launch(raw.as_ptr(), raw.len() as c_int) }
}

#[cfg(not(target_os = "macos"))]
pub fn check_at_launch(_requests: &[Request]) {}

#[cfg(test)]
mod tests {
    use super::*;

    /// A test binary is not an app bundle, so this must neither ask nor block.
    #[test]
    fn does_nothing_outside_an_app() {
        check_at_launch(&[
            Request::new(Permission::LocalNetwork, "a"),
            Request::new(
                Permission::Automation {
                    bundle_id: "com.apple.finder".into(),
                    name: "Finder".into(),
                },
                "b",
            ),
        ]);
    }
}
