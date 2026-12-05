#[cfg(all(windows, feature = "windows-compatible-protection"))]
use crate::compatible_engine::{Mode, Session};
#[cfg(not(all(windows, feature = "windows-compatible-protection")))]
use crate::process;
use crate::{
    engine::{base_args_with, Engine},
    model::*,
};
use sha2::{Digest, Sha256};
use std::{
    collections::BTreeMap,
    fs,
    io::{self, Read},
    net::{IpAddr, SocketAddr, ToSocketAddrs},
    path::PathBuf,
    sync::{
        atomic::{AtomicBool, AtomicUsize, Ordering},
        Arc,
    },
    time::{Duration, Instant},
};
static REQUESTS: AtomicUsize = AtomicUsize::new(0);
const PREVIEW_BUDGET: Duration = Duration::from_secs(20);
const COVER_BUDGET: Duration = Duration::from_secs(2);
const PREVIEW_EXPIRED: &str = "Предпросмотр недоступен.";
fn time_left(deadline: Instant) -> AppResult<Duration> {
    let remaining = deadline.saturating_duration_since(Instant::now());
    if remaining.is_zero() {
        Err(PREVIEW_EXPIRED.into())
    } else {
        Ok(remaining)
    }
}

struct PublicCoverDns;

fn is_public_cover_ip(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(ip) => {
            let [a, b, c, _] = ip.octets();
            !(a == 0
                || ip.is_private()
                || ip.is_loopback()
                || ip.is_link_local()
                || ip.is_documentation()
                || a >= 224
                || a == 100 && (64..=127).contains(&b)
                || a == 192 && ((b == 0 && c == 0) || (b == 88 && c == 99))
                || a == 198 && (b == 18 || b == 19))
        }
        IpAddr::V6(ip) => {
            if let Some(mapped) = ip.to_ipv4_mapped() {
                return is_public_cover_ip(mapped.into());
            }
            let [a, b, ..] = ip.segments();
            // Accept only global-unicast space and exclude protocol, transition and
            // documentation allocations. In particular do not inherit safety from
            // addresses carried inside NAT64/6to4.
            (a & 0xe000) == 0x2000
                && !(a == 0x2001 && (b < 0x0200 || b == 0x0db8))
                && a != 0x2002
                && !(a == 0x3fff && b < 0x1000)
        }
    }
}

fn approved_cover_addrs(
    addrs: impl IntoIterator<Item = SocketAddr>,
) -> io::Result<reqwest::dns::Addrs> {
    let allowed: Vec<_> = addrs
        .into_iter()
        .filter(|addr| {
            is_public_cover_ip(addr.ip())
                && !matches!(addr, SocketAddr::V6(v6) if v6.scope_id() != 0)
        })
        .collect();
    if allowed.is_empty() {
        return Err(io::Error::other("no public address for cover host"));
    }
    Ok(Box::new(allowed.into_iter()))
}

impl reqwest::dns::Resolve for PublicCoverDns {
    fn resolve(&self, name: reqwest::dns::Name) -> reqwest::dns::Resolving {
        Box::pin(async move {
            // Validate the exact addresses handed to the connector, not a preliminary
            // lookup that could disagree with the address used for the connection.
            let addresses = tokio::task::spawn_blocking(move || {
                let addresses = (name.as_str(), 0).to_socket_addrs()?;
                approved_cover_addrs(addresses)
            })
            .await
            .map_err(|_| io::Error::other("cover DNS lookup failed"))??;
            Ok(addresses)
        })
    }
}

fn validate_cover_url(raw: &str) -> AppResult<reqwest::Url> {
    let url = validate_url(raw)?;
    // The connector may bypass its DNS resolver for IP literals.
    let literal = url
        .host_str()
        .and_then(|host| host.trim_matches(['[', ']']).parse::<IpAddr>().ok());
    if literal.is_some_and(|ip| !is_public_cover_ip(ip)) {
        return Err("Cover URL must use a public IP address.".into());
    }
    Ok(url)
}

struct RequestSlot;
impl Drop for RequestSlot {
    fn drop(&mut self) {
        REQUESTS.fetch_sub(1, Ordering::SeqCst);
    }
}
pub fn parse_metadata(raw: &str, url: &str) -> AppResult<MediaMetadata> {
    let v: serde_json::Value =
        serde_json::from_str(raw).map_err(|_| "Источник не вернул данные о видео.")?;
    if v["_type"] == "playlist" || v.get("entries").is_some() {
        return Err("Добавьте ссылку на отдельное видео, а не плейлист.".into());
    }
    let source = validate_url(url)?.host_str().unwrap_or("Видео").to_string();
    let title = v["title"]
        .as_str()
        .filter(|s| !s.trim().is_empty())
        .unwrap_or(&source)
        .chars()
        .take(500)
        .collect();
    Ok(MediaMetadata {
        title,
        source,
        duration: v["duration"].as_f64(),
        cover_id: None,
        formats: format_summaries(&v),
    })
}
fn format_summaries(v: &serde_json::Value) -> Vec<MediaFormat> {
    let mut summaries = BTreeMap::<(u32, String, bool), MediaFormat>::new();
    let Some(formats) = v["formats"].as_array() else {
        return vec![];
    };
    for format in formats.iter().take(10_000) {
        if format["has_drm"] != serde_json::Value::Null && format["has_drm"] != false
            || matches!(format["vcodec"].as_str(), Some("none" | "images"))
            || format["protocol"] == "mhtml"
        {
            continue;
        }
        let Some(height) = format["height"].as_u64().filter(|n| (1..=8640).contains(n)) else {
            continue;
        };
        let Some(ext) = format["ext"].as_str().filter(|ext| {
            !ext.is_empty() && ext.len() <= 12 && ext.bytes().all(|b| b.is_ascii_alphanumeric())
        }) else {
            continue;
        };
        let ext = ext.to_ascii_lowercase();
        if ["mhtml", "jpg", "jpeg", "png", "webp", "gif"].contains(&ext.as_str()) {
            continue;
        }
        let exact = format["filesize"].as_u64().filter(|n| *n > 0);
        let estimate = format["filesize_approx"]
            .as_f64()
            .filter(|n| n.is_finite() && *n >= 1.0 && *n < u64::MAX as f64)
            .map(|n| n.round() as u64);
        let summary = MediaFormat {
            height: height as u32,
            ext: ext.clone(),
            size_bytes: exact.or(estimate),
            approximate: exact.is_none() && estimate.is_some(),
            // Without an explicit audio codec, do not present this as a complete file size.
            video_only: format["acodec"]
                .as_str()
                .is_none_or(|codec| codec.is_empty() || ["none", "unknown"].contains(&codec)),
        };
        let key = (summary.height, ext, summary.video_only);
        if let Some(previous) = summaries.get_mut(&key) {
            let rank = |f: &MediaFormat| (f.size_bytes.is_some(), !f.approximate, f.size_bytes);
            if rank(&summary) > rank(previous) {
                *previous = summary;
            }
        } else if summaries.len() < 64 {
            summaries.insert(key, summary);
        }
    }
    summaries.into_values().collect()
}
pub fn image_mime(bytes: &[u8]) -> Option<&'static str> {
    if bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
        Some("image/png")
    } else if bytes.starts_with(&[0xff, 0xd8, 0xff]) {
        Some("image/jpeg")
    } else if bytes.starts_with(b"RIFF") && bytes.get(8..12) == Some(b"WEBP") {
        Some("image/webp")
    } else {
        None
    }
}
#[derive(Clone)]
pub struct MetadataService {
    pub engine: Engine,
    pub cache: PathBuf,
}
impl MetadataService {
    pub fn fetch(&self, url: &str, stop: Arc<AtomicBool>) -> AppResult<MediaMetadata> {
        self.fetch_with_budget(url, stop, PREVIEW_BUDGET)
    }

    fn fetch_with_budget(
        &self,
        url: &str,
        stop: Arc<AtomicBool>,
        budget: Duration,
    ) -> AppResult<MediaMetadata> {
        let deadline = Instant::now() + budget;
        let url = validate_url(url)?.to_string();
        loop {
            if stop.load(Ordering::SeqCst) {
                return Err("Остановлено.".into());
            }
            let remaining = time_left(deadline)?;
            if REQUESTS
                .try_update(Ordering::SeqCst, Ordering::SeqCst, |n| {
                    (n < 2).then_some(n + 1)
                })
                .is_ok()
            {
                break;
            }
            std::thread::sleep(remaining.min(Duration::from_millis(50)));
        }
        let _slot = RequestSlot;
        // One initial attempt and at most one retry per network operation.
        // The entire optional preview still shares a single wall-clock budget.
        let mut args = base_args_with("7", "1");
        args.extend(["--extractor-retries".into(), "1".into()]);
        let cookies = crate::youtube::cookie_jar(self.engine.youtube_cookie_file.as_deref(), &url)?;
        #[cfg(all(windows, feature = "windows-compatible-protection"))]
        let session = Session::new(&self.engine.root, Mode::Preview, &stop)?;
        #[cfg(all(windows, feature = "windows-compatible-protection"))]
        let scoped_cookies = session.private_cookie_jar(&cookies)?;
        #[cfg(all(windows, feature = "windows-compatible-protection"))]
        Session::add_cookie_arg(&mut args, &scoped_cookies);
        #[cfg(not(all(windows, feature = "windows-compatible-protection")))]
        crate::youtube::add_cookie_arg(&mut args, &cookies);
        args.extend([
            "--dump-single-json".into(),
            "--skip-download".into(),
            "--flat-playlist".into(),
            "--playlist-end".into(),
            "1".into(),
            "--".into(),
            url.clone(),
        ]);
        let mut raw = String::new();
        let mut diagnostic = String::new();
        let on_line = |l: &str| {
            if l.starts_with('{') {
                raw = l.to_string();
            } else if l.starts_with("ERROR:") {
                diagnostic = l.to_string();
            }
        };
        let remaining = time_left(deadline)?;
        #[cfg(all(windows, feature = "windows-compatible-protection"))]
        let result = session.run(&session.yt_args(args), &stop, remaining, on_line);
        #[cfg(not(all(windows, feature = "windows-compatible-protection")))]
        let result = process::run(
            "preview",
            &self.engine.root.join("yt-dlp.exe"),
            &self.engine.args(args),
            stop.clone(),
            remaining,
            on_line,
        );
        result.map_err(|e| {
            if diagnostic.is_empty() {
                e
            } else {
                crate::engine::user_error(&diagnostic)
            }
        })?;
        let mut metadata = parse_metadata(&raw, &url)?;
        if let Ok(v) = serde_json::from_str::<serde_json::Value>(&raw) {
            if let Some(url) = v["thumbnail"].as_str() {
                if !stop.load(Ordering::SeqCst) {
                    if let Ok(remaining) = time_left(deadline) {
                        metadata.cover_id = self.cache_cover(url, remaining.min(COVER_BUDGET)).ok();
                    }
                }
            }
        }
        Ok(metadata)
    }
    fn cache_cover(&self, url: &str, budget: Duration) -> AppResult<String> {
        let approved_url = validate_cover_url(url)?;
        let id = format!("{:x}", Sha256::digest(url.as_bytes()));
        let target = self.cache.join(&id);
        if target.is_file() {
            return Ok(id);
        }
        let client = reqwest::blocking::Client::builder()
            .timeout(budget)
            .no_proxy()
            .referer(false)
            .dns_resolver(Arc::new(PublicCoverDns))
            .redirect(reqwest::redirect::Policy::custom(|attempt| {
                if attempt.previous().len() > 4
                    || validate_cover_url(attempt.url().as_str()).is_err()
                {
                    attempt.stop()
                } else {
                    attempt.follow()
                }
            }))
            .build()
            .map_err(|e| e.to_string())?;
        let response = client
            .get(approved_url)
            .send()
            .and_then(|r| r.error_for_status())
            .map_err(|_| "Обложка недоступна.")?;
        if response
            .content_length()
            .is_some_and(|n| n > 5 * 1024 * 1024)
        {
            return Err("Обложка слишком большая.".into());
        }
        let mut bytes = vec![];
        response
            .take(5 * 1024 * 1024 + 1)
            .read_to_end(&mut bytes)
            .map_err(|e| e.to_string())?;
        if bytes.len() > 5 * 1024 * 1024 || image_mime(&bytes).is_none() {
            return Err("Неподдерживаемая обложка.".into());
        }
        fs::create_dir_all(&self.cache).map_err(|e| e.to_string())?;
        let tmp = self
            .cache
            .join(format!("{id}-{}.tmp", uuid::Uuid::new_v4()));
        fs::write(&tmp, bytes).map_err(|e| e.to_string())?;
        crate::store::atomic_replace(&tmp, &target).map_err(|e| e.to_string())?;
        Ok(id)
    }
    pub fn cover(&self, id: &str) -> AppResult<String> {
        use base64::Engine;
        if id.len() != 64 || !id.bytes().all(|b| b.is_ascii_hexdigit()) {
            return Err("Обложка недоступна.".into());
        }
        let file = fs::File::open(self.cache.join(id)).map_err(|_| "Обложка недоступна.")?;
        let mut b = vec![];
        file.take(5 * 1024 * 1024 + 1)
            .read_to_end(&mut b)
            .map_err(|e| e.to_string())?;
        if b.len() > 5 * 1024 * 1024 {
            return Err("Обложка слишком большая.".into());
        }
        let mime = image_mime(&b).ok_or("Обложка недоступна.")?;
        Ok(format!(
            "data:{mime};base64,{}",
            base64::engine::general_purpose::STANDARD.encode(b)
        ))
    }
}

#[cfg(test)]
mod cover_network_tests {
    use super::*;

    #[test]
    fn cover_policy_accepts_public_and_excludes_non_global_ips() {
        for public in ["1.1.1.1", "2606:4700:4700::1111", "::ffff:1.1.1.1"] {
            assert!(is_public_cover_ip(public.parse().unwrap()), "{public}");
        }
        for unavailable in [
            "0.0.0.0",
            "127.0.0.1",
            "10.1.1.1",
            "100.64.0.1",
            "169.254.1.1",
            "172.16.0.1",
            "192.168.0.1",
            "192.0.0.1",
            "192.0.2.1",
            "192.88.99.1",
            "198.18.0.1",
            "224.1.1.1",
            "255.255.255.255",
            "::",
            "::1",
            "::ffff:127.0.0.1",
            "fc00::1",
            "fe80::1",
            "64:ff9b::1",
            "2001:db8::1",
            "2002::1",
            "3fff::1",
            "ff00::1",
        ] {
            assert!(
                !is_public_cover_ip(unavailable.parse().unwrap()),
                "{unavailable}"
            );
        }
    }

    #[test]
    fn only_approved_dns_results_are_handed_to_the_connector() {
        let local = "127.0.0.1:0".parse().unwrap();
        let public = "1.1.1.1:0".parse().unwrap();
        let public_v6 = "[2606:4700:4700::1111]:0".parse().unwrap();
        assert_eq!(
            approved_cover_addrs([local, public, public_v6])
                .unwrap()
                .collect::<Vec<_>>(),
            [public, public_v6]
        );
        assert!(approved_cover_addrs([local]).is_err());
        assert!(approved_cover_addrs([]).is_err());
    }

    #[test]
    fn cover_hops_reject_special_literals_and_keep_domains_for_tls() {
        let base = validate_cover_url("https://images.example.com/cover.jpg").unwrap();
        let redirected = validate_cover_url(base.join("/other.jpg").unwrap().as_str()).unwrap();
        assert_eq!(redirected.host_str(), Some("images.example.com"));
        assert!(validate_cover_url("https://1.1.1.1/image.jpg").is_ok());
        assert!(validate_cover_url("https://[::1]/image.jpg").is_err());
        assert!(validate_cover_url("https://198.18.0.1/image.jpg").is_err());
        assert!(validate_cover_url("https://[2001:db8::1]/image.jpg").is_err());
    }
}
