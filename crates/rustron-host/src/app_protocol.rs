//! Resolver for `app://app/<path>` loads: maps URLs onto files under a root directory.

use std::path::{Path, PathBuf};

use percent_encoding::percent_decode_str;
use url::Url;

pub const SCHEME: &str = "app";
pub const HOST: &str = "app";

pub struct Response {
    pub status: u16,
    pub mime: &'static str,
    pub body: Vec<u8>,
}

impl Response {
    fn status(status: u16) -> Self {
        Response { status, mime: "text/plain; charset=utf-8", body: Vec::new() }
    }
}

pub struct AppProtocol {
    root: PathBuf,
}

impl AppProtocol {
    /// `root` is canonicalized (without the Windows `\\?\` prefix); it must exist.
    pub fn new(root: &Path) -> std::io::Result<Self> {
        Ok(AppProtocol { root: dunce::canonicalize(root)? })
    }

    pub fn respond(&self, url: &Url) -> Response {
        if url.host_str() != Some(HOST) {
            return Response::status(404);
        }
        // `Url::path` excludes query and fragment.
        let decoded = percent_decode_str(url.path()).decode_utf8_lossy();
        if decoded.split(['/', '\\']).any(|seg| seg == "..") {
            return Response::status(403);
        }
        let rel = decoded.trim_start_matches('/');
        let rel = if rel.is_empty() { "index.html" } else { rel };
        let canonical = match dunce::canonicalize(self.root.join(rel)) {
            Ok(p) => p,
            Err(_) => return Response::status(404),
        };
        if !canonical.starts_with(&self.root) {
            return Response::status(403);
        }
        match std::fs::read(&canonical) {
            Ok(body) => {
                let mime = mime_for(&canonical);
                Response { status: 200, mime, body: rewrite_body(mime, body) }
            }
            Err(_) => Response::status(404),
        }
    }
}

pub fn mime_for(path: &Path) -> &'static str {
    let ext = path.extension().and_then(|e| e.to_str()).map(str::to_ascii_lowercase);
    match ext.as_deref() {
        Some("html") => "text/html; charset=utf-8",
        Some("js" | "mjs") => "text/javascript; charset=utf-8",
        Some("css") => "text/css; charset=utf-8",
        Some("json") => "application/json",
        Some("png") => "image/png",
        Some("jpg" | "jpeg") => "image/jpeg",
        Some("webp") => "image/webp",
        Some("svg") => "image/svg+xml",
        Some("woff2") => "font/woff2",
        Some("wasm") => "application/wasm",
        _ => "application/octet-stream",
    }
}

/// Applies the rewrites for what the app protocol serves: HTML gets `rewrite_html`, CSS gets
/// `rewrite_app_region`. Anything else, and anything that isn't UTF-8, is served as is.
fn rewrite_body(mime: &str, body: Vec<u8>) -> Vec<u8> {
    let rewrite: fn(&str) -> String = if mime.starts_with("text/html") {
        rewrite_html
    } else if mime.starts_with("text/css") {
        rewrite_app_region
    } else {
        return body;
    };
    match String::from_utf8(body) {
        Ok(text) => rewrite(&text).into_bytes(),
        Err(err) => err.into_bytes(),
    }
}

/// HTML as served: the CSP rewrite plus the app-region rewrite inside `<style>` blocks.
pub fn rewrite_html(html: &str) -> String {
    let html = rewrite_csp(html);
    let lower = html.to_ascii_lowercase();
    let mut out = String::with_capacity(html.len());
    let mut at = 0;
    while let Some(open) = lower[at..].find("<style") {
        let tag = at + open;
        let Some(gt) = lower[tag..].find('>') else { break };
        let body = tag + gt + 1;
        let Some(close) = lower[body..].find("</style") else { break };
        out.push_str(&html[at..body]);
        out.push_str(&rewrite_app_region(&html[body..body + close]));
        at = body + close;
    }
    out.push_str(&html[at..]);
    out
}

/// Decision D6: Servo gives `app:` URLs opaque origins, so `'self'` never matches them. Adds
/// ` app:` after each `'self'` in the content of `<meta http-equiv="Content-Security-Policy">`
/// tags, and nowhere else.
pub fn rewrite_csp(html: &str) -> String {
    let lower = html.to_ascii_lowercase();
    let mut out = String::with_capacity(html.len() + 32);
    let mut at = 0;
    while let Some(open) = lower[at..].find("<meta") {
        let start = at + open;
        let Some(gt) = lower[start..].find('>') else { break };
        let end = start + gt;
        let tag = &lower[start..end];
        out.push_str(&html[at..start]);
        let is_csp = tag.contains("http-equiv")
            && (tag.contains("content-security-policy"));
        if is_csp {
            out.push_str(&rewrite_meta_content(&html[start..end], tag));
        } else {
            out.push_str(&html[start..end]);
        }
        at = end;
    }
    out.push_str(&html[at..]);
    out
}

/// Rewrites the `content="…"` value of one meta tag (`lower` is `tag` in lower case).
fn rewrite_meta_content(tag: &str, lower: &str) -> String {
    let Some(attr) = lower.find("content=") else { return tag.to_owned() };
    // `http-equiv="content-security-policy"` also contains `content`, but not `content=`.
    let value_at = attr + "content=".len();
    let Some(quote) = tag[value_at..].chars().next().filter(|c| *c == '"' || *c == '\'') else {
        return tag.to_owned();
    };
    let from = value_at + 1;
    let Some(len) = tag[from..].find(quote) else { return tag.to_owned() };
    let value = &tag[from..from + len];
    let mut fixed = String::with_capacity(value.len() + 16);
    let mut rest = value;
    while let Some(i) = rest.find("'self'") {
        let after = &rest[i + "'self'".len()..];
        fixed.push_str(&rest[..i + "'self'".len()]);
        if !after.starts_with(" app:") {
            fixed.push_str(" app:");
        }
        rest = after;
    }
    fixed.push_str(rest);
    format!("{}{}{}", &tag[..from], fixed, &tag[from + len..])
}

/// Decision D8: Servo drops `-webkit-app-region`, but keeps custom properties, which inherit like
/// it. After every `app-region: drag|no-drag` declaration adds `--rustron-app-region` with the
/// same value.
pub fn rewrite_app_region(css: &str) -> String {
    const NAME: &str = "app-region";
    let bytes = css.as_bytes();
    let mut out = String::with_capacity(css.len());
    let mut at = 0;
    let mut search = 0;
    while let Some(found) = css[search..].find(NAME) {
        let pos = search + found;
        search = pos + NAME.len();
        // Preceded by `-webkit-`, or by a character that can't be part of a property name.
        let before = &css[..pos];
        let prefixed = before.ends_with("-webkit-");
        if !prefixed {
            if let Some(&b) = before.as_bytes().last() {
                if b.is_ascii_alphanumeric() || b == b'-' || b == b'_' || b == b'\\' {
                    continue;
                }
            }
        }
        let mut i = pos + NAME.len();
        while i < bytes.len() && bytes[i].is_ascii_whitespace() {
            i += 1;
        }
        if bytes.get(i) != Some(&b':') {
            continue;
        }
        i += 1;
        while i < bytes.len() && bytes[i].is_ascii_whitespace() {
            i += 1;
        }
        let word_start = i;
        while i < bytes.len() && (bytes[i].is_ascii_alphabetic() || bytes[i] == b'-') {
            i += 1;
        }
        let value = &css[word_start..i];
        if value != "drag" && value != "no-drag" {
            continue;
        }
        out.push_str(&css[at..i]);
        out.push_str(";--rustron-app-region:");
        out.push_str(value);
        at = i;
        search = i;
    }
    out.push_str(&css[at..]);
    out
}
