//! Stay Awake (the menu bar item's switch): while it's on, the computer doesn't go to sleep when
//! left alone, so its agents keep working and a phone can reach it. The display may still sleep.
//! It's macOS's power assertion `PreventUserIdleSystemSleep`, as `caffeinate -i` holds it; closing
//! a laptop's lid still sleeps it.
//!
//! Even With Lid Closed (shown while Stay Awake is on) keeps it awake with the lid closed too. No
//! assertion does that: it's the system setting `pmset -a disablesleep 1`, which only root may
//! change. So the first time, macOS asks for your password to add one rule to sudoers
//! ([`SUDOERS_FILE`]) letting you, and only you, run exactly `pmset -a disablesleep 0` and `1`;
//! from then on it's switched with `sudo -n`, without asking, including when the server quits.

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
        Self::named("Space: Stay Awake")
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
                    tracing::info!("staying awake");
                } else {
                    tracing::warn!("couldn't stay awake (IOKit error {result:#x})");
                }
            }
            (false, Some(id)) => {
                unsafe { IOPMAssertionRelease(id) };
                self.held = None;
                tracing::info!("sleeping when idle again");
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

// ----- Even With Lid Closed -----------------------------------------------------------------------

/// The sudoers rule's file (no `.` in it: sudo skips such files in `sudoers.d`).
pub const SUDOERS_FILE: &str = "/etc/sudoers.d/space-lid-closed";
const PMSET: &str = "/usr/bin/pmset";

/// The rule letting `user` switch lid-closed sleep, and nothing else.
fn sudoers_rule(user: &str) -> String {
    format!("{user} ALL=(root) NOPASSWD: {PMSET} -a disablesleep 0, {PMSET} -a disablesleep 1")
}

/// Whether closing the lid sleeps the computer (`pmset -g`'s `SleepDisabled`).
pub fn lid_closed_sleep_disabled() -> bool {
    std::process::Command::new(PMSET).arg("-g").output().is_ok_and(|o| sleep_disabled_in(&String::from_utf8_lossy(&o.stdout)))
}

fn sleep_disabled_in(pmset_g: &str) -> bool {
    pmset_g.lines().any(|l| {
        let mut words = l.split_whitespace();
        words.next() == Some("SleepDisabled") && words.next() == Some("1")
    })
}

/// Switch lid-closed sleep off (`true`: stay awake with the lid closed) or back on, without
/// asking: it works once the sudoers rule is there.
pub fn set_lid_closed(on: bool) -> Result<(), String> {
    let out = std::process::Command::new("/usr/bin/sudo")
        .args(["-n", PMSET, "-a", "disablesleep", if on { "1" } else { "0" }])
        .stdin(std::process::Stdio::null())
        .output()
        .map_err(|e| format!("running sudo: {e}"))?;
    if out.status.success() {
        tracing::info!("{}", if on { "staying awake with the lid closed" } else { "sleeping when the lid closes again" });
        Ok(())
    } else {
        Err(String::from_utf8_lossy(&out.stderr).trim().to_string())
    }
}

/// Turn Even With Lid Closed on, asking for your password (macOS's own dialog) to add the sudoers
/// rule first if it isn't there. `Err(None)`: you cancelled.
pub fn enable_lid_closed() -> Result<(), Option<String>> {
    if set_lid_closed(true).is_ok() {
        return Ok(());
    }
    // This process's user (an app opened from the Dock may have no `$USER`).
    let user = std::process::Command::new("/usr/bin/id")
        .arg("-un")
        .output()
        .ok()
        .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
        .filter(|u| !u.is_empty() && u.chars().all(|c| c.is_ascii_alphanumeric() || "._-".contains(c)));
    let Some(user) = user else { return Err(Some("couldn't tell which user this is".into())) };
    // Checked by visudo before it's installed, so a bad rule can never break sudo.
    let script = format!(
        "f=$(/usr/bin/mktemp) && /usr/bin/printf '%s\\n' '{rule}' > \"$f\" && /usr/sbin/visudo -cqf \"$f\" && /usr/bin/install -m 0440 -o root -g wheel \"$f\" {SUDOERS_FILE}; rc=$?; /bin/rm -f \"$f\"; [ $rc -eq 0 ] && {PMSET} -a disablesleep 1",
        rule = sudoers_rule(&user)
    );
    let prompt = "Space wants to keep this Mac awake with its lid closed. Your password lets it switch that setting from now on (it adds one rule to sudoers).";
    let out = std::process::Command::new("/usr/bin/osascript")
        .args(["-e", "on run argv", "-e", "do shell script (item 1 of argv) with prompt (item 2 of argv) with administrator privileges", "-e", "end run", &script, prompt])
        .stdin(std::process::Stdio::null())
        .output()
        .map_err(|e| Some(format!("running osascript: {e}")))?;
    if out.status.success() {
        tracing::info!("added {SUDOERS_FILE}; staying awake with the lid closed");
        return Ok(());
    }
    let err = String::from_utf8_lossy(&out.stderr).trim().to_string();
    // -128: "User canceled."
    if err.contains("-128") { Err(None) } else { Err(Some(err)) }
}

#[cfg(test)]
mod tests {
    use super::{Awake, sleep_disabled_in, sudoers_rule};

    #[test]
    fn reads_whether_lid_closed_sleep_is_off() {
        assert!(sleep_disabled_in("System-wide power settings:\n SleepDisabled\t\t1\nCurrently in use:\n sleep 1\n"));
        assert!(!sleep_disabled_in(" SleepDisabled\t\t0\n sleep 1\n"));
        assert!(!sleep_disabled_in(" sleep 1\n"));
    }

    #[test]
    fn the_rule_allows_only_switching_lid_closed_sleep() {
        assert_eq!(sudoers_rule("me"), "me ALL=(root) NOPASSWD: /usr/bin/pmset -a disablesleep 0, /usr/bin/pmset -a disablesleep 1");
    }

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
