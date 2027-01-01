//! HTTP for everything: cached metadata and verified, parallel downloads.

use std::collections::HashSet;
use std::net::{IpAddr, Ipv4Addr};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicI64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime};

use futures_util::{StreamExt, TryStreamExt, stream};
use md5::Md5;
use reqwest::header::{CONTENT_RANGE, ETAG, HeaderMap, HeaderValue, IF_RANGE, RANGE};
use reqwest::redirect::Policy;
use reqwest::{StatusCode, Url};
use serde::Serialize;
use serde::de::DeserializeOwned;
use sha1::{Digest, Sha1};
use sha2::Sha512;
use tokio::io::AsyncWriteExt;

use crate::brand::{CURSEFORGE_API_KEY, USER_AGENT};
use crate::error::{Error, Result};
use crate::event::{Control, Task};
use crate::mojang::RESOURCES_URL;

const PARALLEL_DOWNLOADS: usize = 24;
const ATTEMPTS: u32 = 4;
/// Getting this much further makes up for earlier failures.
const REAL_PROGRESS: u64 = 1 << 20;
const MAX_REDIRECTS: usize = 10;
/// Sounds from versions Mojang no longer serves. Files here are named by their
/// hash and checked against it, so this server can't hand back anything else.
const OLD_RESOURCES_URL: &str = "https://resources.betacraft.uk";

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Expected {
    Nothing,
    /// Only for sources that publish nothing stronger.
    Md5(String),
    Sha1(String),
    Sha512(String),
}

#[derive(Clone, Debug)]
pub struct Fetch {
    pub url: String,
    pub dest: PathBuf,
    pub hash: Expected,
    pub size: Option<u64>,
}

#[derive(Clone)]
enum Hashing {
    Nothing,
    Md5(Md5),
    Sha1(Sha1),
    Sha512(Box<Sha512>),
}

impl Hashing {
    fn new(expected: &Expected) -> Self {
        match expected {
            Expected::Nothing => Hashing::Nothing,
            Expected::Md5(_) => Hashing::Md5(Md5::new()),
            Expected::Sha1(_) => Hashing::Sha1(Sha1::new()),
            Expected::Sha512(_) => Hashing::Sha512(Box::new(Sha512::new())),
        }
    }

    fn update(&mut self, bytes: &[u8]) {
        match self {
            Hashing::Nothing => {}
            Hashing::Md5(h) => h.update(bytes),
            Hashing::Sha1(h) => h.update(bytes),
            Hashing::Sha512(h) => h.update(bytes),
        }
    }

    fn matches(self, expected: &Expected) -> bool {
        match (self, expected) {
            (Hashing::Md5(h), Expected::Md5(want)) => {
                hex::encode(h.finalize()).eq_ignore_ascii_case(want)
            }
            (Hashing::Sha1(h), Expected::Sha1(want)) => {
                hex::encode(h.finalize()).eq_ignore_ascii_case(want)
            }
            (Hashing::Sha512(h), Expected::Sha512(want)) => {
                hex::encode(h.finalize()).eq_ignore_ascii_case(want)
            }
            _ => true,
        }
    }
}

/// Packs can name any server, and a hostile one could send data without end.
const MAX_JSON_BYTES: usize = 256 << 20;
const MAX_FILE_BYTES: u64 = 16 << 30;

#[derive(Clone)]
pub struct Net {
    client: reqwest::Client,
    kept: Option<Kept>,
}

impl Net {
    pub fn new() -> Result<Self> {
        let client = reqwest::Client::builder()
            .user_agent(USER_AGENT)
            .connect_timeout(Duration::from_secs(15))
            .read_timeout(Duration::from_secs(45))
            .pool_max_idle_per_host(PARALLEL_DOWNLOADS)
            .redirect(Policy::custom(|attempt| {
                // A safe address could otherwise hand the download to an unsafe one.
                if attempt.url().scheme() != "https" || is_local(attempt.url()) {
                    attempt.error("refused a redirect to an unsafe address")
                } else if attempt.previous().len() >= MAX_REDIRECTS {
                    attempt.error("too many redirects")
                } else {
                    attempt.follow()
                }
            }))
            .build()?;
        Ok(Net { client, kept: None })
    }

    /// Keeps unfinished downloads in the cache folder, so trying again after a lost
    /// connection carries on from them.
    pub(crate) fn keeping_downloads(mut self, cache: &Path) -> Self {
        self.kept = Some(Kept {
            folder: cache.join(KEPT),
            staging: cache.join("staging"),
            busy: Arc::default(),
        });
        self
    }

    pub fn client(&self) -> &reqwest::Client {
        &self.client
    }

    pub async fn json<T: DeserializeOwned>(&self, url: &str) -> Result<T> {
        let mut response = self.client.get(url).send().await?;
        // Stores turn away a burst of requests, or stumble, for a moment. Failing to
        // connect isn't retried, so starting offline stays quick.
        if matches!(response.status().as_u16(), 429 | 502 | 503 | 504)
            && let Some(wait) = brief_wait(response.headers())
        {
            tokio::time::sleep(wait).await;
            response = self.client.get(url).send().await?;
        }
        check(url, &response)?;
        let mut bytes = Vec::new();
        while let Some(chunk) = response.chunk().await? {
            if bytes.len() + chunk.len() > MAX_JSON_BYTES {
                return Err(too_big(url));
            }
            bytes.extend_from_slice(&chunk);
        }
        Ok(serde_json::from_slice(&bytes)?)
    }

    /// Reads through a file cache. A fresh copy is used without touching the
    /// network, and a stale one still works when the network doesn't, which is
    /// what lets the launcher open instantly and work offline.
    pub async fn cached_json<T>(&self, url: &str, cache: &Path, max_age: Duration) -> Result<T>
    where
        T: DeserializeOwned + Serialize,
    {
        let fresh = tokio::fs::metadata(cache)
            .await
            .and_then(|m| m.modified())
            .ok()
            .and_then(|at| SystemTime::now().duration_since(at).ok())
            .is_some_and(|age| age < max_age);
        if fresh && let Some(value) = read_json(cache).await {
            return Ok(value);
        }
        match self.json::<T>(url).await {
            Ok(value) => {
                write_atomic(cache, &serde_json::to_vec(&value)?).await?;
                Ok(value)
            }
            Err(error) => read_json(cache).await.ok_or(error),
        }
    }

    pub async fn fetch(&self, item: &Fetch) -> Result<()> {
        self.fetch_with(item, &Control::default(), &|_| {}).await
    }

    /// Fetches a batch at once. The player can pause or cancel it through its task,
    /// which shows how many bytes are in.
    pub async fn fetch_all(&self, items: Vec<Fetch>, task: &Task, detail: &str) -> Result<()> {
        let mut seen = HashSet::new();
        let items: Vec<Fetch> = items
            .into_iter()
            .filter(|i| seen.insert(i.dest.clone()))
            .collect();
        let total: u64 = items.iter().filter_map(|i| i.size).sum();
        let done = AtomicI64::new(0);
        let count = |n: i64| {
            let now = done.fetch_add(n, Ordering::Relaxed) + n;
            task.downloading((now.max(0) as u64).min(total), total, detail);
        };
        let count = &count;
        let fetched = stream::iter(0..items.len())
            .map(|at| self.fetch_with(&items[at], task.control(), count))
            .buffer_unordered(PARALLEL_DOWNLOADS)
            .try_collect::<()>()
            .await;
        // After a lost connection everything that did arrive is kept for next time.
        // Once it's all here, or the player gave up on it, there's no next time.
        if matches!(fetched, Ok(()) | Err(Error::Cancelled))
            && let Some(kept) = &self.kept
        {
            kept.forget(&items, fetched.is_err()).await;
        }
        fetched
    }

    async fn fetch_with(&self, item: &Fetch, control: &Control, count: Count<'_>) -> Result<()> {
        control.ready().await?;
        if already_there(item).await {
            count(item.size.unwrap_or(0) as i64);
            return Ok(());
        }
        if let Some(parent) = item.dest.parent() {
            tokio::fs::create_dir_all(parent).await?;
        }
        if let Some(kept) = &self.kept
            && let Some(size) = kept.bring_back(item).await
        {
            count(size as i64);
            return Ok(());
        }
        let mut part = Part::open(item, self.kept.as_ref()).await?;
        count(part.length as i64);
        self.fill(item, control, &mut part, count).await?;
        part.finish(&item.dest).await?;
        if let Some(kept) = &self.kept {
            kept.keep(item).await;
        }
        Ok(())
    }

    /// Downloads into `part` until it's whole, picking up from where it stopped
    /// after a pause or a lost connection.
    async fn fill(
        &self,
        item: &Fetch,
        control: &Control,
        part: &mut Part,
        count: Count<'_>,
    ) -> Result<()> {
        let mut url = item.url.clone();
        let (mut attempt, mut furthest) = (0, part.length);
        // It was closed between the last byte and moving it into place.
        if part.length > 0 && item.hash != Expected::Nothing && part.matches(&item.hash) {
            return Ok(());
        }
        loop {
            control.ready().await?;
            let error = match self.stream_to(&url, control, part, count).await {
                Ok(false) => continue,
                Ok(true) if part.matches(&item.hash) => return Ok(()),
                Ok(true) => {
                    part.restart(count).await?;
                    Error::HashMismatch { url: url.clone() }
                }
                Err(Error::Status { status: 404, .. }) if older_copy(&url).is_some() => {
                    url = older_copy(&url).unwrap_or_default();
                    part.restart(count).await?;
                    continue;
                }
                // It has nothing past what's here, so what's here can't be right.
                Err(Error::Status { status: 416, .. }) if part.length > 0 => {
                    part.restart(count).await?;
                    Error::HashMismatch { url: url.clone() }
                }
                Err(error) => error,
            };
            // A bad connection that still gets somewhere can take as long as it needs.
            if part.length > furthest + REAL_PROGRESS {
                (furthest, attempt) = (part.length, 0);
            }
            attempt += 1;
            if attempt >= ATTEMPTS || !worth_retrying(&error) {
                return Err(error);
            }
            tracing::warn!(%url, %error, attempt, "download failed, retrying");
            tokio::time::sleep(Duration::from_millis(250 << attempt)).await;
        }
    }

    /// Whether the end was reached. It wasn't if the player paused or cancelled.
    async fn stream_to(
        &self,
        url: &str,
        control: &Control,
        part: &mut Part,
        count: Count<'_>,
    ) -> Result<bool> {
        let mut request = self.client.get(url);
        if let Some(key) = curseforge_key_for(url, CURSEFORGE_API_KEY) {
            request = request.header("x-api-key", key);
        }
        if part.length > 0 && !part.can_resume() {
            part.restart(count).await?;
        }
        if part.length > 0 {
            request = request.header(RANGE, format!("bytes={}-", part.length));
            if let Some(tag) = &part.tag {
                request = request.header(IF_RANGE, tag);
            }
        }
        let response = tokio::select! {
            response = request.send() => response?,
            () = control.halted() => return Ok(false),
        };
        check(url, &response)?;
        let start = response
            .headers()
            .get(CONTENT_RANGE)
            .and_then(|range| {
                range
                    .to_str()
                    .ok()?
                    .strip_prefix("bytes ")?
                    .split('-')
                    .next()
            })
            .and_then(|start| start.trim().parse::<u64>().ok());
        let goes_on =
            response.status() == StatusCode::PARTIAL_CONTENT && start == Some(part.length);
        if part.length > 0 && !goes_on {
            part.restart(count).await?;
            if response.status() == StatusCode::PARTIAL_CONTENT {
                return Err(Error::HashMismatch { url: url.into() });
            }
        }
        part.tag = strong_tag(response.headers());
        let mut body = response.bytes_stream();
        loop {
            let chunk = tokio::select! {
                chunk = body.try_next() => chunk?,
                () = control.halted() => {
                    part.file()?.flush().await?;
                    return Ok(false);
                }
            };
            let Some(chunk) = chunk else { break };
            if part.length + chunk.len() as u64 > MAX_FILE_BYTES {
                return Err(too_big(url));
            }
            part.file()?.write_all(&chunk).await?;
            part.hashing.update(&chunk);
            part.length += chunk.len() as u64;
            count(chunk.len() as i64);
        }
        part.file()?.flush().await?;
        Ok(true)
    }
}

/// Told how many bytes came in, or below zero when some have to be fetched again.
type Count<'a> = &'a (dyn Fn(i64) + Sync);

/// What marks one exact copy of a file on a server, so the rest of a file without a
/// checksum can't come from a newer one.
fn strong_tag(headers: &HeaderMap) -> Option<HeaderValue> {
    let tag = headers.get(ETAG)?;
    (!tag.as_bytes().starts_with(b"W/")).then(|| tag.clone())
}

/// The folder inside the cache for downloads that aren't finished with.
pub(crate) const KEPT: &str = "downloads";

/// Downloads that can go on later, even after the launcher was closed. They're named
/// by their checksum, so the same file is recognised whoever asks for it.
#[derive(Clone)]
struct Kept {
    folder: PathBuf,
    /// Where installs gather their files. Those are thrown away with an install that
    /// fails, so finished ones are kept here as well until the whole batch is in.
    staging: PathBuf,
    busy: Arc<Mutex<HashSet<PathBuf>>>,
}

impl Kept {
    fn path(&self, item: &Fetch) -> Option<PathBuf> {
        let (Expected::Sha1(hash) | Expected::Sha512(hash)) = &item.hash else {
            return None;
        };
        let hash = hash.to_ascii_lowercase();
        let real = matches!(hash.len(), 40 | 128) && hash.bytes().all(|b| b.is_ascii_hexdigit());
        // A whole SHA-512 makes a path too long for Windows in a deep folder.
        real.then(|| self.folder.join(&hash[..40]))
    }

    fn is_staged(&self, item: &Fetch) -> bool {
        item.dest.starts_with(&self.staging)
    }

    /// Puts a file kept from an earlier try in place and returns its size.
    async fn bring_back(&self, item: &Fetch) -> Option<u64> {
        let kept = self.path(item).filter(|_| self.is_staged(item))?;
        let size = tokio::fs::metadata(&kept).await.ok()?.len();
        let right = matching(&kept, &item.hash).await;
        if !right || link(&kept, &item.dest).await.is_err() {
            return None;
        }
        Some(size)
    }

    async fn keep(&self, item: &Fetch) {
        if let Some(kept) = self.path(item).filter(|_| self.is_staged(item)) {
            let _ = link(&item.dest, &kept).await;
        }
    }

    async fn forget(&self, items: &[Fetch], unfinished: bool) {
        for item in items {
            let Some(kept) = self.path(item) else {
                continue;
            };
            if self.is_staged(item) {
                let _ = tokio::fs::remove_file(&kept).await;
            }
            if unfinished {
                let _ = tokio::fs::remove_file(kept.with_extension("part")).await;
            }
        }
    }
}

async fn link(from: &Path, to: &Path) -> std::io::Result<()> {
    let _ = tokio::fs::remove_file(to).await;
    if tokio::fs::hard_link(from, to).await.is_err() {
        tokio::fs::copy(from, to).await?;
    }
    Ok(())
}

/// Whether a file on disk has the hash it should.
pub(crate) async fn matching(path: &Path, expected: &Expected) -> bool {
    let (path, expected) = (path.to_path_buf(), expected.clone());
    tokio::task::spawn_blocking(move || {
        hash_whole(&path, &expected).map(|(hashing, _)| hashing.matches(&expected))
    })
    .await
    .is_ok_and(|read| read.unwrap_or(false))
}

/// Hashes everything in a file and says how long it was.
fn hash_whole(path: &Path, expected: &Expected) -> std::io::Result<(Hashing, u64)> {
    use std::io::Read;
    let mut file = std::fs::File::open(path)?;
    let mut hashing = Hashing::new(expected);
    let (mut buffer, mut length) = (vec![0; 256 << 10], 0);
    loop {
        match file.read(&mut buffer)? {
            0 => return Ok((hashing, length)),
            read => {
                hashing.update(&buffer[..read]);
                length += read as u64;
            }
        }
    }
}

/// Holds the name of a kept download, so two installs can't write to it at once.
struct Busy(Arc<Mutex<HashSet<PathBuf>>>, PathBuf);

impl Drop for Busy {
    fn drop(&mut self) {
        self.0
            .lock()
            .expect("download list poisoned")
            .remove(&self.1);
    }
}

/// A file that's still coming in.
struct Part {
    path: PathBuf,
    /// Taken once it's whole.
    file: Option<tokio::fs::File>,
    hashing: Hashing,
    expected: Expected,
    length: u64,
    tag: Option<HeaderValue>,
    /// Set for one that stays behind for the next try if this one fails.
    kept: Option<Busy>,
}

impl Part {
    async fn open(item: &Fetch, kept: Option<&Kept>) -> Result<Part> {
        let shared = kept.and_then(|kept| {
            let path = kept.path(item)?.with_extension("part");
            let mut busy = kept.busy.lock().expect("download list poisoned");
            busy.insert(path.clone())
                .then(|| Busy(kept.busy.clone(), path))
        });
        // Two installs can want the same file at once. The second gets its own.
        let path = shared
            .as_ref()
            .map_or_else(|| temp_beside(&item.dest), |busy| busy.1.clone());
        let mut found = None;
        if shared.is_some() {
            if let Some(folder) = path.parent() {
                tokio::fs::create_dir_all(folder).await?;
            }
            // Most files are new, so this only costs a look.
            if tokio::fs::try_exists(&path).await.unwrap_or(false) {
                let (reading, expected) = (path.clone(), item.hash.clone());
                found = tokio::task::spawn_blocking(move || hash_whole(&reading, &expected).ok())
                    .await
                    .unwrap_or_default();
            }
        }
        let (hashing, length) = found.unwrap_or_else(|| (Hashing::new(&item.hash), 0));
        let file = if length > 0 {
            let mut options = tokio::fs::OpenOptions::new();
            options.append(true).open(&path).await?
        } else {
            tokio::fs::File::create(&path).await?
        };
        Ok(Part {
            path,
            file: Some(file),
            hashing,
            expected: item.hash.clone(),
            length,
            tag: None,
            kept: shared,
        })
    }

    fn file(&mut self) -> Result<&mut tokio::fs::File> {
        self.file
            .as_mut()
            .ok_or_else(|| Error::Other("the download was already finished".into()))
    }

    /// Without a checksum, only the server's own tag can tell that both halves are
    /// from the same file.
    fn can_resume(&self) -> bool {
        self.expected != Expected::Nothing || self.tag.is_some()
    }

    async fn restart(&mut self, count: Count<'_>) -> Result<()> {
        self.file = Some(tokio::fs::File::create(&self.path).await?);
        self.hashing = Hashing::new(&self.expected);
        self.tag = None;
        count(-(self.length as i64));
        self.length = 0;
        Ok(())
    }

    fn matches(&self, expected: &Expected) -> bool {
        self.hashing.clone().matches(expected)
    }

    async fn finish(mut self, dest: &Path) -> Result<()> {
        // Closed first, because Windows is particular about files that are open.
        if let Some(file) = self.file.take() {
            drop(file.into_std().await);
        }
        Ok(tokio::fs::rename(&self.path, dest).await?)
    }
}

impl Drop for Part {
    fn drop(&mut self) {
        // After `finish` it isn't there any more.
        if self.kept.is_none() || self.length == 0 {
            self.file = None;
            let _ = std::fs::remove_file(&self.path);
        }
    }
}

/// Where else to find an asset Mojang doesn't have. Asking Mojang first keeps most of
/// the traffic off a community server.
fn older_copy(url: &str) -> Option<String> {
    let path = url.strip_prefix(RESOURCES_URL)?;
    Some(format!("{OLD_RESOURCES_URL}{path}"))
}

/// CurseForge's CDN has wanted the app's key on every file download since
/// 16 July 2026 and answers 401 without it. Only its own hosts get the key.
fn curseforge_key_for(url: &str, key: Option<&'static str>) -> Option<&'static str> {
    let key = key?;
    let url = Url::parse(url).ok()?;
    let host = url.host_str()?.to_ascii_lowercase();
    let theirs = host == "forgecdn.net" || host.ends_with(".forgecdn.net");
    (url.scheme() == "https" && theirs).then_some(key)
}

/// Whether an address points at this computer or its home network. A stranger's
/// pack has no business reaching a router or a printer through the launcher.
pub fn is_local(url: &Url) -> bool {
    let Some(host) = url.host_str() else {
        return true;
    };
    match host.trim_matches(['[', ']']).parse() {
        Ok(IpAddr::V4(address)) => is_local_v4(address),
        Ok(IpAddr::V6(address)) => {
            let first = address.segments()[0];
            address.is_loopback()
                || address.is_unspecified()
                || first & 0xfe00 == 0xfc00
                || first & 0xffc0 == 0xfe80
                || address.to_ipv4_mapped().is_some_and(is_local_v4)
        }
        Err(_) => {
            let name = host.trim_end_matches('.').to_ascii_lowercase();
            name == "localhost" || name.ends_with(".localhost") || name.ends_with(".local")
        }
    }
}

fn is_local_v4(address: Ipv4Addr) -> bool {
    address.is_loopback()
        || address.is_private()
        || address.is_link_local()
        || address.is_unspecified()
        || address.is_broadcast()
}

fn too_big(url: &str) -> Error {
    Error::Other(format!("{url} sent far more than it should have"))
}

/// How long a busy server wants to be left alone, if that's short enough to wait.
fn brief_wait(headers: &reqwest::header::HeaderMap) -> Option<Duration> {
    const USUAL: Duration = Duration::from_secs(1);
    const LONGEST: u64 = 5;
    match headers.get(reqwest::header::RETRY_AFTER) {
        None => Some(USUAL),
        Some(after) => after
            .to_str()
            .ok()?
            .trim()
            .parse()
            .ok()
            .filter(|seconds| *seconds <= LONGEST)
            .map(Duration::from_secs),
    }
}

fn check(url: &str, response: &reqwest::Response) -> Result<()> {
    if response.status().is_success() {
        Ok(())
    } else {
        Err(Error::Status {
            url: url.to_string(),
            status: response.status().as_u16(),
        })
    }
}

fn worth_retrying(error: &Error) -> bool {
    match error {
        Error::Http(_) | Error::HashMismatch { .. } => true,
        Error::Status { status, .. } => *status >= 500 || *status == 429,
        _ => false,
    }
}

/// A size match is enough on the fast path: re-hashing thousands of game
/// assets on every launch would cost seconds for no real protection.
async fn already_there(item: &Fetch) -> bool {
    match tokio::fs::metadata(&item.dest).await {
        Ok(meta) if meta.is_file() => item.size.is_none_or(|size| size == meta.len()),
        _ => false,
    }
}

use crate::atomic::temp_beside;

async fn read_json<T: DeserializeOwned>(path: &Path) -> Option<T> {
    let bytes = tokio::fs::read(path).await.ok()?;
    serde_json::from_slice(&bytes).ok()
}

pub async fn write_atomic(path: &Path, bytes: &[u8]) -> Result<()> {
    let (path, bytes) = (path.to_path_buf(), bytes.to_vec());
    tokio::task::spawn_blocking(move || crate::atomic::write(&path, &bytes))
        .await
        .map_err(|error| Error::Other(error.to_string()))??;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A server for one file that understands ranges, and hangs up or stalls when told to.
    struct Host {
        url: String,
        asked: Arc<Mutex<Vec<Option<String>>>>,
    }

    /// `limits` says how much each answer sends before the line goes dead. After those,
    /// everything arrives.
    async fn host(body: Vec<u8>, limits: Vec<usize>, stall: bool) -> Host {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}/file", listener.local_addr().unwrap());
        let asked: Arc<Mutex<Vec<Option<String>>>> = Arc::default();
        let seen = asked.clone();
        tokio::spawn(async move {
            let mut limits = limits.into_iter();
            loop {
                let (mut socket, _) = listener.accept().await.unwrap();
                let (body, limit) = (body.clone(), limits.next());
                let seen = seen.clone();
                tokio::spawn(async move {
                    let mut request = vec![0; 4096];
                    let read = socket.read(&mut request).await.unwrap_or(0);
                    let text = String::from_utf8_lossy(&request[..read]).to_lowercase();
                    let range = text
                        .lines()
                        .find_map(|line| line.strip_prefix("range: bytes="))
                        .map(String::from);
                    seen.lock().unwrap().push(range.clone());
                    let from: usize = range
                        .and_then(|range| range.trim_end_matches('-').parse().ok())
                        .unwrap_or(0);
                    let rest = &body[from..];
                    let head = if from > 0 {
                        format!(
                            "206 Partial Content\r\nContent-Range: bytes {from}-{}/{}",
                            body.len() - 1,
                            body.len()
                        )
                    } else {
                        "200 OK".to_string()
                    };
                    let head = format!(
                        "HTTP/1.1 {head}\r\nConnection: close\r\nContent-Length: {}\r\n\r\n",
                        rest.len()
                    );
                    let _ = socket.write_all(head.as_bytes()).await;
                    let sent = &rest[..limit.unwrap_or(rest.len()).min(rest.len())];
                    let _ = socket.write_all(sent).await;
                    let _ = socket.flush().await;
                    if limit.is_some() && stall {
                        tokio::time::sleep(Duration::from_secs(30)).await;
                    }
                });
            }
        });
        Host { url, asked }
    }

    fn sample(size: usize) -> (Vec<u8>, Expected) {
        let body: Vec<u8> = (0..size).map(|n| (n * 7 % 251) as u8).collect();
        let hash = Expected::Sha1(hex::encode(Sha1::digest(&body)));
        (body, hash)
    }

    fn files_in(folder: &Path) -> usize {
        std::fs::read_dir(folder).map_or(0, |files| files.count())
    }

    #[tokio::test]
    async fn a_lost_connection_carries_on_where_it_stopped() {
        let dir = tempfile::tempdir().unwrap();
        let (body, hash) = sample(300_000);
        let server = host(body.clone(), vec![100_000], false).await;
        let item = Fetch {
            url: server.url,
            dest: dir.path().join("mod.jar"),
            hash,
            size: Some(300_000),
        };
        let net = Net::new().unwrap().keeping_downloads(dir.path());
        net.fetch(&item).await.unwrap();
        assert_eq!(std::fs::read(&item.dest).unwrap(), body);
        let asked = server.asked.lock().unwrap().clone();
        assert_eq!(asked[0], None);
        let from = asked[1].as_deref().unwrap().trim_end_matches('-');
        assert!(from.parse::<usize>().unwrap() > 0, "{asked:?}");
        assert_eq!(files_in(&dir.path().join(KEPT)), 0);
    }

    #[tokio::test]
    async fn without_a_checksum_or_a_tag_it_starts_over() {
        let dir = tempfile::tempdir().unwrap();
        let (body, _) = sample(200_000);
        let server = host(body.clone(), vec![50_000], false).await;
        let item = Fetch {
            url: server.url,
            dest: dir.path().join("mod.jar"),
            hash: Expected::Nothing,
            size: None,
        };
        let net = Net::new().unwrap().keeping_downloads(dir.path());
        net.fetch(&item).await.unwrap();
        assert_eq!(std::fs::read(&item.dest).unwrap(), body);
        assert_eq!(*server.asked.lock().unwrap(), [None, None]);
        assert_eq!(files_in(dir.path()), 1, "nothing half-finished is left");
    }

    #[tokio::test]
    async fn a_paused_download_waits_and_then_finishes() {
        let dir = tempfile::tempdir().unwrap();
        let (body, hash) = sample(300_000);
        let server = host(body.clone(), vec![100_000], true).await;
        let item = Fetch {
            url: server.url,
            dest: dir.path().join("mod.jar"),
            hash,
            size: Some(300_000),
        };
        let (seen, mut progress) = tokio::sync::mpsc::unbounded_channel();
        let emit: crate::event::Emitter = Arc::new(move |event| {
            if let crate::event::Event::TaskProgress { id, done, .. } = event {
                let _ = seen.send((id, done));
            }
        });
        let net = Net::new().unwrap().keeping_downloads(dir.path());
        let task = Task::start(&emit, "Installing");
        let player = async {
            let (id, _) = progress.recv().await.unwrap();
            // Long enough for what the server sends before it stalls to be in.
            tokio::time::sleep(Duration::from_millis(100)).await;
            assert!(crate::event::pause_task(&id, true));
            tokio::time::sleep(Duration::from_millis(100)).await;
            assert_eq!(server.asked.lock().unwrap().len(), 1, "it's waiting");
            assert!(crate::event::pause_task(&id, false));
        };
        let (fetched, ()) = tokio::join!(
            net.fetch_all(vec![item.clone()], &task, "Downloading"),
            player
        );
        fetched.unwrap();
        assert_eq!(std::fs::read(&item.dest).unwrap(), body);
        let asked = server.asked.lock().unwrap().clone();
        assert!(asked.len() == 2 && asked[1].is_some(), "{asked:?}");
    }

    #[tokio::test]
    async fn cancelling_leaves_nothing_behind() {
        let dir = tempfile::tempdir().unwrap();
        let (body, hash) = sample(300_000);
        let server = host(body, vec![100_000], true).await;
        let item = Fetch {
            url: server.url,
            dest: dir.path().join("staging").join("one").join("mod.jar"),
            hash,
            size: Some(300_000),
        };
        let net = Net::new().unwrap().keeping_downloads(dir.path());
        let task = Task::start(&crate::event::silent(), "Cancelled install");
        let player = async {
            tokio::time::sleep(Duration::from_millis(200)).await;
            let view = crate::event::tasks()
                .into_iter()
                .find(|view| view.title == "Cancelled install");
            assert!(crate::event::cancel_task(&view.unwrap().id));
        };
        let (fetched, ()) = tokio::join!(
            net.fetch_all(vec![item.clone()], &task, "Downloading"),
            player
        );
        assert!(matches!(fetched, Err(Error::Cancelled)));
        assert!(!item.dest.exists());
        assert_eq!(files_in(&dir.path().join(KEPT)), 0);
    }

    #[tokio::test]
    async fn an_install_that_fails_does_not_fetch_its_finished_files_again() {
        let dir = tempfile::tempdir().unwrap();
        let net = Net::new().unwrap().keeping_downloads(dir.path());
        let task = Task::start(&crate::event::silent(), "Installing");
        let (body, hash) = sample(50_000);
        let server = host(body.clone(), Vec::new(), false).await;
        let whole = |folder: &str| Fetch {
            url: server.url.clone(),
            dest: dir.path().join("staging").join(folder).join("a.jar"),
            hash: hash.clone(),
            size: Some(50_000),
        };
        net.fetch_with(&whole("first"), task.control(), &|_| {})
            .await
            .unwrap();
        std::fs::remove_dir_all(dir.path().join("staging")).unwrap();

        net.fetch_all(vec![whole("second")], &task, "Downloading")
            .await
            .unwrap();
        assert_eq!(std::fs::read(whole("second").dest).unwrap(), body);
        assert_eq!(server.asked.lock().unwrap().len(), 1);
        assert_eq!(
            files_in(&dir.path().join(KEPT)),
            0,
            "it isn't kept once it's in"
        );
    }

    #[test]
    fn an_md5_is_really_compared() {
        let hashed = |text: &str| {
            let mut hashing = Hashing::new(&Expected::Md5(String::new()));
            hashing.update(text.as_bytes());
            hashing
        };
        let hello = Expected::Md5("5d41402abc4b2a76b9719d911017c592".to_string());
        assert!(hashed("hello").matches(&hello));
        assert!(!hashed("hullo").matches(&hello));
    }

    #[test]
    fn only_curseforge_downloads_carry_the_key() {
        let key = Some("secret");
        let sent = |url: &str| curseforge_key_for(url, key).is_some();
        assert!(sent("https://edge.forgecdn.net/files/4712/866/jei.jar"));
        assert!(sent(
            "https://mediafilez.forgecdn.net/files/4712/866/jei.jar"
        ));
        assert!(sent("https://EDGE.ForgeCDN.net/files/1/2/a.jar"));
        assert!(!sent("http://edge.forgecdn.net/files/1/2/a.jar"));
        assert!(!sent("https://cdn.modrinth.com/data/abc/a.jar"));
        assert!(!sent("https://forgecdn.net.example.com/a.jar"));
        assert!(!sent("https://evilforgecdn.net/a.jar"));
        assert_eq!(
            curseforge_key_for("https://edge.forgecdn.net/a", None),
            None
        );
    }

    #[tokio::test]
    async fn a_busy_store_is_asked_once_more() {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}/", listener.local_addr().unwrap());
        tokio::spawn(async move {
            for answer in [
                "429 Too Many Requests\r\nRetry-After: 0\r\nContent-Length: 0\r\n\r\n",
                "200 OK\r\nContent-Length: 2\r\n\r\n42",
                "429 Too Many Requests\r\nRetry-After: 600\r\nContent-Length: 0\r\n\r\n",
            ] {
                let (mut socket, _) = listener.accept().await.unwrap();
                let _ = socket.read(&mut [0; 1024]).await;
                let reply = format!(
                    "HTTP/1.1 {}",
                    answer.replacen("\r\n", "\r\nConnection: close\r\n", 1)
                );
                socket.write_all(reply.as_bytes()).await.unwrap();
            }
        });
        let net = Net::new().unwrap();
        assert_eq!(net.json::<u32>(&url).await.unwrap(), 42);
        let refused = net.json::<u32>(&url).await;
        assert!(
            matches!(refused, Err(Error::Status { status: 429, .. })),
            "ten minutes is too long to wait"
        );
    }

    #[test]
    fn local_addresses_are_recognised() {
        let local = |url: &str| is_local(&Url::parse(url).unwrap());
        assert!(local("https://localhost/a") && local("https://127.0.0.1/a"));
        assert!(local("https://192.168.0.2/a") && local("https://[::1]/a"));
        assert!(!local("https://example.com/a") && !local("https://8.8.8.8/a"));
    }
}
