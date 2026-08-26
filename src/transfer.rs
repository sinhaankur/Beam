//! Beam's transfer core — send a file straight from one machine to another over a
//! plain TCP socket. No server in the middle: the sender listens, the receiver
//! connects, the bytes flow directly between them.
//!
//! Wire protocol (deliberately tiny and inspectable):
//!   sender → receiver, once:  BEAM1\n
//!   sender → receiver:        <name_len: u16><name utf8><size: u64><sha256: 32 bytes>
//!   sender → receiver:        the file bytes, streamed in 64 KiB chunks
//!   receiver → sender:        OK\n   (after verifying the hash) or  ERR\n
//!
//! LAN vs. internet: on a local network the receiver connects to the sender's LAN
//! IP directly. Over the internet the sender needs a reachable ip:port (port-forward
//! or a relay) — that's the next milestone; the protocol here doesn't change, only
//! how the two find each other. Everything is on-device; nothing is uploaded anywhere.

use std::fs::File;
use std::io::{BufReader, BufWriter, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::Path;

use sha2::{Digest, Sha256};

const MAGIC: &[u8] = b"BEAM1\n";
const CHUNK: usize = 64 * 1024;

/// Progress callback: (bytes_done, bytes_total).
pub type OnProgress<'a> = dyn Fn(u64, u64) + Send + Sync + 'a;

#[derive(Debug)]
pub enum TransferError {
    Io(std::io::Error),
    BadHandshake,
    HashMismatch,
    Rejected,
}
impl std::fmt::Display for TransferError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            TransferError::Io(e) => write!(f, "network/file error: {e}"),
            TransferError::BadHandshake => write!(f, "the other side didn't speak Beam"),
            TransferError::HashMismatch => write!(f, "the file arrived corrupted (hash mismatch)"),
            TransferError::Rejected => write!(f, "the receiver rejected the file"),
        }
    }
}
impl From<std::io::Error> for TransferError {
    fn from(e: std::io::Error) -> Self { TransferError::Io(e) }
}

/// Hash a file with SHA-256 — the integrity guarantee that what arrived is byte-exact.
pub fn hash_file(path: &Path) -> std::io::Result<[u8; 32]> {
    let mut f = BufReader::new(File::open(path)?);
    let mut hasher = Sha256::new();
    let mut buf = vec![0u8; CHUNK];
    loop {
        let n = f.read(&mut buf)?;
        if n == 0 { break; }
        hasher.update(&buf[..n]);
    }
    Ok(hasher.finalize().into())
}

/// SENDER: bind a listener, wait for one receiver, and stream the file to them.
/// Returns the local address it's listening on (so the UI can show the ip:port).
/// (Used by the tests; the app binds its own listener so it can read the port first.)
#[allow(dead_code)]
pub fn listen(bind_addr: &str) -> std::io::Result<TcpListener> {
    TcpListener::bind(bind_addr)
}

/// Serve the chosen file to the next peer that connects. Blocks until done.
pub fn send_file(
    listener: &TcpListener,
    path: &Path,
    on_progress: &OnProgress,
) -> Result<(), TransferError> {
    let (stream, _peer) = listener.accept()?;
    let mut w = BufWriter::new(stream);

    let name = path.file_name().and_then(|n| n.to_str()).unwrap_or("file").to_string();
    let size = std::fs::metadata(path)?.len();
    let hash = hash_file(path)?;

    // handshake + header
    w.write_all(MAGIC)?;
    let nb = name.as_bytes();
    w.write_all(&(nb.len() as u16).to_be_bytes())?;
    w.write_all(nb)?;
    w.write_all(&size.to_be_bytes())?;
    w.write_all(&hash)?;

    // the file, in chunks, reporting progress
    let mut f = BufReader::new(File::open(path)?);
    let mut buf = vec![0u8; CHUNK];
    let mut done: u64 = 0;
    loop {
        let n = f.read(&mut buf)?;
        if n == 0 { break; }
        w.write_all(&buf[..n])?;
        done += n as u64;
        on_progress(done, size);
    }
    w.flush()?;

    // wait for the receiver's verdict
    let mut reply = [0u8; 3];
    let inner = w.into_inner().map_err(|e| TransferError::Io(e.into_error()))?;
    let mut r = BufReader::new(inner);
    r.read_exact(&mut reply)?;
    match &reply {
        b"OK\n" => Ok(()),
        _ => Err(TransferError::Rejected),
    }
}

/// Metadata the receiver learns before the bytes arrive — so the UI can confirm.
#[derive(Debug, Clone)]
pub struct Incoming {
    pub name: String,
    pub size: u64,
}

/// RECEIVER: connect to the sender, read the file, verify it, write it to `out_dir`.
/// Returns the final path written.
pub fn receive_file(
    addr: &str,
    out_dir: &Path,
    on_meta: &(dyn Fn(&Incoming) + Send + Sync),
    on_progress: &OnProgress,
) -> Result<std::path::PathBuf, TransferError> {
    let stream = TcpStream::connect(addr)?;
    let mut r = BufReader::new(stream);

    // handshake
    let mut magic = [0u8; 6];
    r.read_exact(&mut magic)?;
    if magic != MAGIC { return Err(TransferError::BadHandshake); }

    // header
    let mut len2 = [0u8; 2];
    r.read_exact(&mut len2)?;
    let nlen = u16::from_be_bytes(len2) as usize;
    let mut nbuf = vec![0u8; nlen];
    r.read_exact(&mut nbuf)?;
    let name = String::from_utf8_lossy(&nbuf).to_string();
    let mut size8 = [0u8; 8];
    r.read_exact(&mut size8)?;
    let size = u64::from_be_bytes(size8);
    let mut want_hash = [0u8; 32];
    r.read_exact(&mut want_hash)?;

    let incoming = Incoming { name: sanitize(&name), size };
    on_meta(&incoming);

    // stream to a temp file, hashing as we go
    std::fs::create_dir_all(out_dir)?;
    let out_path = unique_path(out_dir, &incoming.name);
    let mut out = BufWriter::new(File::create(&out_path)?);
    let mut hasher = Sha256::new();
    let mut buf = vec![0u8; CHUNK];
    let mut done: u64 = 0;
    while done < size {
        let want = std::cmp::min(CHUNK as u64, size - done) as usize;
        let n = r.read(&mut buf[..want])?;
        if n == 0 { break; }
        out.write_all(&buf[..n])?;
        hasher.update(&buf[..n]);
        done += n as u64;
        on_progress(done, size);
    }
    out.flush()?;

    let got: [u8; 32] = hasher.finalize().into();
    let mut w = r.into_inner();
    if got == want_hash {
        w.write_all(b"OK\n")?;
        Ok(out_path)
    } else {
        let _ = std::fs::remove_file(&out_path);
        w.write_all(b"ER\n")?;
        Err(TransferError::HashMismatch)
    }
}

/// Never let a sender's filename escape the chosen folder.
fn sanitize(name: &str) -> String {
    let base = Path::new(name).file_name().and_then(|n| n.to_str()).unwrap_or("file");
    base.replace(['/', '\\'], "_")
}

/// If a file of the same name exists, append " (1)", " (2)", … so nothing is clobbered.
fn unique_path(dir: &Path, name: &str) -> std::path::PathBuf {
    let p = dir.join(name);
    if !p.exists() { return p; }
    let stem = Path::new(name).file_stem().and_then(|s| s.to_str()).unwrap_or("file");
    let ext = Path::new(name).extension().and_then(|s| s.to_str());
    for i in 1.. {
        let candidate = match ext {
            Some(e) => dir.join(format!("{stem} ({i}).{e}")),
            None => dir.join(format!("{stem} ({i})")),
        };
        if !candidate.exists() { return candidate; }
    }
    unreachable!()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::thread;

    #[test]
    fn round_trip_transfers_bytes_exactly() {
        // write a source file
        let tmp = std::env::temp_dir().join(format!("beam-test-{}", std::process::id()));
        std::fs::create_dir_all(&tmp).unwrap();
        let src = tmp.join("hello.txt");
        let payload = b"the quick brown fox jumps over the lazy dog, 12345".repeat(5000);
        std::fs::write(&src, &payload).unwrap();

        let listener = listen("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap().to_string();

        let src2 = src.clone();
        let sender = thread::spawn(move || {
            send_file(&listener, &src2, &|_d, _t| {}).unwrap();
        });

        let out_dir = tmp.join("recv");
        let got = receive_file(&addr, &out_dir, &|_m| {}, &|_d, _t| {}).unwrap();
        sender.join().unwrap();

        let received = std::fs::read(&got).unwrap();
        assert_eq!(received, payload, "received bytes must equal sent bytes");
    }

    #[test]
    fn sanitize_strips_paths() {
        assert_eq!(sanitize("../../etc/passwd"), "passwd");
        assert_eq!(sanitize("a/b/c.txt"), "c.txt");
    }
}
