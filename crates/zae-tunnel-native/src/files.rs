//! Files that only their user can read.

use std::{
    fs::DirBuilder,
    io::{self, Seek, Write},
    path::Path,
};

use tempfile::NamedTempFile;

/// A file that is its user's alone from its creation, and has no name of its own yet.
/// It is gone when it is dropped.
pub struct Draft(NamedTempFile);

impl Draft {
    /// Makes one in a folder, which is made or becomes its user's alone.
    pub fn new(folder: &Path) -> io::Result<Draft> {
        private_folder(folder)?;
        Ok(Draft(NamedTempFile::new_in(folder)?))
    }

    /// Makes one beside a file that is there, to take its place, in a folder that is
    /// not made again when it is gone, as after it was removed.
    pub fn beside(file: &Path) -> io::Result<Draft> {
        let folder = file.parent().unwrap_or(Path::new("."));
        if !file.try_exists()? {
            let gone = format!("{} is gone", file.display());
            return Err(io::Error::new(io::ErrorKind::NotFound, gone));
        }
        Ok(Draft(NamedTempFile::new_in(folder)?))
    }

    /// Makes this all that is in it, and waits until the disk has it.
    pub fn write(&mut self, contents: &[u8]) -> io::Result<()> {
        let file = self.0.as_file_mut();
        file.set_len(0)?;
        file.rewind()?;
        file.write_all(contents)?;
        file.sync_all()
    }

    /// Gives it a name in its folder, in place of any other file of that name. So there
    /// is no time at which another can read it, and no time at which half of it is
    /// there.
    pub fn keep(self, file: &Path) -> io::Result<()> {
        self.0.persist(file)?;
        Ok(())
    }
}

/// Makes the folder, or makes the one that is there its user's alone. On Windows that
/// is its user's, the system's and the administrators', whatever the folder it is in
/// gives, and what is made in it after is so too.
pub fn private_folder(folder: &Path) -> io::Result<()> {
    let mut builder = DirBuilder::new();
    builder.recursive(true);
    #[cfg(unix)]
    {
        use std::{
            fs,
            os::unix::fs::{DirBuilderExt, PermissionsExt},
        };
        builder.mode(0o700).create(folder)?;
        fs::set_permissions(folder, fs::Permissions::from_mode(0o700))
    }
    #[cfg(windows)]
    {
        builder.create(folder)?;
        let refused = |why: io::Error| {
            let folder = folder.display();
            io::Error::new(
                why.kind(),
                format!("{folder} cannot be made its user's alone: {why}"),
            )
        };
        let user = dacl::user().map_err(refused)?;
        let owner = dacl::owner(folder).map_err(refused)?;
        // Its owner may always change who reads it, whatever it is given.
        if !owned_by_one_of_us(&owner, &user) {
            let folder = folder.display();
            return Err(io::Error::new(
                io::ErrorKind::PermissionDenied,
                format!(
                    "{folder} belongs to {owner}, who may let others read it: name a folder \
                     that this user made"
                ),
            ));
        }
        // As Windows writes it, which names the system and the administrators so.
        let private = dacl::as_windows_writes(&private_descriptor(&user)).map_err(refused)?;
        // Setting it again makes Windows go through all that is in the folder, while
        // another process may be writing there.
        if as_given(&dacl::of(folder).map_err(refused)?) != as_given(&private) {
            dacl::set(folder, &private).map_err(refused)?;
        }
        Ok(())
    }
    #[cfg(not(any(unix, windows)))]
    builder.create(folder)
}

#[cfg(windows)]
mod dacl {
    use std::{
        ffi::c_void,
        io,
        os::windows::ffi::OsStrExt,
        path::Path,
        ptr::{null, null_mut},
    };

    use windows_sys::Win32::{
        Foundation::{CloseHandle, HANDLE, LocalFree},
        Security::{
            ACL, Authorization::*, DACL_SECURITY_INFORMATION, GetSecurityDescriptorDacl,
            GetTokenInformation, OWNER_SECURITY_INFORMATION, PROTECTED_DACL_SECURITY_INFORMATION,
            PSECURITY_DESCRIPTOR, PSID, TOKEN_QUERY, TOKEN_USER, TokenUser,
        },
        System::Threading::{GetCurrentProcess, OpenProcessToken},
    };

    /// What Windows gave us, which is ours to give back.
    struct Local(*mut c_void);

    impl Drop for Local {
        fn drop(&mut self) {
            // SAFETY: it holds what LocalAlloc gave, or nothing, and is dropped once.
            unsafe { LocalFree(self.0) };
        }
    }

    struct Token(HANDLE);

    impl Drop for Token {
        fn drop(&mut self) {
            // SAFETY: it holds a handle that OpenProcessToken opened, and is dropped once.
            unsafe { CloseHandle(self.0) };
        }
    }

    fn checked(succeeded: i32) -> io::Result<()> {
        match succeeded {
            0 => Err(io::Error::last_os_error()),
            _ => Ok(()),
        }
    }

    fn answered(status: u32) -> io::Result<()> {
        match status {
            0 => Ok(()),
            _ => Err(io::Error::from_raw_os_error(status as i32)),
        }
    }

    fn wide(path: &Path) -> Vec<u16> {
        path.as_os_str().encode_wide().chain([0]).collect()
    }

    /// Text that Windows gave, up to its nul.
    ///
    /// # Safety
    ///
    /// `text` points to UTF-16 that ends with a nul.
    unsafe fn text(text: &Local) -> String {
        let start = text.0.cast::<u16>();
        let mut length = 0;
        // SAFETY: the caller says a nul ends it.
        while unsafe { *start.add(length) } != 0 {
            length += 1;
        }
        // SAFETY: all `length` of them were read above.
        String::from_utf16_lossy(unsafe { std::slice::from_raw_parts(start, length) })
    }

    /// The user this process runs as, as a SID.
    pub fn user() -> io::Result<String> {
        let mut token = null_mut();
        // SAFETY: the process's own handle needs no closing; `token` is written once.
        checked(unsafe { OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token) })?;
        let token = Token(token);
        let mut length = 0;
        // SAFETY: with no buffer, it writes only the length it needs, and fails.
        unsafe { GetTokenInformation(token.0, TokenUser, null_mut(), 0, &mut length) };
        // In u64s, so that it is aligned for the TOKEN_USER at its start.
        let mut buffer = vec![0u64; (length as usize).div_ceil(8)];
        // SAFETY: the buffer has `length` bytes.
        checked(unsafe {
            GetTokenInformation(
                token.0,
                TokenUser,
                buffer.as_mut_ptr().cast(),
                length,
                &mut length,
            )
        })?;
        // SAFETY: it holds a TOKEN_USER, whose SID is in the buffer too.
        let sid = unsafe { (*buffer.as_ptr().cast::<TOKEN_USER>()).User.Sid };
        // SAFETY: `sid` is one, in `buffer`.
        unsafe { sid_text(sid) }
    }

    /// A SID as text, in numbers (`S-1-5-18`), never as SDDL's short names (`SY`).
    ///
    /// # Safety
    ///
    /// `sid` is a SID.
    unsafe fn sid_text(sid: PSID) -> io::Result<String> {
        let mut sddl = null_mut();
        // SAFETY: `sid` is a SID; `sddl` is written once, with what LocalAlloc gave.
        checked(unsafe { ConvertSidToStringSidW(sid, &mut sddl) })?;
        let sddl = Local(sddl.cast());
        // SAFETY: a SID's text ends with a nul.
        Ok(unsafe { text(&sddl) })
    }

    /// What Windows tells of a folder: `what` of its security descriptor.
    fn named(folder: &Path, what: u32, owner: *mut PSID) -> io::Result<Local> {
        let name = wide(folder);
        let mut descriptor: PSECURITY_DESCRIPTOR = null_mut();
        // SAFETY: `name` ends with a nul; `descriptor` is written once, with what
        // LocalAlloc gave, and `owner`, when it is asked for, with a SID in it.
        answered(unsafe {
            GetNamedSecurityInfoW(
                name.as_ptr(),
                SE_FILE_OBJECT,
                what,
                owner,
                null_mut(),
                null_mut(),
                null_mut(),
                &mut descriptor,
            )
        })?;
        Ok(Local(descriptor))
    }

    /// Who owns a folder, as a SID in numbers.
    pub fn owner(folder: &Path) -> io::Result<String> {
        let mut owner: PSID = null_mut();
        let descriptor = named(folder, OWNER_SECURITY_INFORMATION, &mut owner)?;
        // SAFETY: `owner` is a SID in `descriptor`, which is still held.
        let owner = unsafe { sid_text(owner) };
        drop(descriptor);
        owner
    }

    /// A folder's permissions, in SDDL.
    pub fn of(folder: &Path) -> io::Result<String> {
        let descriptor = named(folder, DACL_SECURITY_INFORMATION, null_mut())?;
        dacl_text(&descriptor)
    }

    /// Permissions in SDDL, as Windows writes them: with its short names for the SIDs it
    /// has short names for, as [`of`] reads them.
    pub fn as_windows_writes(sddl: &str) -> io::Result<String> {
        dacl_text(&descriptor(sddl)?)
    }

    /// A security descriptor of SDDL.
    fn descriptor(sddl: &str) -> io::Result<Local> {
        let sddl: Vec<u16> = sddl.encode_utf16().chain([0]).collect();
        let mut descriptor: PSECURITY_DESCRIPTOR = null_mut();
        // SAFETY: `sddl` ends with a nul; `descriptor` is written once, with what
        // LocalAlloc gave.
        checked(unsafe {
            ConvertStringSecurityDescriptorToSecurityDescriptorW(
                sddl.as_ptr(),
                SDDL_REVISION_1,
                &mut descriptor,
                null_mut(),
            )
        })?;
        Ok(Local(descriptor))
    }

    /// A security descriptor's DACL, in SDDL.
    fn dacl_text(descriptor: &Local) -> io::Result<String> {
        let mut sddl = null_mut();
        // SAFETY: `descriptor` is one; `sddl` is written once, with what LocalAlloc gave.
        checked(unsafe {
            ConvertSecurityDescriptorToStringSecurityDescriptorW(
                descriptor.0,
                SDDL_REVISION_1,
                DACL_SECURITY_INFORMATION,
                &mut sddl,
                null_mut(),
            )
        })?;
        let sddl = Local(sddl.cast());
        // SAFETY: the text ends with a nul.
        Ok(unsafe { text(&sddl) })
    }

    /// Gives a folder these permissions, in SDDL, and what is in it those it takes from
    /// the folder.
    pub fn set(folder: &Path, sddl: &str) -> io::Result<()> {
        let descriptor = descriptor(sddl)?;
        let (mut present, mut defaulted, mut acl) = (0, 0, null_mut::<ACL>());
        // SAFETY: `descriptor` is one; the ACL it points to lives as long as it does.
        checked(unsafe {
            GetSecurityDescriptorDacl(descriptor.0, &mut present, &mut acl, &mut defaulted)
        })?;
        let name = wide(folder);
        // The ACL alone is given, without the descriptor's `P`, so it is said again. This
        // call, unlike SetFileSecurityW, passes the change to what is in the folder.
        // SAFETY: `name` ends with a nul, and `acl` is one, in `descriptor`.
        answered(unsafe {
            SetNamedSecurityInfoW(
                name.as_ptr(),
                SE_FILE_OBJECT,
                DACL_SECURITY_INFORMATION | PROTECTED_DACL_SECURITY_INFORMATION,
                null_mut(),
                null_mut(),
                acl,
                null(),
            )
        })
    }
}

/// A folder's permissions on Windows, in SDDL: all access for the user, the system and
/// the administrators, given to what is made in it, and nothing from its parent.
#[cfg(any(windows, test))]
fn private_descriptor(user: &str) -> String {
    format!("D:P(A;OICI;FA;;;{user})(A;OICI;FA;;;SY)(A;OICI;FA;;;BA)")
}

/// A folder's permissions in SDDL, as Windows reads them back, as they were given: with
/// no `AI`, which Windows adds to a DACL that it passed on to what is in the folder.
#[cfg(any(windows, test))]
fn as_given(sddl: &str) -> String {
    let Some(dacl) = sddl.strip_prefix("D:") else {
        return sddl.to_owned();
    };
    let (flags, entries) = dacl.split_at(dacl.find('(').unwrap_or(dacl.len()));
    format!("D:{}{entries}", flags.replace("AI", ""))
}

/// Whether a folder's owner, a SID in numbers, is the user, the system (`S-1-5-18`) or
/// the administrators (`S-1-5-32-544`): those its permissions let in already.
#[cfg(any(windows, test))]
fn owned_by_one_of_us(owner: &str, user: &str) -> bool {
    owner == user || owner == "S-1-5-18" || owner == "S-1-5-32-544"
}

#[cfg(test)]
mod tests {
    use std::fs;

    use super::Draft;

    /// What Windows is told of a folder, in its own words (SDDL): `P` keeps out what
    /// the folder it is in would give, `OICI` gives what follows to the folders and
    /// files made in it, `FA` is all access, `SY` the system, `BA` the administrators.
    #[test]
    fn on_windows_a_folder_is_its_users_the_systems_and_the_administrators_and_takes_nothing_from_its_parent()
     {
        let user = "S-1-5-21-1004336348-1177238915-682003330-1001";
        assert_eq!(
            super::private_descriptor(user),
            "D:P(A;OICI;FA;;;S-1-5-21-1004336348-1177238915-682003330-1001)\
             (A;OICI;FA;;;SY)(A;OICI;FA;;;BA)"
        );
    }

    /// Windows marks a DACL it passed on to what is in a folder as such (`AI`), which the
    /// one given does not say: the two are the same permissions.
    #[test]
    fn on_windows_a_folder_whose_permissions_were_passed_on_is_as_it_was_made() {
        let given = "D:P(A;OICI;FA;;;S-1-5-21-1-2-3-1001)(A;OICI;FA;;;SY)(A;OICI;FA;;;BA)";
        let read = "D:PAI(A;OICI;FA;;;S-1-5-21-1-2-3-1001)(A;OICI;FA;;;SY)(A;OICI;FA;;;BA)";
        assert_eq!(super::as_given(read), given);
        assert_eq!(super::as_given(given), given);
        // A DACL that is not protected is not one given.
        assert_ne!(
            super::as_given("D:AI(A;OICI;FA;;;SY)"),
            "D:P(A;OICI;FA;;;SY)"
        );
    }

    /// The owner of a folder may always change who reads it, so a folder that another
    /// user made, at a path the user names, is refused rather than made private: the
    /// user, the system and the administrators may own it, and nobody else.
    #[test]
    fn on_windows_a_folder_that_another_user_owns_is_refused() {
        let user = "S-1-5-21-1-2-3-1001";
        for owner in [user, "S-1-5-18", "S-1-5-32-544"] {
            assert!(super::owned_by_one_of_us(owner, user), "{owner}");
        }
        for owner in ["S-1-5-21-1-2-3-1002", "S-1-1-0", "S-1-5-32-545", ""] {
            assert!(!super::owned_by_one_of_us(owner, user), "{owner}");
        }
    }

    /// A folder that `ZAE_TUNNEL_CONFIG_DIR` names may be in one that every user reads.
    #[cfg(windows)]
    #[test]
    fn on_windows_a_folder_and_what_is_in_it_are_its_users_alone_whatever_its_parent_gives() {
        use std::{path::Path, process::Command};

        let parent = tempfile::tempdir().unwrap();
        // Every user (S-1-1-0) may read the parent, and what is made in it after.
        let granted = Command::new("icacls")
            .arg(parent.path())
            .args(["/grant", "*S-1-1-0:(OI)(CI)R"])
            .output()
            .unwrap();
        assert!(granted.status.success(), "{granted:?}");
        // A folder that was there before, with a file that is not written again.
        let there = parent.path().join("there");
        fs::create_dir(&there).unwrap();
        fs::write(there.join("brokers.json"), "{}").unwrap();
        let made = parent.path().join("made").join("tunnels");
        for folder in [&there, &made] {
            let mut draft = Draft::new(folder).unwrap();
            draft.write(b"{}").unwrap();
            draft.keep(&folder.join("registration.json")).unwrap();
        }

        let script = "$ErrorActionPreference = 'Stop'; \
            'me ' + [Security.Principal.WindowsIdentity]::GetCurrent().User.Value; \
            $acl = Get-Acl -LiteralPath $env:ZAE_TEST_PATH; \
            'protected ' + $acl.AreAccessRulesProtected; \
            $acl.GetAccessRules($true, $true, [Security.Principal.SecurityIdentifier]) | \
            ForEach-Object { \"$($_.AccessControlType) $($_.IdentityReference.Value)\" }";
        let rules = |path: &Path| {
            let output = Command::new("powershell.exe")
                .args(["-NoProfile", "-NonInteractive", "-Command", script])
                .env("ZAE_TEST_PATH", path)
                .output()
                .unwrap();
            assert!(output.status.success(), "{path:?}: {output:?}");
            String::from_utf8(output.stdout).unwrap()
        };
        let paths = [
            there.clone(),
            there.join("brokers.json"),
            there.join("registration.json"),
            made.clone(),
            made.join("registration.json"),
        ];
        for path in &paths {
            let printed = rules(path);
            let mut lines = printed.lines();
            let me = lines.next().unwrap().strip_prefix("me ").unwrap();
            let protected = lines.next().unwrap() == "protected True";
            assert_eq!(protected, path.is_dir(), "{path:?}: {printed}");
            let mut allowed: Vec<_> = lines.collect();
            allowed.sort_unstable();
            allowed.dedup();
            // The user, the system and the administrators.
            let mut expected = vec![
                format!("Allow {me}"),
                "Allow S-1-5-18".to_owned(),
                "Allow S-1-5-32-544".to_owned(),
            ];
            expected.sort_unstable();
            assert_eq!(allowed, expected, "{path:?}: {printed}");
        }
        // As Windows reads it back, so that a folder that is so is left as it is.
        let user = super::dacl::user().unwrap();
        let private = super::dacl::as_windows_writes(&super::private_descriptor(&user)).unwrap();
        for folder in [&there, &made] {
            let found = super::dacl::of(folder).unwrap();
            assert_eq!(
                super::as_given(&found),
                super::as_given(&private),
                "{folder:?}"
            );
            assert!(super::owned_by_one_of_us(
                &super::dacl::owner(folder).unwrap(),
                &user
            ));
        }
    }

    #[test]
    fn a_draft_beside_a_file_whose_folder_is_gone_makes_no_folder() {
        let home = tempfile::tempdir().unwrap();
        let folder = home.path().join("tunnel");
        fs::create_dir(&folder).unwrap();
        let file = folder.join("registration.json");
        fs::write(&file, "old").unwrap();
        let mut draft = Draft::beside(&file).unwrap();
        draft.write(b"new").unwrap();
        draft.keep(&file).unwrap();
        assert_eq!(fs::read_to_string(&file).unwrap(), "new");

        fs::remove_dir_all(&folder).unwrap();
        let Err(gone) = Draft::beside(&file) else {
            panic!("a draft beside a file that is gone");
        };
        let gone = gone.to_string();
        assert!(gone.contains(&*file.to_string_lossy()), "{gone}");
        assert!(!folder.exists());
    }
}
