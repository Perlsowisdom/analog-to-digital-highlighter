//! Sign-ins, in Windows Credential Manager. They are kept the way the app's earlier versions kept
//! them (with Python's keyring), so that nobody has to sign in again: the newest one is under the
//! app's name, and older ones are under "name@app".

use std::ptr::null_mut;
use windows_sys::Win32::Foundation::{GetLastError, ERROR_NOT_FOUND, FILETIME};
use windows_sys::Win32::Security::Credentials::{
    CredDeleteW, CredFree, CredReadW, CredWriteW, CREDENTIALW, CRED_PERSIST_ENTERPRISE, CRED_TYPE_GENERIC,
};

/// The app's first name. Sign-ins from then are still found.
const OLD_NAME: &str = "Scan to Ebook";

fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain([0]).collect()
}

/// The name and the secret under a target.
fn read(target: &str) -> Option<(String, String)> {
    let mut found: *mut CREDENTIALW = null_mut();
    // SAFETY: Windows fills in found, which stays valid until CredFree. Its name ends in a 0.
    unsafe {
        if CredReadW(wide(target).as_ptr(), CRED_TYPE_GENERIC, 0, &mut found) == 0 {
            return None;
        }
        let kept = &*found;
        let mut name = Vec::new();
        while !kept.UserName.is_null() && *kept.UserName.add(name.len()) != 0 {
            name.push(*kept.UserName.add(name.len()));
        }
        let blob = match kept.CredentialBlobSize as usize {
            0 => &[],
            size => std::slice::from_raw_parts(kept.CredentialBlob, size),
        };
        let units: Vec<u16> = blob.chunks_exact(2).map(|b| u16::from_le_bytes([b[0], b[1]])).collect();
        let secret = String::from_utf16_lossy(&units);
        CredFree(found.cast());
        Some((String::from_utf16_lossy(&name), secret))
    }
}

fn write(target: &str, name: &str, secret: &str) {
    let (mut target, mut name, mut comment) = (wide(target), wide(name), wide("Stored using python-keyring"));
    let mut blob: Vec<u8> = secret.encode_utf16().flat_map(u16::to_le_bytes).collect();
    let credential = CREDENTIALW {
        Flags: 0,
        Type: CRED_TYPE_GENERIC,
        TargetName: target.as_mut_ptr(),
        Comment: comment.as_mut_ptr(),
        LastWritten: FILETIME { dwLowDateTime: 0, dwHighDateTime: 0 },
        CredentialBlobSize: blob.len() as u32,
        CredentialBlob: blob.as_mut_ptr(),
        Persist: CRED_PERSIST_ENTERPRISE,
        AttributeCount: 0,
        Attributes: null_mut(),
        TargetAlias: null_mut(),
        UserName: name.as_mut_ptr(),
    };
    // SAFETY: everything the credential points to lives until the end of this function.
    if unsafe { CredWriteW(&credential, 0) } == 0 {
        let why = unsafe { GetLastError() };
        highlighter::log::note(&format!("Windows didn't keep a sign-in ({why})"));
    }
}

fn delete(target: &str) {
    // SAFETY: the target ends in a 0.
    let why = unsafe {
        if CredDeleteW(wide(target).as_ptr(), CRED_TYPE_GENERIC, 0) != 0 { ERROR_NOT_FOUND } else { GetLastError() }
    };
    if why != ERROR_NOT_FOUND {
        highlighter::log::note(&format!("Windows didn't forget a sign-in ({why})"));
    }
}

fn aside(name: &str, app: &str) -> String {
    format!("{name}@{app}")
}

pub fn get(name: &str) -> Option<String> {
    [highlighter::NAME, OLD_NAME].into_iter().find_map(|app| {
        let kept = [app.to_owned(), aside(name, app)].iter().filter_map(|t| read(t)).find(|kept| kept.0 == name);
        kept.map(|(_, secret)| secret)
    })
}

pub fn keep(name: &str, secret: &str) {
    let app = highlighter::NAME;
    // The one that has the app's own name moves aside, unless this replaces it.
    if let Some((other, kept)) = read(app).filter(|kept| kept.0 != name) {
        write(&aside(&other, app), &other, &kept);
    }
    // An older copy of this one would only be in the way.
    delete(&aside(name, app));
    write(app, name, secret);
}

pub fn forget(name: &str) {
    for app in [highlighter::NAME, OLD_NAME] {
        for target in [app.to_owned(), aside(name, app)] {
            if read(&target).is_some_and(|kept| kept.0 == name) {
                delete(&target);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn keeps_several_and_forgets_one() {
        super::keep("test one", "sign-in “1”");
        super::keep("test two", "2");
        super::keep("test one", "3");
        assert_eq!(super::get("test one").as_deref(), Some("3"));
        assert_eq!(super::get("test two").as_deref(), Some("2"));
        super::forget("test one");
        assert_eq!(super::get("test one"), None);
        assert_eq!(super::get("test two").as_deref(), Some("2"));
        super::forget("test two");
        assert_eq!(super::get("test two"), None);
    }
}
