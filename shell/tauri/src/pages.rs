// SPDX-License-Identifier: GPL-3.0-or-later
//! The files of the UI, served to the windows under one origin. Nothing outside the folder of the UI is served, and no
//! type that could hold audio (ADR-0003 item 7a).
use std::path::{Path, PathBuf};
use tauri::Url;
use tauri::http::{Response, StatusCode, header};

pub const SCHEME: &str = "utai-ui";
/// WebView2 gives a custom scheme this form; a *.localhost origin is a secure context.
const ORIGIN: &str = "http://utai-ui.localhost";
const PAGE: &str = "/index.html";

const TYPES: [(&str, &str); 8] = [
    ("html", "text/html; charset=utf-8"),
    ("js", "text/javascript; charset=utf-8"),
    ("css", "text/css; charset=utf-8"),
    ("json", "application/json"),
    ("svg", "image/svg+xml"),
    ("png", "image/png"),
    ("webp", "image/webp"),
    ("woff2", "font/woff2"),
];

/// Names that open a device instead of a file on Windows 10, whatever their extension.
const DEVICES: [&str; 22] = [
    "con", "prn", "aux", "nul", "com1", "com2", "com3", "com4", "com5", "com6", "com7", "com8",
    "com9", "lpt1", "lpt2", "lpt3", "lpt4", "lpt5", "lpt6", "lpt7", "lpt8", "lpt9",
];

pub fn address(query: &[(&str, &str)]) -> Url {
    let mut url = Url::parse(ORIGIN).expect("a constant address");
    url.set_path(PAGE);
    url.query_pairs_mut().extend_pairs(query);
    url
}

/// A window shows the UI's page and nothing else: no other page, no other origin, no file dropped on it. The empty page
/// that a window starts with is there before this is asked.
pub fn may_show(url: &Url) -> bool {
    url.origin().ascii_serialization() == ORIGIN && url.path() == PAGE
}

/// The file behind a request path, with its type. Names are lowercase or mixed ASCII as the build writes them; anything
/// that needs decoding or has a meaning to Windows is refused.
fn locate(folder: &Path, path: &str) -> Option<(PathBuf, &'static str)> {
    let mut file = folder.to_path_buf();
    let mut last = "";
    for part in path.strip_prefix('/')?.split('/') {
        let plain = |c: char| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.');
        let device = DEVICES.iter().any(|d| {
            part.split('.')
                .next()
                .unwrap_or(part)
                .eq_ignore_ascii_case(d)
        });
        if device
            || part.is_empty()
            || part.starts_with('.')
            || part.ends_with('.')
            || !part.chars().all(plain)
        {
            return None;
        }
        file.push(part);
        last = part;
    }
    let extension = last.rsplit_once('.')?.1;
    let (_, kind) = TYPES.iter().find(|(name, _)| *name == extension)?;
    Some((file, kind))
}

pub fn empty(status: StatusCode) -> Response<Vec<u8>> {
    let mut response = Response::new(Vec::new());
    *response.status_mut() = status;
    response
}

pub fn serve(folder: &Path, path: &str) -> Response<Vec<u8>> {
    let Some((file, kind)) = locate(folder, path) else {
        return empty(StatusCode::NOT_FOUND);
    };
    let Ok(bytes) = std::fs::read(file) else {
        return empty(StatusCode::NOT_FOUND);
    };
    let mut response = Response::new(bytes);
    let headers = response.headers_mut();
    headers.insert(header::CONTENT_TYPE, header::HeaderValue::from_static(kind));
    for (name, value) in [
        (header::X_CONTENT_TYPE_OPTIONS, "nosniff"),
        // The files change with the program version only, but the address stays the same.
        (header::CACHE_CONTROL, "no-store"),
    ] {
        headers.insert(name, header::HeaderValue::from_static(value));
    }
    response
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_window_address_carries_its_values_and_only_our_page_may_be_shown() {
        let own = address(&[("window", "w2"), ("params", r#"{"name":"a & b","n":1}"#)]);
        assert_eq!(
            own.as_str(),
            "http://utai-ui.localhost/index.html?window=w2&params=%7B%22name%22%3A%22a+%26+b%22%2C%22n%22%3A1%7D"
        );
        assert!(may_show(&own));
        assert!(may_show(
            &Url::parse("http://utai-ui.localhost/index.html#x").unwrap()
        ));
        for refused in [
            "https://utai-ui.localhost/index.html",
            "http://utai-ui.localhost:8080/index.html",
            "http://utai-ui.localhost.example/index.html",
            "http://other.localhost/index.html",
            "http://utai-ui.localhost/",
            "http://utai-ui.localhost/assets/a.svg",
            "http://utai-ui.localhost/index.html/x",
            "about:blank",
            "about:srcdoc",
            "file:///index.html",
            "data:text/html,x",
            "javascript:void 0",
            "blob:http://utai-ui.localhost/0",
        ] {
            assert!(!may_show(&Url::parse(refused).unwrap()), "{refused}");
        }
    }

    #[test]
    fn only_plain_names_with_a_known_type_are_looked_up() {
        let folder = Path::new("ui");
        for (path, kind) in [
            ("/index.html", "text/html; charset=utf-8"),
            ("/assets/index-Bx_1.js", "text/javascript; charset=utf-8"),
            ("/assets/a.b.woff2", "font/woff2"),
        ] {
            let (file, found) = locate(folder, path).unwrap();
            assert_eq!(file, folder.join(&path[1..]), "{path}");
            assert_eq!(found, kind);
        }
        for path in [
            "",
            "/",
            "index.html",
            "//index.html",
            "/assets//a.js",
            "/../a.js",
            "/assets/../a.js",
            "/./a.js",
            "/assets\\a.js",
            "/..\\a.js",
            "/%2e%2e/a.js",
            "/a%20b.js",
            "/c:a.js",
            "/a.js:stream.js",
            "/a.js.",
            "/a.js ",
            "/.hidden.js",
            "/a",
            "/a.",
            "/a.txt",
            "/a.JS",
            "/a.wav",
            "/a.mp3",
            "/a.ogg",
            "/a.flac",
            "/a.mp4",
            "/a.webm",
            "/nul.js",
            "/NUL.js",
            "/Com1.html",
            "/aux.b.css",
            "/con/a.js",
            "/prn.js",
            "/lpt9.js",
            "/\u{661}.js",
            "/a\0.js",
        ] {
            assert_eq!(locate(folder, path), None, "{path:?}");
        }
    }

    #[test]
    fn a_file_is_served_with_its_type_and_a_missing_one_is_not_found() {
        let folder = std::env::temp_dir().join(format!("utai-pages-{}", std::process::id()));
        std::fs::create_dir_all(folder.join("folder.js")).unwrap();
        std::fs::write(folder.join("a.js"), b"1").unwrap();
        let found = serve(&folder, "/a.js");
        let missing = ["/b.js", "/folder.js", "/a.txt"].map(|path| serve(&folder, path).status());
        std::fs::remove_dir_all(&folder).unwrap();
        assert_eq!(
            (found.status(), found.body().as_slice()),
            (StatusCode::OK, &b"1"[..])
        );
        assert_eq!(
            found.headers()[header::CONTENT_TYPE],
            "text/javascript; charset=utf-8"
        );
        assert_eq!(found.headers()[header::X_CONTENT_TYPE_OPTIONS], "nosniff");
        assert_eq!(found.headers()[header::CACHE_CONTROL], "no-store");
        assert_eq!(missing, [StatusCode::NOT_FOUND; 3]);
    }
}
