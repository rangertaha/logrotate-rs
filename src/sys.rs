//! Users, groups and effective ids, through the C library.

use std::ffi::{CStr, CString};
use std::io;
use std::path::Path;

pub fn euid() -> u32 {
    // SAFETY: no arguments, cannot fail.
    unsafe { libc::geteuid() }
}

pub fn egid() -> u32 {
    // SAFETY: no arguments, cannot fail.
    unsafe { libc::getegid() }
}

/// A user's uid and primary gid, by name or else by number.
pub fn lookup_user(name: &str) -> Option<(u32, u32)> {
    let c = CString::new(name).ok()?;
    let mut buf = vec![0u8; 16384];
    // SAFETY: getpwnam_r writes into pwd and buf, both sized here.
    let mut pwd: libc::passwd = unsafe { std::mem::zeroed() };
    let mut result: *mut libc::passwd = std::ptr::null_mut();
    let rc = unsafe {
        libc::getpwnam_r(
            c.as_ptr(),
            &mut pwd,
            buf.as_mut_ptr().cast(),
            buf.len(),
            &mut result,
        )
    };
    if rc == 0 && !result.is_null() {
        return Some((pwd.pw_uid, pwd.pw_gid));
    }
    let uid: u32 = name.parse().ok()?;
    // A number with no passwd entry: its primary group is unknown.
    Some((uid, egid()))
}

/// A group's gid, by name or else by number.
pub fn lookup_group(name: &str) -> Option<u32> {
    let c = CString::new(name).ok()?;
    let mut buf = vec![0u8; 16384];
    // SAFETY: getgrnam_r writes into grp and buf, both sized here.
    let mut grp: libc::group = unsafe { std::mem::zeroed() };
    let mut result: *mut libc::group = std::ptr::null_mut();
    let rc = unsafe {
        libc::getgrnam_r(
            c.as_ptr(),
            &mut grp,
            buf.as_mut_ptr().cast(),
            buf.len(),
            &mut result,
        )
    };
    if rc == 0 && !result.is_null() {
        return Some(grp.gr_gid);
    }
    name.parse().ok()
}

/// The name of a uid, for messages.
pub fn user_name(uid: u32) -> Option<String> {
    let mut buf = vec![0u8; 16384];
    // SAFETY: as in lookup_user.
    let mut pwd: libc::passwd = unsafe { std::mem::zeroed() };
    let mut result: *mut libc::passwd = std::ptr::null_mut();
    let rc = unsafe {
        libc::getpwuid_r(
            uid,
            &mut pwd,
            buf.as_mut_ptr().cast(),
            buf.len(),
            &mut result,
        )
    };
    if rc != 0 || result.is_null() {
        return None;
    }
    // SAFETY: pw_name points into buf, which is still alive.
    Some(
        unsafe { CStr::from_ptr(pwd.pw_name) }
            .to_string_lossy()
            .into_owned(),
    )
}

/// Sets the effective group and user id. Group first, while we may still
/// have the privilege to change it.
pub fn switch_ids(uid: u32, gid: u32) -> io::Result<()> {
    // SAFETY: plain system calls.
    if unsafe { libc::setegid(gid) } != 0 {
        return Err(io::Error::last_os_error());
    }
    if unsafe { libc::seteuid(uid) } != 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

/// Goes back to the ids we started with: user first, to regain the right
/// to change the group.
pub fn restore_ids(uid: u32, gid: u32) -> io::Result<()> {
    // SAFETY: plain system calls.
    if unsafe { libc::seteuid(uid) } != 0 {
        return Err(io::Error::last_os_error());
    }
    if unsafe { libc::setegid(gid) } != 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

/// chown(2) on a path, without following a final symlink.
pub fn chown(path: &Path, uid: u32, gid: u32) -> io::Result<()> {
    std::os::unix::fs::lchown(path, Some(uid), Some(gid))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lookups() {
        assert_eq!(lookup_user("root"), Some((0, 0)));
        assert_eq!(lookup_group("root"), Some(0));
        assert_eq!(lookup_user("4242").map(|u| u.0), Some(4242));
        assert_eq!(lookup_group("4242"), Some(4242));
        assert_eq!(lookup_user("no-such-user-here"), None);
        assert_eq!(lookup_group("no-such-group-here"), None);
        assert_eq!(lookup_user("a\0b"), None);
        assert_eq!(user_name(0).as_deref(), Some("root"));
        assert!(user_name(euid()).is_some());
    }

    #[test]
    fn switching_to_self_works() {
        let (u, g) = (euid(), egid());
        switch_ids(u, g).unwrap();
        restore_ids(u, g).unwrap();
        if u != 0 {
            assert!(switch_ids(0, 0).is_err());
        }
    }
}
