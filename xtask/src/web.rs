//! `just web`: builds the browser spike (`crates/m2-web`) with wasm-bindgen
//! into `target/web/`, with the release's look for the launcher's page and
//! its logo for the game's login screen (with `--build-only` it stops
//! there: the site a release carries), then serves it on 127.0.0.1, with
//! an asset folder under `assets/` if
//! given one, until stopped. A development server: GET and HEAD of files,
//! under the page's content security policy ([`CSP`]), nothing cached,
//! never on another address.

use std::fs;
use std::io::{BufRead, BufReader, Write};
use std::net::{TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::thread;

use anyhow::{Context, Result, bail};

use crate::notices;
use crate::util::{display_path, output, repo_root, run};

const TARGET: &str = "wasm32-unknown-unknown";

/// The site's own files, from `crates/m2-web`: the page, its start and its
/// look, the sign-in window's page and look and its script, the import's
/// worker, its writer and its helpers, and the worker that serves a
/// Singleplayer world. Scripts and styles are files, never in a page, so
/// that the page runs under [`CSP`].
const PAGES: [&str; 10] = [
    "index.html",
    "main.js",
    "page.css",
    "signin.html",
    "signin.css",
    "signin.js",
    "import.js",
    "write.js",
    "help.js",
    "server.js",
];

/// The content security policy the page runs under, which this server
/// sends with every file so that a page that breaks it fails here first
/// (`docs/server.md`, "The page"): scripts, styles and everything else only
/// from the page's own origin, its module compiled there
/// (`'wasm-unsafe-eval'`), and connections to it and to servers'
/// WebSockets. A host narrows `connect-src` to its own servers.
const CSP: &str = "default-src 'self'; script-src 'self' 'wasm-unsafe-eval'; style-src 'self'; connect-src 'self' ws: wss:; object-src 'none'; base-uri 'none'; form-action 'none'; frame-ancestors 'none'";

/// What the page shows of the release (`deploy/windows/`,
/// `branding/README.md`), each set copied beside the page when all its
/// files are there: the launcher's look, `window.toml` and the picture it
/// names; and the game's settings, `openm2.toml`, for the logo they name,
/// which the game's login screen shows in place of the client's.
const RELEASE: [[(&str, &str); 2]; 2] = [
    [
        ("deploy/windows/window.toml", "window.toml"),
        ("branding/openm2-banner.png", "openm2-banner.png"),
    ],
    [
        ("deploy/windows/openm2.toml", "openm2.toml"),
        ("branding/openm2-login-logo.png", "openm2-login-logo.png"),
    ],
];

/// `just web [--assets DIR] [--port N]`, or `just web --build-only`: the
/// site alone with its licences and third-party notices, which each release
/// carries as `openm2-web.zip`.
pub fn web(assets: Option<&Path>, port: u16, build_only: bool) -> Result<()> {
    if let Some(assets) = assets
        && !assets.is_dir()
    {
        bail!("{} is not a folder", assets.display());
    }
    let root = repo_root();
    check_wasm_bindgen()?;
    run(
        "cargo",
        &[
            "build",
            "--package",
            "m2-web",
            "--target",
            TARGET,
            "--release",
            "--locked",
        ],
    )?;
    let site = root.join("target/web");
    let wasm = root.join(format!("target/{TARGET}/release/m2_web.wasm"));
    let pkg = site.join("pkg");
    run(
        "wasm-bindgen",
        &[
            "--target",
            "web",
            "--no-typescript",
            "--out-dir",
            &pkg.to_string_lossy(),
            &wasm.to_string_lossy(),
        ],
    )?;
    // The page, and the sign-in window's page that a provider sends back.
    for name in PAGES {
        fs::copy(root.join("crates/m2-web").join(name), site.join(name))
            .with_context(|| format!("copying {name}"))?;
    }
    // The release's look and logo, else the launcher's and the client's.
    for files in RELEASE {
        if files.iter().all(|(from, _)| root.join(from).is_file()) {
            for (from, to) in files {
                fs::copy(root.join(from), site.join(to))
                    .with_context(|| format!("copying {from}"))?;
            }
        } else {
            for (_, to) in files {
                let _ = fs::remove_file(site.join(to));
            }
        }
    }
    let module = pkg.join("m2_web_bg.wasm");
    let size = fs::metadata(&module)
        .with_context(|| format!("reading {}", display_path(&module)))?
        .len();
    println!(
        "{}: {:.1} MB",
        display_path(&module),
        size as f64 / 1_000_000.0
    );
    if build_only {
        // The licences that go with the site, as with the Windows zip:
        // openm2's own, and those of everything its module is built from,
        // the interface's font among them.
        for licence in ["LICENSE-MIT", "LICENSE-APACHE"] {
            fs::copy(root.join(licence), site.join(licence))
                .with_context(|| format!("copying {licence}"))?;
        }
        notices::write(&["m2-web"], TARGET, &site.join("THIRD-PARTY-NOTICES.txt"))?;
        println!("built {}", display_path(&site));
        return Ok(());
    }
    serve(&site, assets, port)
}

/// Fails, saying how to install it, unless wasm-bindgen-cli is there in the
/// version of the wasm-bindgen crate in Cargo.lock (they must match).
fn check_wasm_bindgen() -> Result<()> {
    let lock: toml::Table = fs::read_to_string(repo_root().join("Cargo.lock"))
        .context("reading Cargo.lock")?
        .parse()
        .context("parsing Cargo.lock")?;
    let version = lock
        .get("package")
        .and_then(|p| p.as_array())
        .into_iter()
        .flatten()
        .find(|p| p.get("name").and_then(|n| n.as_str()) == Some("wasm-bindgen"))
        .and_then(|p| p.get("version"))
        .and_then(|v| v.as_str())
        .context("Cargo.lock has no wasm-bindgen")?;
    let install = format!(
        "ask the human to install it: `cargo install --locked wasm-bindgen-cli --version {version}`"
    );
    match output("wasm-bindgen", &["--version"]) {
        Ok(found) if found.split_whitespace().nth(1) == Some(version) => Ok(()),
        Ok(found) => bail!(
            "wasm-bindgen-cli is {}, not {version} as the crate in Cargo.lock; {install}",
            found.trim()
        ),
        Err(_) => bail!("wasm-bindgen-cli {version} is missing; {install}"),
    }
}

fn serve(site: &Path, assets: Option<&Path>, port: u16) -> Result<()> {
    let listener = TcpListener::bind(("127.0.0.1", port))
        .with_context(|| format!("listening on 127.0.0.1:{port}"))?;
    let folder = assets.map_or_else(
        || {
            "no folder: give --assets DIR, or add imported=1 to read the browser's import"
                .to_owned()
        },
        |assets| assets.display().to_string(),
    );
    println!(
        "serving http://127.0.0.1:{port}/, the launcher (your own client imported into the browser, Singleplayer's worlds served by the page, and the game; ?import, ?singleplayer[=NAME] and ?play[=ADDRESS] go straight there), ?model=PATH (a .glb file's path in the asset folder: {folder}, or in the import with imported=1), ?map=NAME (a map's folder there) or ?server=ADDRESS (a server's WebSocket, which must let in this page's origin, http://127.0.0.1:{port}; its providers send sign-ins back to http://127.0.0.1:{port}/signin.html); Ctrl+C stops"
    );
    for stream in listener.incoming() {
        let Ok(stream) = stream else { continue };
        let (site, assets) = (site.to_owned(), assets.map(Path::to_owned));
        thread::spawn(move || {
            if let Err(error) = answer(stream, &site, assets.as_deref()) {
                eprintln!("{error:#}");
            }
        });
    }
    Ok(())
}

/// Answers one request, then closes the connection.
fn answer(mut stream: TcpStream, site: &Path, assets: Option<&Path>) -> Result<()> {
    let mut reader = BufReader::new(stream.try_clone()?);
    let mut request = String::new();
    reader.read_line(&mut request)?;
    loop {
        let mut header = String::new();
        if reader.read_line(&mut header)? <= 2 {
            break;
        }
    }
    let mut words = request.split_whitespace();
    let method = words.next().unwrap_or_default();
    let target = words.next().unwrap_or_default();
    let file = match method {
        "GET" | "HEAD" => local_file(target, site, assets),
        _ => None,
    };
    let Some((path, body)) = file.and_then(|p| fs::read(&p).ok().map(|body| (p, body))) else {
        let text = "not found\n";
        write!(
            stream,
            "HTTP/1.1 404 Not Found\r\nContent-Type: text/plain\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{text}",
            text.len()
        )?;
        return Ok(());
    };
    write!(
        stream,
        "HTTP/1.1 200 OK\r\nContent-Type: {}\r\nContent-Length: {}\r\nContent-Security-Policy: {CSP}\r\nCache-Control: no-store\r\nConnection: close\r\n\r\n",
        content_type(&path),
        body.len()
    )?;
    if method == "GET" {
        stream.write_all(&body)?;
    }
    Ok(())
}

/// The file a request's target names: `/assets/…` in the asset folder,
/// anything else in the built site; `None` for a name that could leave
/// them, or `/assets/…` with no folder.
fn local_file(target: &str, site: &Path, assets: Option<&Path>) -> Option<PathBuf> {
    let path = percent_decode(target.split(['?', '#']).next()?)?;
    let (root, rest) = match path.strip_prefix("/assets/") {
        Some(rest) => (assets?, rest),
        None => (site, path.strip_prefix('/')?),
    };
    let rest = if rest.is_empty() { "index.html" } else { rest };
    let mut file = root.to_path_buf();
    for name in rest.split('/') {
        if name.is_empty() || name == "." || name == ".." || name.contains(['\\', ':', '\0']) {
            return None;
        }
        file.push(name);
    }
    file.is_file().then_some(file)
}

fn percent_decode(text: &str) -> Option<String> {
    let mut bytes = Vec::with_capacity(text.len());
    let mut rest = text.as_bytes();
    while let Some((&byte, tail)) = rest.split_first() {
        if byte == b'%' {
            let hex = std::str::from_utf8(tail.get(..2)?).ok()?;
            bytes.push(u8::from_str_radix(hex, 16).ok()?);
            rest = tail.get(2..)?;
        } else {
            bytes.push(byte);
            rest = tail;
        }
    }
    String::from_utf8(bytes).ok()
}

fn content_type(path: &Path) -> &'static str {
    let extension = path
        .extension()
        .map(|e| e.to_string_lossy().to_ascii_lowercase());
    match extension.as_deref() {
        Some("html") => "text/html; charset=utf-8",
        Some("js") => "text/javascript",
        Some("css") => "text/css",
        Some("wasm") => "application/wasm",
        Some("png") => "image/png",
        Some("glb") => "model/gltf-binary",
        Some("json") => "application/json",
        Some("toml" | "txt") => "text/plain; charset=utf-8",
        Some("wav") => "audio/wav",
        Some("mp3") => "audio/mpeg",
        _ => "application/octet-stream",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn requests_stay_in_their_folders() {
        let dir = std::env::temp_dir().join(format!("xtask-web-{}", std::process::id()));
        let (site, assets) = (dir.join("site"), dir.join("assets"));
        fs::create_dir_all(site.join("pkg")).unwrap();
        fs::create_dir_all(assets.join("ymir work")).unwrap();
        fs::write(site.join("index.html"), "").unwrap();
        fs::write(site.join("pkg/m.js"), "").unwrap();
        fs::write(assets.join("ymir work/a.png"), "").unwrap();
        fs::write(dir.join("secret.txt"), "").unwrap();

        let get = |target: &str| local_file(target, &site, Some(&assets));
        assert_eq!(get("/"), Some(site.join("index.html")));
        assert_eq!(get("/?model=x.glb"), Some(site.join("index.html")));
        assert_eq!(get("/pkg/m.js"), Some(site.join("pkg/m.js")));
        assert_eq!(
            get("/assets/ymir%20work/a.png"),
            Some(assets.join("ymir work").join("a.png"))
        );
        assert_eq!(get("/../secret.txt"), None);
        assert_eq!(get("/assets/..%2Fsecret.txt"), None);
        assert_eq!(get("/assets/%2E%2E/secret.txt"), None);
        assert_eq!(get("/assets/ymir%20work%5C..%5C..%5Csecret.txt"), None);
        assert_eq!(get("/pkg"), None);
        assert_eq!(get("/%zz"), None);
        // Without an asset folder, the site only.
        let bare = |target: &str| local_file(target, &site, None);
        assert_eq!(bare("/assets/ymir%20work/a.png"), None);
        assert_eq!(bare("/pkg/m.js"), Some(site.join("pkg/m.js")));
        fs::remove_dir_all(&dir).unwrap();
    }

    /// The page's own files keep to [`CSP`]: no script or style written
    /// into a page, and every file the pages name is one the site carries.
    #[test]
    fn pages_hold_no_script_or_style_of_their_own() {
        let dir = repo_root().join("crates/m2-web");
        for page in PAGES.iter().filter(|name| name.ends_with(".html")) {
            let html = fs::read_to_string(dir.join(page)).unwrap();
            assert!(!html.contains("<style"), "{page} has a <style>");
            assert!(!html.contains(" style="), "{page} has a style attribute");
            for tag in html.split("<script").skip(1) {
                let tag = &tag[..tag.find('>').unwrap()];
                assert!(tag.contains(" src="), "{page} has a script of its own");
            }
            for named in html.split(['"', '\'']).filter(|word| {
                [".js", ".css"].iter().any(|ext| word.ends_with(ext)) && !word.contains('/')
            }) {
                assert!(PAGES.contains(&named), "{page} names {named}, not in PAGES");
            }
        }
    }
}
