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

/// Makes the folder, or makes the one that is there its user's alone. On Windows a
/// folder has the permissions of the one it is in, which for the local profile
/// folder are its user's alone, beside the system's and the administrators'.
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
    #[cfg(not(unix))]
    builder.create(folder)
}

#[cfg(test)]
mod tests {
    use std::fs;

    use super::Draft;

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
