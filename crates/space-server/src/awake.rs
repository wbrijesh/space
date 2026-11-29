//! Keep Mac Awake (the menu bar item's switch): while it's on, the Mac doesn't go to sleep when
//! left alone, so its agents keep working and a phone can reach it. The display may still sleep.
//! It's macOS's power assertion `PreventUserIdleSystemSleep`, as `caffeinate -i` holds it; closing
//! a MacBook's lid still sleeps it.

use std::ffi::c_void;

use objc2_foundation::NSString;

/// `kIOPMAssertionLevelOn`.
const LEVEL_ON: u32 = 255;
/// `kIOReturnSuccess`.
const SUCCESS: i32 = 0;

#[link(name = "IOKit", kind = "framework")]
unsafe extern "C" {
    fn IOPMAssertionCreateWithName(kind: *const c_void, level: u32, name: *const c_void, id: *mut u32) -> i32;
    fn IOPMAssertionRelease(id: u32) -> i32;
}

/// The assertion, while held.
pub struct Awake {
    /// What `pmset -g assertions` lists it as.
    name: String,
    held: Option<u32>,
}

impl Default for Awake {
    fn default() -> Self {
        Self::named("Space: Keep Mac Awake")
    }
}

impl Awake {
    pub fn named(name: &str) -> Self {
        Self { name: name.to_string(), held: None }
    }

    pub fn is_on(&self) -> bool {
        self.held.is_some()
    }

    /// Hold the assertion (`true`) or let it go.
    pub fn set(&mut self, on: bool) {
        match (on, self.held) {
            (true, None) => {
                // NSString is toll-free bridged to CFString.
                let kind = NSString::from_str("PreventUserIdleSystemSleep");
                let name = NSString::from_str(&self.name);
                let mut id = 0u32;
                let result = unsafe {
                    IOPMAssertionCreateWithName(
                        &*kind as *const NSString as *const c_void,
                        LEVEL_ON,
                        &*name as *const NSString as *const c_void,
                        &mut id,
                    )
                };
                if result == SUCCESS {
                    self.held = Some(id);
                    tracing::info!("keeping the Mac awake");
                } else {
                    tracing::warn!("couldn't keep the Mac awake (IOKit error {result:#x})");
                }
            }
            (false, Some(id)) => {
                unsafe { IOPMAssertionRelease(id) };
                self.held = None;
                tracing::info!("letting the Mac sleep again");
            }
            _ => {}
        }
    }
}

impl Drop for Awake {
    fn drop(&mut self) {
        self.set(false);
    }
}

#[cfg(test)]
mod tests {
    use super::Awake;

    /// macOS lists the assertion while it's held (`pmset -g assertions`), and not after.
    #[test]
    fn the_assertion_is_held_while_on() {
        let name = format!("Space test {}", std::process::id());
        let listed = || {
            let out = std::process::Command::new("/usr/bin/pmset").args(["-g", "assertions"]).output().unwrap();
            String::from_utf8_lossy(&out.stdout).contains(&name)
        };
        let mut awake = Awake::named(&name);
        awake.set(true);
        assert!(awake.is_on() && listed());
        awake.set(false);
        assert!(!awake.is_on() && !listed());
    }
}
