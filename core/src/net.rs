//! Requests to other services.

use crate::app::{problem, Problem};
use serde_json::{Map, Value};
use std::io::Read;
use std::sync::OnceLock;
use std::time::Duration;

/// Where the services are. The tests put stand-ins here.
#[derive(Clone)]
pub struct Addresses {
    pub zotero: String,
    pub zotero_online: String,
    pub readwise: String,
    pub bookfusion: String,
    pub github: String,
}

impl Default for Addresses {
    fn default() -> Self {
        Addresses {
            zotero: "http://127.0.0.1:23119".into(),
            zotero_online: "https://api.zotero.org".into(),
            readwise: "https://readwise.io".into(),
            bookfusion: "https://www.bookfusion.com".into(),
            github: "https://api.github.com".into(),
        }
    }
}

pub struct Answer {
    pub status: u16,
    headers: Vec<(String, String)>,
    pub body: Vec<u8>,
}

impl Answer {
    pub fn header(&self, name: &str) -> &str {
        self.headers.iter().find(|h| h.0.eq_ignore_ascii_case(name)).map_or("", |h| &h.1)
    }

    /// How long the service asks to wait, up to a number of seconds.
    pub fn wait(&self, otherwise: u64, most: u64) {
        let asked = ["Retry-After", "Backoff"].iter().find_map(|h| self.header(h).parse().ok());
        std::thread::sleep(Duration::from_secs(asked.unwrap_or(otherwise).min(most)));
    }

    pub fn json(&self) -> Result<Value, Problem> {
        serde_json::from_slice(&self.body).map_err(|e| Problem::Wrong(format!("An answer wasn't JSON: {e}")))
    }

    /// The beginning of what it says, for a message.
    pub fn said(&self) -> String {
        let text: String = crate::text::tidy_trim(String::from_utf8_lossy(&self.body).chars()).chars().take(200).collect();
        if text.is_empty() { "no reason given".into() } else { text }
    }
}

const BIGGEST: u64 = 400_000_000;

fn agent(own_device: bool) -> &'static ureq::Agent {
    static AGENTS: [OnceLock<ureq::Agent>; 2] = [OnceLock::new(), OnceLock::new()];
    AGENTS[own_device as usize].get_or_init(|| {
        let config = ureq::Agent::config_builder()
            .http_status_as_error(false)
            .max_redirects(0)
            .max_redirects_will_error(false)
            .user_agent(format!("analog-to-digital-highlighter/{}", crate::VERSION))
            .tls_config(encryption())
            .proxy(if own_device { None } else { proxy() });
        config.build().new_agent()
    })
}

#[cfg(windows)]
fn encryption() -> ureq::tls::TlsConfig {
    ureq::tls::TlsConfig::builder()
        .provider(ureq::tls::TlsProvider::NativeTls)
        .root_certs(ureq::tls::RootCerts::PlatformVerifier)
        .build()
}

/// Android's own list of trusted sites, which its updates keep fresh.
#[cfg(target_os = "android")]
fn encryption() -> ureq::tls::TlsConfig {
    let mut trusted = Vec::new();
    for folder in ["/apex/com.android.conscrypt/cacerts", "/system/etc/security/cacerts"] {
        for file in std::fs::read_dir(folder).into_iter().flatten().flatten() {
            let Ok(data) = std::fs::read(file.path()) else { continue };
            trusted.extend(ureq::tls::Certificate::from_pem(&data));
        }
        if !trusted.is_empty() {
            return ureq::tls::TlsConfig::builder().root_certs(ureq::tls::RootCerts::from(trusted.into_iter())).build();
        }
    }
    ureq::tls::TlsConfig::default()
}

#[cfg(not(any(windows, target_os = "android")))]
fn encryption() -> ureq::tls::TlsConfig {
    ureq::tls::TlsConfig::default()
}

fn proxy() -> Option<ureq::Proxy> {
    ureq::Proxy::try_from_env().or_else(system_proxy)
}

#[cfg(not(windows))]
fn system_proxy() -> Option<ureq::Proxy> {
    None
}

/// The proxy from Windows Settings: "host:port", or "http=host:port;https=host:port".
#[cfg(windows)]
fn system_proxy() -> Option<ureq::Proxy> {
    use windows_sys::Win32::System::Registry::{RegGetValueW, HKEY_CURRENT_USER, RRF_RT_REG_DWORD, RRF_RT_REG_SZ};
    let wide = |s: &str| s.encode_utf16().chain([0]).collect::<Vec<u16>>();
    let key = wide(r"Software\Microsoft\Windows\CurrentVersion\Internet Settings");
    let (mut on, mut size) = (0u32, 4u32);
    // SAFETY: the sizes given are those of the buffers.
    let read = unsafe {
        let to = (&mut on as *mut u32).cast();
        RegGetValueW(HKEY_CURRENT_USER, key.as_ptr(), wide("ProxyEnable").as_ptr(), RRF_RT_REG_DWORD, std::ptr::null_mut(), to, &mut size)
    };
    if read != 0 || on == 0 {
        return None;
    }
    let mut text = [0u16; 1024];
    let mut size = std::mem::size_of_val(&text) as u32;
    // SAFETY: as above.
    let read = unsafe {
        let to = text.as_mut_ptr().cast();
        RegGetValueW(HKEY_CURRENT_USER, key.as_ptr(), wide("ProxyServer").as_ptr(), RRF_RT_REG_SZ, std::ptr::null_mut(), to, &mut size)
    };
    if read != 0 {
        return None;
    }
    let text = String::from_utf16_lossy(&text[..text.iter().position(|&c| c == 0)?]);
    let server = match text.split(';').find_map(|part| part.strip_prefix("https=")) {
        Some(server) => server,
        None if text.contains('=') => return None,
        None => &text,
    };
    ureq::Proxy::new(server).ok()
}

/// The scheme and the host with its port, and the rest.
fn parts(url: &str) -> (&str, &str, &str) {
    let (scheme, rest) = url.split_once("://").unwrap_or(("", url));
    let end = rest.find(['/', '?', '#']).unwrap_or(rest.len());
    (scheme, &rest[..end], &rest[end..])
}

pub fn host(url: &str) -> &str {
    let host = parts(url).1;
    let host = host.rsplit_once('@').map_or(host, |h| h.1);
    host.rsplit_once(':').map_or(host, |h| h.0)
}

fn once(method: &str, url: &str, headers: &[(&str, &str)], body: Option<&Value>, wait: Duration) -> Result<Answer, String> {
    let own_device = matches!(host(url), "127.0.0.1" | "localhost");
    let mut request = ureq::http::Request::builder().method(method).uri(url);
    for (name, value) in headers {
        request = request.header(*name, *value);
    }
    let agent = agent(own_device);
    let sent = match body {
        Some(body) => {
            let request = request.header("Content-Type", "application/json").body(body.to_string());
            agent.run(timed(agent, request.map_err(|e| e.to_string())?, wait))
        }
        None => agent.run(timed(agent, request.body(()).map_err(|e| e.to_string())?, wait)),
    };
    let mut answer = sent.map_err(|e| e.to_string())?;
    let headers = answer.headers().iter();
    let headers = headers.map(|(n, v)| (n.to_string(), String::from_utf8_lossy(v.as_bytes()).into_owned())).collect();
    let mut data = Vec::new();
    answer.body_mut().as_reader().take(BIGGEST).read_to_end(&mut data).map_err(|e| e.to_string())?;
    Ok(Answer { status: answer.status().as_u16(), headers, body: data })
}

/// wait is for the connection and for the answer to begin. A big file may take longer to arrive.
fn timed<B: ureq::AsSendBody>(agent: &ureq::Agent, request: ureq::http::Request<B>, wait: Duration) -> ureq::http::Request<B> {
    agent
        .configure_request(request)
        .timeout_connect(Some(wait))
        .timeout_recv_response(Some(wait))
        .timeout_recv_body(Some(wait * 5))
        .build()
}

/// A refusal is a status, not an error. Doesn't follow a redirect that would hand a sign-in to
/// another host: that comes back as an answer.
pub fn request(method: &str, url: &str, headers: &[(&str, &str)], body: Option<&Value>, seconds: u64) -> Result<Answer, String> {
    let signed = headers.iter().any(|h| ["authorization", "zotero-api-key"].contains(&h.0.to_ascii_lowercase().as_str()));
    let (mut method, mut url, mut body) = (method, url.to_owned(), body);
    for _ in 0..10 {
        let answer = once(method, &url, headers, body, Duration::from_secs(seconds))?;
        let to = answer.header("Location");
        let moved = matches!(answer.status, 301 | 302 | 303) || matches!(answer.status, 307 | 308) && body.is_none();
        if !moved || to.is_empty() {
            return Ok(answer);
        }
        let (scheme, place, path) = parts(&url);
        let new = if to.contains("://") {
            to.to_owned()
        } else if to.starts_with("//") {
            format!("{scheme}:{to}")
        } else if to.starts_with('/') {
            format!("{scheme}://{place}{to}")
        } else {
            let path = path.split(['?', '#']).next().unwrap_or("");
            format!("{scheme}://{place}{}/{to}", path.rsplit_once('/').map_or("", |p| p.0))
        };
        let (new_scheme, new_place, _) = parts(&new);
        if (scheme, place) != (new_scheme, new_place) && (signed || new_scheme != "https") {
            return Ok(answer);
        }
        if method == "POST" {
            (method, body) = ("GET", None);
        }
        url = new;
    }
    Err("too many redirects".into())
}

pub fn reach(who: &str, method: &str, url: &str, headers: &[(&str, &str)], body: Option<&Value>, seconds: u64)
    -> Result<Answer, Problem> {
    request(method, url, headers, body, seconds).map_err(|e| {
        crate::log::note(&format!("{who}: {e}"));
        problem(format!("Couldn't reach {who}. Check that you're online and try again."))
    })
}

/// For a part of an address.
pub fn quoted(text: &str) -> String {
    let mut out = String::new();
    for b in text.bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => out.push(b as char),
            _ => out += &format!("%{b:02X}"),
        }
    }
    out
}

pub fn unquote(text: &str) -> String {
    let (bytes, mut out, mut i) = (text.as_bytes(), Vec::with_capacity(text.len()), 0);
    while i < bytes.len() {
        let digit = |n: usize| (*bytes.get(n)? as char).to_digit(16);
        match (bytes[i], digit(i + 1), digit(i + 2)) {
            (b'%', Some(a), Some(b)) => {
                out.push((a * 16 + b) as u8);
                i += 3;
            }
            (b, _, _) => {
                out.push(b);
                i += 1;
            }
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

pub fn object(value: Value) -> Map<String, Value> {
    match value {
        Value::Object(map) => map,
        _ => Map::new(),
    }
}

/// Text from an answer, '' if it isn't there.
pub fn string(value: &Value) -> String {
    value.as_str().unwrap_or("").to_owned()
}

/// The numbers of a version like v1.2.3.
fn numbers(version: &str) -> Option<[u64; 3]> {
    let mut parts = version.strip_prefix('v').unwrap_or(version).split('.');
    let mut next = || parts.next().filter(|p| p.bytes().all(|b| b.is_ascii_digit()))?.parse().ok();
    let out = [next()?, next()?, next()?];
    parts.next().is_none().then_some(out)
}

pub fn newer(theirs: &str, ours: &str) -> bool {
    matches!((numbers(theirs), numbers(ours)), (Some(a), Some(b)) if a > b)
}

/// The newest version on GitHub, if it is newer than this one. Nothing about the person is sent.
/// Offline, there is always a next time.
pub fn latest(github: &str, ending: &str) -> Option<Value> {
    let url = format!("{github}/repos/{}/releases/latest", crate::REPO);
    let answer = request("GET", &url, &[("Accept", "application/vnd.github+json")], None, 10).ok()?;
    let got = answer.json().ok().filter(|_| answer.status == 200)?;
    let version = got["tag_name"].as_str().filter(|v| newer(v, crate::VERSION))?;
    let file = got["assets"].as_array()?.iter().find(|a| a["name"].as_str().is_some_and(|n| n.ends_with(ending)))?;
    let ours = format!("https://github.com/{}/releases/", crate::REPO);
    let link = file["browser_download_url"].as_str().filter(|link| link.starts_with(&ours))?;
    Some(serde_json::json!({"version": version.trim_start_matches('v'), "link": link}))
}
