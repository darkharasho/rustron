use rustron_host::app_protocol::{mime_for, AppProtocol};
use std::path::Path;
use url::Url;

const ROOT: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures/app");

fn proto() -> AppProtocol {
    AppProtocol::new(Path::new(ROOT)).unwrap()
}

fn get(url: &str) -> rustron_host::app_protocol::Response {
    proto().respond(&Url::parse(url).unwrap())
}

fn index_bytes() -> Vec<u8> {
    std::fs::read(Path::new(ROOT).join("index.html")).unwrap()
}

#[test]
fn root_serves_index() {
    let r = get("app://app/");
    assert_eq!(r.status, 200);
    assert_eq!(r.mime, "text/html; charset=utf-8");
    assert_eq!(r.body, index_bytes());
}

#[test]
fn query_and_fragment_ignored() {
    let r = get("app://app/index.html?t0=1&x=y#top");
    assert_eq!(r.status, 200);
    assert_eq!(r.body, index_bytes());
}

#[test]
fn percent_encoded_unicode_path() {
    let r = get("app://app/My%20Mods/caf%C3%A9.png");
    assert_eq!(r.status, 200);
    assert_eq!(r.mime, "image/png");
}

#[test]
fn mime_table() {
    let cases = [
        ("a.html", "text/html; charset=utf-8"),
        ("a.js", "text/javascript; charset=utf-8"),
        ("a.mjs", "text/javascript; charset=utf-8"),
        ("a.css", "text/css; charset=utf-8"),
        ("a.json", "application/json"),
        ("a.png", "image/png"),
        ("a.jpg", "image/jpeg"),
        ("a.jpeg", "image/jpeg"),
        ("a.webp", "image/webp"),
        ("a.svg", "image/svg+xml"),
        ("a.woff2", "font/woff2"),
        ("a.wasm", "application/wasm"),
        ("a.bin", "application/octet-stream"),
        ("noext", "application/octet-stream"),
    ];
    for (name, mime) in cases {
        assert_eq!(mime_for(Path::new(name)), mime, "{name}");
    }
}

#[test]
fn missing_file_404() {
    let r = get("app://app/nope.js");
    assert_eq!(r.status, 404);
    assert!(r.body.is_empty());
}

#[test]
fn dotdot_forbidden() {
    // The URL parser leaves an encoded backslash alone, so the resolver itself must reject it.
    assert_eq!(get("app://app/assets/..%5C..%5CCargo.toml").status, 403);
    assert_eq!(get("app://app/assets/%5c..%5c..%5cCargo.toml").status, 403);
}

#[test]
fn dotdot_collapsed_by_parser_cannot_escape() {
    // `Url::parse` resolves `..` and `%2e%2e` segments before the resolver sees them, so these
    // become `/Cargo.toml` under the root (absent in the fixture) and can never reach the parent.
    for u in ["app://app/../Cargo.toml", "app://app/assets/%2e%2e/%2e%2e/Cargo.toml"] {
        assert_eq!(get(u).status, 404, "{u}");
    }
}

fn copy_dir(from: &Path, to: &Path) {
    std::fs::create_dir_all(to).unwrap();
    for e in std::fs::read_dir(from).unwrap() {
        let e = e.unwrap();
        let dest = to.join(e.file_name());
        if e.file_type().unwrap().is_dir() {
            copy_dir(&e.path(), &dest);
        } else {
            std::fs::copy(e.path(), dest).unwrap();
        }
    }
}

#[cfg(unix)]
#[test]
fn symlink_escape_forbidden() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("app");
    copy_dir(Path::new(ROOT), &root);
    let outside = tmp.path().join("secret.txt");
    std::fs::write(&outside, "secret").unwrap();
    std::os::unix::fs::symlink(&outside, root.join("link.txt")).unwrap();
    let p = AppProtocol::new(&root).unwrap();
    let r = p.respond(&Url::parse("app://app/link.txt").unwrap());
    assert_eq!(r.status, 403);
}

#[cfg(windows)]
#[test]
fn symlink_escape_forbidden() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("app");
    copy_dir(Path::new(ROOT), &root);
    let outside = tmp.path().join("secret.txt");
    std::fs::write(&outside, "secret").unwrap();
    if std::os::windows::fs::symlink_file(&outside, root.join("link.txt")).is_err() {
        eprintln!("skipping: creating symlinks needs privilege");
        return;
    }
    let p = AppProtocol::new(&root).unwrap();
    let r = p.respond(&Url::parse("app://app/link.txt").unwrap());
    assert_eq!(r.status, 403);
}

#[test]
fn wrong_host_404() {
    assert_eq!(get("app://other/index.html").status, 404);
}

// ---- Task 9 and 11: rewrites the app protocol applies to what it serves.

const HML_CSP: &str = "default-src 'self'; script-src 'self'; style-src 'self' 'unsafe-inline'; img-src 'self' data: hml-art: https:";

#[test]
fn rewrite_csp_adds_app_after_self_in_meta_only() {
    use rustron_host::app_protocol::rewrite_csp;
    let html = format!(
        "<html><head><meta http-equiv=\"Content-Security-Policy\" content=\"{HML_CSP}\"></head>\
         <body><script>var s = \"'self'\";</script></body></html>"
    );
    let out = rewrite_csp(&html);
    assert!(out.contains(
        "content=\"default-src 'self' app:; script-src 'self' app:; style-src 'self' app: 'unsafe-inline'; img-src 'self' app: data: hml-art: https:\""
    ), "{out}");
    // The page's own text is untouched.
    assert!(out.contains("<script>var s = \"'self'\";</script>"));
    assert_eq!(rewrite_csp("<p>'self'</p>"), "<p>'self'</p>");
}

#[test]
fn rewrite_csp_handles_attribute_order_and_case() {
    use rustron_host::app_protocol::rewrite_csp;
    let html = "<META CONTENT=\"script-src 'self'\" HTTP-EQUIV=\"content-security-policy\">";
    assert_eq!(
        rewrite_csp(html),
        "<META CONTENT=\"script-src 'self' app:\" HTTP-EQUIV=\"content-security-policy\">"
    );
}

#[test]
fn rewrite_app_region_adds_custom_property() {
    use rustron_host::app_protocol::rewrite_app_region;
    let css = ".drag{-webkit-app-region:drag;color:red}.nodrag{-webkit-app-region: no-drag}";
    assert_eq!(
        rewrite_app_region(css),
        ".drag{-webkit-app-region:drag;--rustron-app-region:drag;color:red}\
         .nodrag{-webkit-app-region: no-drag;--rustron-app-region:no-drag}"
    );
    // Tailwind arbitrary properties: the declaration sits inside a rule with an escaped selector.
    let tw = ".\\[-webkit-app-region\\:drag\\]{-webkit-app-region:drag}";
    assert_eq!(
        rewrite_app_region(tw),
        ".\\[-webkit-app-region\\:drag\\]{-webkit-app-region:drag;--rustron-app-region:drag}"
    );
    // `app-region` is the unprefixed spelling; a last declaration with no `;` works too.
    assert_eq!(
        rewrite_app_region("a{app-region:drag}"),
        "a{app-region:drag;--rustron-app-region:drag}"
    );
    assert_eq!(rewrite_app_region("a{color:red}"), "a{color:red}");
}

#[test]
fn rewrite_app_region_in_style_blocks_of_html() {
    use rustron_host::app_protocol::rewrite_html;
    let html = "<style>.bar{-webkit-app-region:drag}</style><p style=\"x:y\">hi</p>";
    assert_eq!(
        rewrite_html(html),
        "<style>.bar{-webkit-app-region:drag;--rustron-app-region:drag}</style><p style=\"x:y\">hi</p>"
    );
}

#[test]
fn respond_rewrites_html_and_css() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(
        dir.path().join("index.html"),
        format!("<meta http-equiv=\"Content-Security-Policy\" content=\"{HML_CSP}\">"),
    )
    .unwrap();
    std::fs::write(dir.path().join("a.css"), "a{-webkit-app-region:drag}").unwrap();
    let p = AppProtocol::new(dir.path()).unwrap();
    let html = p.respond(&Url::parse("app://app/index.html").unwrap());
    assert!(String::from_utf8(html.body).unwrap().contains("'self' app:"));
    let css = p.respond(&Url::parse("app://app/a.css").unwrap());
    assert_eq!(
        String::from_utf8(css.body).unwrap(),
        "a{-webkit-app-region:drag;--rustron-app-region:drag}"
    );
}
