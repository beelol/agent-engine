//! The host's static key: a 0600 file in a 0700 directory, created once, never replaced.

use crate::{noise, HostId};
use anyhow::{anyhow, ensure, Result};
use std::{
    fs::{self, DirBuilder, File, OpenOptions},
    io::{Read, Write},
    os::unix::fs::{DirBuilderExt, MetadataExt, OpenOptionsExt},
    path::Path,
};
use zeroize::Zeroizing;

pub(crate) fn secure_directory(path: &Path) -> Result<()> {
    match DirBuilder::new().mode(0o700).create(path) {
        Ok(()) => {}
        Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {}

        Err(error) => return Err(error.into()),
    }

    let meta = fs::symlink_metadata(path)?;
    ensure!(
        meta.is_dir()
            && !meta.file_type().is_symlink()
            && meta.mode() & 0o777 == 0o700
            && meta.uid() == rustix::process::geteuid().as_raw(),
        "unsafe identity directory"
    );

    Ok(())
}

pub(crate) fn validate_private_file(file: &File) -> Result<()> {
    let meta = file.metadata()?;
    ensure!(
        meta.is_file()
            && meta.mode() & 0o777 == 0o600
            && meta.uid() == rustix::process::geteuid().as_raw(),
        "unsafe private file"
    );

    Ok(())
}

pub struct HostIdentity {
    #[cfg_attr(not(feature = "store"), allow(dead_code))]
    pub(crate) private: Zeroizing<[u8; 32]>,
    pub(crate) public: [u8; 32],
    host_id: HostId,
}

impl HostIdentity {
    pub fn load_or_create(data_dir: &Path) -> Result<Self> {
        secure_directory(data_dir)?;
        let path = data_dir.join("host.key");
        if fs::symlink_metadata(&path).is_err_and(|e| e.kind() == std::io::ErrorKind::NotFound) {
            let mut secret = Zeroizing::new([0; 32]);
            getrandom::fill(secret.as_mut()).map_err(|e| anyhow!("random source failed: {e}"))?;
            let mut suffix = [0; 16];
            getrandom::fill(&mut suffix).map_err(|e| anyhow!("random source failed: {e}"))?;
            let temporary = data_dir.join(format!(".host-key-{}", noise::hex(&suffix)));
            let creation = (|| -> Result<()> {
                let mut file = OpenOptions::new()
                    .write(true)
                    .create_new(true)
                    .mode(0o600)
                    .custom_flags(rustix::fs::OFlags::NOFOLLOW.bits() as i32)
                    .open(&temporary)?;
                file.write_all(secret.as_ref())?;
                file.sync_all()?;
                match fs::hard_link(&temporary, &path) {
                    Ok(()) => {}
                    Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {}
                    Err(error) => return Err(error.into()),
                }

                File::open(data_dir)?.sync_all()?;
                Ok(())
            })();
            if temporary.exists() {
                fs::remove_file(&temporary)?;
            }

            creation?;
        }

        let mut file = OpenOptions::new()
            .read(true)
            .custom_flags(rustix::fs::OFlags::NOFOLLOW.bits() as i32)
            .open(&path)?;
        validate_private_file(&file)?;
        ensure!(file.metadata()?.len() == 32, "invalid host key length");
        let mut private = Zeroizing::new([0; 32]);
        file.read_exact(private.as_mut())?;
        let public = noise::public_of(&private)?;
        let host_id = HostId::from_public_key(&public);

        Ok(Self {
            private,
            public,
            host_id,
        })
    }

    pub fn host_id(&self) -> &HostId {
        &self.host_id
    }

    pub fn public_key(&self) -> &[u8; 32] {
        &self.public
    }
}
