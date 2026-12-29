//! Downloads and installs the speech model.

use anyhow::{bail, Context, Result};
use sha2::{Digest, Sha256};
use std::{
    fs, io,
    io::Read,
    path::{Path, PathBuf},
    sync::Arc,
    time::Duration,
};

const NAME: &str = "sherpa-onnx-nemo-parakeet-tdt-0.6b-v3-int8";
const BASE_URL: &str = "https://github.com/k2-fsa/sherpa-onnx/releases/download/asr-models";
const SHA256: &str = "45894326b0394a80b928be7f80dad937e94275acd0ebbd8de356c95f4d539f9d";
const SIZE: u64 = 488_140_948;

pub fn model_dir(models: &Path) -> PathBuf {
    models.join(NAME)
}

/// The folder only gets its final name once the download is complete and verified.
pub fn is_installed(models: &Path) -> bool {
    model_dir(models).is_dir()
}

/// Downloads the model into `models`, reporting progress as a percentage.
pub fn install(models: &Path, on_progress: impl FnMut(u8)) -> Result<()> {
    let response = ureq::AgentBuilder::new()
        .timeout_connect(Duration::from_secs(20))
        .timeout_read(Duration::from_secs(60))
        .try_proxy_from_env(true)
        .tls_connector(Arc::new(native_tls::TlsConnector::new()?))
        .build()
        .get(&format!("{BASE_URL}/{NAME}.tar.bz2"))
        .call()
        .context("Could not download the speech model")?;
    unpack(response.into_reader(), SIZE, SHA256, models, on_progress)
}

/// Unpacks into a temporary folder while hashing, then moves the model into place.
fn unpack(
    source: impl Read,
    size: u64,
    sha256: &str,
    models: &Path,
    on_progress: impl FnMut(u8),
) -> Result<()> {
    let staging = models.join(".incoming");
    if staging.exists() {
        fs::remove_dir_all(&staging)?;
    }
    fs::create_dir_all(&staging)?;

    let mut source = Tracked {
        source,
        hash: Sha256::new(),
        read: 0,
        size,
        percent: 0,
        on_progress,
    };
    let result = (|| {
        tar::Archive::new(bzip2::read::BzDecoder::new(&mut source))
            .unpack(&staging)
            .context("Speech model download was interrupted or is damaged")?;
        // The decoder can stop before the end of the file; the hash needs every byte.
        io::copy(&mut source, &mut io::sink())?;
        if format!("{:x}", source.hash.finalize_reset()) != sha256 {
            bail!("Speech model download failed its integrity check");
        }
        fs::rename(staging.join(NAME), model_dir(models)).context("Could not save the speech model")
    })();
    let _ = fs::remove_dir_all(&staging);
    result
}

struct Tracked<R, F> {
    source: R,
    hash: Sha256,
    read: u64,
    size: u64,
    percent: u8,
    on_progress: F,
}

impl<R: Read, F: FnMut(u8)> Read for Tracked<R, F> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        let n = self.source.read(buf)?;
        self.hash.update(&buf[..n]);
        self.read += n as u64;
        let percent = (self.read * 100 / self.size.max(1)).min(100) as u8;
        if percent != self.percent {
            self.percent = percent;
            (self.on_progress)(percent);
        }
        Ok(n)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn archive() -> Vec<u8> {
        let mut tar = tar::Builder::new(bzip2::write::BzEncoder::new(vec![], Default::default()));
        let mut header = tar::Header::new_gnu();
        header.set_size(2);
        header.set_mode(0o644);
        tar.append_data(&mut header, format!("{NAME}/tokens.txt"), &b"hi"[..])
            .unwrap();
        tar.into_inner().unwrap().finish().unwrap()
    }

    fn temp(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("talkspool-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        dir
    }

    #[test]
    fn installs_verified_archive() {
        let (dir, data) = (temp("ok"), archive());
        let mut last = 0;
        let sha = format!("{:x}", Sha256::digest(&data));
        unpack(&data[..], data.len() as u64, &sha, &dir, |p| last = p).unwrap();
        assert!(is_installed(&dir));
        assert_eq!(last, 100);
        assert_eq!(fs::read(model_dir(&dir).join("tokens.txt")).unwrap(), b"hi");
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn rejects_wrong_hash_and_truncation() {
        let (dir, data) = (temp("bad"), archive());
        let len = data.len() as u64;
        assert!(unpack(&data[..], len, "00", &dir, |_| ()).is_err());
        let sha = format!("{:x}", Sha256::digest(&data));
        assert!(unpack(&data[..data.len() / 2], len, &sha, &dir, |_| ()).is_err());
        assert!(!is_installed(&dir));
        assert!(!dir.join(".incoming").exists());
        fs::remove_dir_all(dir).unwrap();
    }
}
