//! Downloading large files, with progress and integrity checks.

use anyhow::{bail, Context, Result};
use sha2::{Digest, Sha256};
use std::{
    fs,
    io::{self, Read, Write},
    path::Path,
    sync::Arc,
    time::Duration,
};

/// Starts downloading `url`, skipping the first `from` bytes.
pub fn open(url: &str, from: u64) -> Result<Box<dyn Read + Send + Sync>> {
    let request = ureq::AgentBuilder::new()
        .timeout_connect(Duration::from_secs(20))
        .timeout_read(Duration::from_secs(60))
        .try_proxy_from_env(url.starts_with("https:"))
        .tls_connector(Arc::new(native_tls::TlsConnector::new()?))
        .build()
        .get(url);
    let request = match from {
        0 => request,
        _ => request.set("Range", &format!("bytes={from}-")),
    };
    let response = request.call()?;
    if from > 0 && response.status() != 206 {
        bail!("The server can't resume this download");
    }
    Ok(response.into_reader())
}

/// Downloads to `path`. If an earlier attempt was cut off, carries on from there.
pub fn file(
    url: &str,
    size: u64,
    sha256: &str,
    path: &Path,
    on_progress: impl FnMut(u64),
) -> Result<()> {
    let partial = path.with_extension("partial");
    let mut out = fs::OpenOptions::new()
        .create(true)
        .append(true)
        .read(true)
        .open(&partial)
        .context("Could not save the download")?;
    let have = out.metadata()?.len();
    if have > size {
        drop(out);
        fs::remove_file(&partial)?;
        bail!("The earlier download was damaged. Please try again");
    }

    // Read back what is already there, so that the hash covers the whole file.
    let already = fs::File::open(&partial)?.take(have);
    let rest: Box<dyn Read> = if have < size {
        Box::new(open(url, have).context("Could not download the file")?)
    } else {
        Box::new(io::empty())
    };
    let mut source = Tracked::bytes(already.chain(rest), on_progress);
    io::copy(&mut (&mut source).take(have), &mut io::sink())?;
    io::copy(&mut source, &mut out).context("The download was interrupted")?;
    out.flush()?;
    drop(out);

    if source.read < size {
        bail!("The download was interrupted");
    }
    if source.sha256() != sha256 {
        fs::remove_file(&partial)?;
        bail!("The download failed its integrity check");
    }
    fs::rename(&partial, path).context("Could not save the download")
}

/// Hashes and counts everything read through it.
pub struct Tracked<R, F> {
    source: R,
    hash: Sha256,
    read: u64,
    on_read: F,
}

impl<R: Read> Tracked<R, ()> {
    /// Reports progress in bytes.
    fn bytes<F: FnMut(u64)>(source: R, on_read: F) -> Tracked<R, F> {
        Tracked {
            source,
            hash: Sha256::new(),
            read: 0,
            on_read,
        }
    }

    /// Reports progress as a percentage of `size`, whenever it changes.
    pub fn new(
        source: R,
        size: u64,
        mut on_progress: impl FnMut(u8),
    ) -> Tracked<R, impl FnMut(u64)> {
        let mut shown = 0;
        Self::bytes(source, move |read| {
            let percent = (read * 100 / size.max(1)).min(100) as u8;
            if percent != shown {
                shown = percent;
                on_progress(percent);
            }
        })
    }
}

impl<R, F> Tracked<R, F> {
    pub fn sha256(&mut self) -> String {
        format!("{:x}", self.hash.finalize_reset())
    }
}

impl<R: Read, F: FnMut(u64)> Read for Tracked<R, F> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        let n = self.source.read(buf)?;
        self.hash.update(&buf[..n]);
        self.read += n as u64;
        (self.on_read)(self.read);
        Ok(n)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::TcpListener;

    /// Serves `body` once, honouring a Range header.
    fn serve(body: &'static [u8]) -> String {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}/file", listener.local_addr().unwrap());
        std::thread::spawn(move || {
            let (mut socket, _) = listener.accept().unwrap();
            let mut request = [0; 2048];
            let n = socket.read(&mut request).unwrap();
            let request = String::from_utf8_lossy(&request[..n]).to_lowercase();
            let from: usize = request
                .split("range: bytes=")
                .nth(1)
                .map_or(0, |r| r.split('-').next().unwrap().parse().unwrap());
            let status = if from > 0 { "206 Partial" } else { "200 OK" };
            let rest = &body[from..];
            write!(
                socket,
                "HTTP/1.1 {status}\r\nContent-Length: {}\r\n\r\n",
                rest.len()
            )
            .unwrap();
            socket.write_all(rest).unwrap();
        });
        url
    }

    #[test]
    fn resumes_and_verifies() {
        let dir = std::env::temp_dir().join(format!("talkspool-fetch-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let path = dir.join("model.gguf");
        let body = b"hello world";
        let sha = format!("{:x}", Sha256::digest(body));

        fs::write(path.with_extension("partial"), b"hello").unwrap();
        let mut seen = 0;
        file(&serve(body), 11, &sha, &path, |n| seen = n).unwrap();
        assert_eq!(fs::read(&path).unwrap(), body);
        assert_eq!(seen, 11);

        assert!(file(&serve(body), 11, "00", &path, |_| ()).is_err());
        assert!(!path.with_extension("partial").exists());
        fs::remove_dir_all(dir).unwrap();
    }
}
