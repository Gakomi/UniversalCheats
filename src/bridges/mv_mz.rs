use futures_util::{Sink, SinkExt, Stream, StreamExt};
use std::{io, time::Duration};
use tokio::net::TcpStream;
use tokio_tungstenite::{
    accept_hdr_async,
    tungstenite::{
        self, Message,
        handshake::server::{Request, Response},
        http::StatusCode,
    },
};

pub(super) const PLUGIN_FILE: &str = "RpgmCheatsBridge.js";
pub(super) const PLUGIN: &str = include_str!("RpgmCheatsBridge.js");
const REGISTER: &str = r#"
;$plugins.push({"name":"RpgmCheatsBridge","status":true,"description":"RpgmCheats live session","parameters":{}});
"#;

/// The plugin for a patched Android game, which connects again after each
/// session because nothing removes it.
#[cfg(any(target_os = "android", test))]
pub(super) fn permanent(url: &str) -> String {
    PLUGIN
        .replacen("(function () {", "(function connect() {", 1)
        .replacen(
            "socket.onclose = function () {",
            "socket.onclose = function () {\n        setTimeout(connect, 2000);",
            1,
        )
        .replace("__BRIDGE_URL__", url)
}

pub(super) fn is_bridge(source: &[u8]) -> bool {
    let (before, after) = PLUGIN.split_once("__BRIDGE_URL__").unwrap();
    source
        .strip_prefix(before.as_bytes())
        .and_then(|s| s.strip_suffix(after.as_bytes()))
        .is_some_and(|url| url.starts_with(b"ws://") && !url.contains(&b'"'))
}

// Use the same transformation during recovery to distinguish stale injection
// from a registry edited by the user or a game update.
pub(super) fn patch(original: &[u8], html: bool) -> io::Result<Vec<u8>> {
    let text = std::str::from_utf8(original).map_err(io::Error::other)?;
    let lower = text.to_ascii_lowercase();
    if lower.contains("rpgmcheatsbridge") {
        return Err(io::Error::other("Bridge registration already exists."));
    }
    if html {
        let end = lower
            .rfind("</body>")
            .filter(|&i| lower[..i].contains("js/main.js"))
            .ok_or_else(|| {
                io::Error::other("Unsupported index.html: expected js/main.js before </body>.")
            })?;
        let mut page = text.to_owned();
        page.insert_str(end, "<script src=\"RpgmCheatsBridge.js\"></script>\n");
        Ok(page.into_bytes())
    } else {
        if !text.contains("$plugins") {
            return Err(io::Error::other("Unexpected plugins.js format."));
        }
        Ok([original, REGISTER.as_bytes()].concat())
    }
}

pub(super) async fn authenticate(
    stream: TcpStream,
    path: &str,
) -> Option<impl Stream<Item = Result<String, ()>> + Sink<String> + Unpin> {
    let handshake = accept_hdr_async(stream, |req: &Request, response: Response| {
        if req.uri().path() == path {
            Ok(response)
        } else {
            Err(tungstenite::http::Response::builder()
                .status(StatusCode::FORBIDDEN)
                .body(None)
                .unwrap())
        }
    });
    let socket = tokio::time::timeout(Duration::from_secs(3), handshake)
        .await
        .ok()?
        .ok()?;
    Some(
        socket
            .filter_map(|frame| {
                std::future::ready(match frame {
                    Ok(Message::Text(data)) => Some(Ok(data.to_string())),
                    Ok(Message::Close(_)) | Err(_) => Some(Err(())),
                    _ => None,
                })
            })
            .with(|text: String| {
                std::future::ready(Ok::<_, tungstenite::Error>(Message::text(text)))
            }),
    )
}
