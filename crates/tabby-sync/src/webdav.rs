use anyhow::{Context, Result};
use async_trait::async_trait;
use quick_xml::events::Event;
use quick_xml::Reader;
use std::collections::{HashSet, VecDeque};

use crate::backend::Backend;

/// A WebDAV sync backend (FR-SY01).
///
/// Uses reqwest for HTTP operations against a WebDAV server. Supports Basic
/// authentication (username/password) and Bearer tokens (takes precedence).
pub struct WebDavBackend {
    client: reqwest::Client,
    base_url: String,
    base_path: String,
    username: Option<String>,
    password: Option<String>,
    bearer_token: Option<String>,
}

impl WebDavBackend {
    pub fn new(
        base_url: String,
        username: Option<String>,
        password: Option<String>,
        bearer_token: Option<String>,
    ) -> Result<Self> {
        let trimmed = base_url.trim().trim_end_matches('/').to_string();
        let parsed = reqwest::Url::parse(&trimmed)
            .with_context(|| format!("Invalid WebDAV URL: {}", base_url))?;
        if !matches!(parsed.scheme(), "http" | "https") {
            anyhow::bail!("WebDAV URL must use http:// or https://");
        }
        let base_path = parsed.path().trim_end_matches('/').to_string();
        let client = reqwest::Client::builder()
            .build()
            .context("Failed to build HTTP client")?;
        Ok(Self {
            client,
            base_url: trimmed,
            base_path,
            username: username.filter(|value| !value.is_empty()),
            password,
            bearer_token: bearer_token.filter(|value| !value.is_empty()),
        })
    }

    fn url_for(&self, path: &str) -> String {
        let trimmed = path.trim_matches('/');
        if trimmed.is_empty() {
            return format!("{}/", self.base_url);
        }
        let encoded = trimmed
            .split('/')
            .map(urlencoding::encode)
            .collect::<Vec<_>>()
            .join("/");
        format!("{}/{}", self.base_url, encoded)
    }

    fn collection_url(&self, collection: &str) -> String {
        let url = self.url_for(collection);
        if url.ends_with('/') {
            url
        } else {
            format!("{}/", url)
        }
    }

    fn apply_auth(&self, request: reqwest::RequestBuilder) -> reqwest::RequestBuilder {
        if let Some(ref token) = self.bearer_token {
            request.bearer_auth(token)
        } else if let (Some(ref user), Some(ref pass)) = (&self.username, &self.password) {
            request.basic_auth(user, Some(pass))
        } else {
            request
        }
    }

    fn propfind_request(&self, url: &str, depth: &str) -> Result<reqwest::RequestBuilder> {
        let method = reqwest::Method::from_bytes(b"PROPFIND")
            .map_err(|error| anyhow::anyhow!("Invalid PROPFIND method: {error}"))?;
        Ok(self
            .apply_auth(self.client.request(method, url))
            .header("Depth", depth))
    }

    fn mkcol_request(&self, url: &str) -> Result<reqwest::RequestBuilder> {
        let method = reqwest::Method::from_bytes(b"MKCOL")
            .map_err(|error| anyhow::anyhow!("Invalid MKCOL method: {error}"))?;
        Ok(self.apply_auth(self.client.request(method, url)))
    }

    /// Create missing parent collections for an object path.
    async fn ensure_parent_collections(&self, path: &str) -> Result<()> {
        let segments: Vec<&str> = path.trim_matches('/').split('/').collect();
        if segments.len() <= 1 {
            return Ok(());
        }
        let mut collection = String::new();
        for segment in &segments[..segments.len() - 1] {
            if !collection.is_empty() {
                collection.push('/');
            }
            collection.push_str(segment);
            let url = self.collection_url(&collection);
            let response = self
                .mkcol_request(&url)?
                .send()
                .await
                .with_context(|| format!("Failed to MKCOL WebDAV collection: {}", url))?;
            let status = response.status();
            if !(status.is_success()
                || status == reqwest::StatusCode::METHOD_NOT_ALLOWED
                || status == reqwest::StatusCode::MOVED_PERMANENTLY)
            {
                anyhow::bail!("WebDAV MKCOL failed with status {} for {}", status, url);
            }
        }
        Ok(())
    }

    /// Convert a WebDAV href into a path relative to the server base URL.
    fn href_to_relative(&self, href: &str) -> Option<String> {
        let path = if href.contains("://") {
            reqwest::Url::parse(href).ok()?.path().to_string()
        } else {
            href.split(['?', '#']).next().unwrap_or(href).to_string()
        };
        let decoded = urlencoding::decode(&path).ok()?.into_owned();
        let relative = if self.base_path.is_empty() {
            decoded.as_str()
        } else if decoded == self.base_path {
            ""
        } else {
            let rest = decoded.strip_prefix(&self.base_path)?;
            rest.strip_prefix('/').unwrap_or(rest)
        };
        let relative = relative.trim_matches('/');
        if relative.is_empty() {
            None
        } else {
            Some(relative.to_string())
        }
    }
}

/// A single entry from a WebDAV multistatus response.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct DavEntry {
    pub href: String,
    pub is_collection: bool,
}

/// Parse the XML body of a WebDAV `207 Multi-Status` response.
pub(crate) fn parse_multistatus(xml: &str) -> Result<Vec<DavEntry>> {
    let mut reader = Reader::from_str(xml);
    reader.config_mut().trim_text(true);

    let mut entries = Vec::new();
    let mut current: Option<DavEntry> = None;
    let mut in_href = false;

    loop {
        match reader.read_event() {
            Ok(Event::Start(start)) => match start.local_name().as_ref() {
                b"response" => {
                    current = Some(DavEntry {
                        href: String::new(),
                        is_collection: false,
                    });
                }
                b"href" if current.is_some() => in_href = true,
                b"collection" => {
                    if let Some(entry) = current.as_mut() {
                        entry.is_collection = true;
                    }
                }
                _ => {}
            },
            Ok(Event::Empty(start)) => {
                if start.local_name().as_ref() == b"collection" {
                    if let Some(entry) = current.as_mut() {
                        entry.is_collection = true;
                    }
                }
            }
            Ok(Event::Text(text)) => {
                if in_href {
                    if let Some(entry) = current.as_mut() {
                        let decoded = text.decode().context("Failed to decode WebDAV XML text")?;
                        entry.href.push_str(decoded.as_ref());
                    }
                }
            }
            Ok(Event::GeneralRef(reference)) => {
                if in_href {
                    if let Some(entry) = current.as_mut() {
                        let name = reference
                            .decode()
                            .context("Failed to decode WebDAV XML entity")?;
                        let raw = format!("&{};", name);
                        let unescaped = quick_xml::escape::unescape(&raw)
                            .context("Failed to unescape WebDAV XML entity")?;
                        entry.href.push_str(unescaped.as_ref());
                    }
                }
            }
            Ok(Event::CData(data)) => {
                if in_href {
                    if let Some(entry) = current.as_mut() {
                        let decoded = data.decode().context("Failed to decode WebDAV XML CDATA")?;
                        entry.href.push_str(decoded.as_ref());
                    }
                }
            }
            Ok(Event::End(end)) => match end.local_name().as_ref() {
                b"href" => in_href = false,
                b"response" => {
                    if let Some(entry) = current.take() {
                        if !entry.href.trim().is_empty() {
                            entries.push(entry);
                        }
                    }
                }
                _ => {}
            },
            Ok(Event::Eof) => break,
            Ok(_) => {}
            Err(error) => {
                anyhow::bail!("Failed to parse WebDAV multistatus XML: {}", error);
            }
        }
    }

    Ok(entries)
}

#[async_trait]
impl Backend for WebDavBackend {
    async fn test(&self) -> Result<()> {
        let url = self.collection_url("");
        let response = self
            .propfind_request(&url, "0")?
            .send()
            .await
            .with_context(|| format!("WebDAV connectivity test failed for {}", url))?;

        let status = response.status();
        if !status.is_success() {
            if status == reqwest::StatusCode::UNAUTHORIZED
                || status == reqwest::StatusCode::FORBIDDEN
            {
                anyhow::bail!("WebDAV authentication failed with status {}", status);
            }
            anyhow::bail!("WebDAV server returned status {}", status);
        }
        Ok(())
    }

    async fn put(&self, path: &str, data: &[u8]) -> Result<()> {
        self.ensure_parent_collections(path).await?;
        let url = self.url_for(path);
        let response = self
            .apply_auth(self.client.put(&url))
            .header("Content-Type", "application/octet-stream")
            .body(data.to_vec())
            .send()
            .await
            .with_context(|| format!("Failed to PUT to WebDAV: {}", url))?;

        if !response.status().is_success() {
            anyhow::bail!(
                "WebDAV PUT failed with status {} for {}",
                response.status(),
                url
            );
        }
        Ok(())
    }

    async fn get(&self, path: &str) -> Result<Vec<u8>> {
        let url = self.url_for(path);
        let response = self
            .apply_auth(self.client.get(&url))
            .send()
            .await
            .with_context(|| format!("Failed to GET from WebDAV: {}", url))?;

        if response.status() == reqwest::StatusCode::NOT_FOUND {
            anyhow::bail!("WebDAV object not found: {}", path);
        }
        if !response.status().is_success() {
            anyhow::bail!(
                "WebDAV GET failed with status {} for {}",
                response.status(),
                url
            );
        }

        response
            .bytes()
            .await
            .with_context(|| format!("Failed to read response body from {}", url))
            .map(|body| body.to_vec())
    }

    async fn exists(&self, path: &str) -> Result<bool> {
        let url = self.url_for(path);
        let response = self
            .apply_auth(self.client.head(&url))
            .send()
            .await
            .with_context(|| format!("Failed to HEAD WebDAV object: {}", url))?;

        let status = response.status();
        if status.is_success() {
            return Ok(true);
        }
        if status == reqwest::StatusCode::NOT_FOUND {
            return Ok(false);
        }
        if status == reqwest::StatusCode::METHOD_NOT_ALLOWED {
            let response = self
                .propfind_request(&url, "0")?
                .send()
                .await
                .with_context(|| format!("Failed to PROPFIND WebDAV object: {}", url))?;
            let status = response.status();
            if status.is_success() {
                return Ok(true);
            }
            if status == reqwest::StatusCode::NOT_FOUND {
                return Ok(false);
            }
            anyhow::bail!("WebDAV PROPFIND failed with status {} for {}", status, url);
        }
        anyhow::bail!("WebDAV HEAD failed with status {} for {}", status, url);
    }

    async fn list(&self, prefix: &str) -> Result<Vec<String>> {
        let trimmed_prefix = prefix.trim_matches('/');
        let mut queue: VecDeque<String> = VecDeque::new();
        queue.push_back(trimmed_prefix.to_string());
        let mut visited: HashSet<String> = HashSet::new();
        let mut results: Vec<String> = Vec::new();
        let mut first = true;

        while let Some(collection) = queue.pop_front() {
            if !visited.insert(collection.clone()) {
                continue;
            }
            let url = self.collection_url(&collection);
            let response = self
                .propfind_request(&url, "1")?
                .send()
                .await
                .with_context(|| format!("Failed to PROPFIND WebDAV: {}", url))?;

            let status = response.status();
            if status == reqwest::StatusCode::NOT_FOUND {
                if first {
                    return Ok(Vec::new());
                }
                continue;
            }
            if !status.is_success() {
                anyhow::bail!("WebDAV PROPFIND failed with status {} for {}", status, url);
            }
            first = false;

            let body = response
                .text()
                .await
                .with_context(|| format!("Failed to read PROPFIND response from {}", url))?;
            let entries = parse_multistatus(&body)?;

            for entry in entries {
                let Some(relative) = self.href_to_relative(&entry.href) else {
                    continue;
                };
                if entry.is_collection {
                    if relative != collection {
                        queue.push_back(relative);
                    }
                } else {
                    results.push(relative);
                }
            }
        }

        results.sort();
        results.dedup();
        Ok(results)
    }

    async fn delete(&self, path: &str) -> Result<()> {
        let url = self.url_for(path);
        let response = self
            .apply_auth(self.client.delete(&url))
            .send()
            .await
            .with_context(|| format!("Failed to DELETE from WebDAV: {}", url))?;

        if !response.status().is_success() && response.status().as_u16() != 404 {
            anyhow::bail!(
                "WebDAV DELETE failed with status {} for {}",
                response.status(),
                url
            );
        }
        Ok(())
    }

    fn name(&self) -> &str {
        "webdav"
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;
    use std::sync::{Arc, Mutex};
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener;

    #[test]
    fn test_webdav_url_for() {
        let backend = WebDavBackend::new(
            "https://dav.example.com/remote.php/dav".to_string(),
            None,
            None,
            None,
        )
        .unwrap();
        assert_eq!(
            backend.url_for("tabby/latest.enc"),
            "https://dav.example.com/remote.php/dav/tabby/latest.enc"
        );
    }

    #[test]
    fn test_webdav_url_for_trailing_slash() {
        let backend =
            WebDavBackend::new("https://dav.example.com/".to_string(), None, None, None).unwrap();
        assert_eq!(
            backend.url_for("tabby/latest.enc"),
            "https://dav.example.com/tabby/latest.enc"
        );
    }

    #[test]
    fn test_webdav_url_encodes_segments() {
        let backend =
            WebDavBackend::new("https://dav.example.com/dav".to_string(), None, None, None)
                .unwrap();
        assert_eq!(
            backend.url_for("my dir/a b#c.enc"),
            "https://dav.example.com/dav/my%20dir/a%20b%23c.enc"
        );
    }

    #[test]
    fn test_webdav_rejects_invalid_url() {
        assert!(WebDavBackend::new("not a url".to_string(), None, None, None).is_err());
        assert!(WebDavBackend::new("ftp://example.com".to_string(), None, None, None).is_err());
    }

    #[test]
    fn test_webdav_name() {
        let backend =
            WebDavBackend::new("https://dav.example.com".to_string(), None, None, None).unwrap();
        assert_eq!(backend.name(), "webdav");
    }

    #[test]
    fn test_parse_multistatus_with_namespaces() {
        let xml = r#"<?xml version="1.0" encoding="utf-8"?>
<D:multistatus xmlns:D="DAV:">
  <D:response>
    <D:href>/dav/tabby/</D:href>
    <D:propstat><D:prop><D:resourcetype><D:collection/></D:resourcetype></D:prop></D:propstat>
  </D:response>
  <D:response>
    <D:href>/dav/tabby/latest.enc</D:href>
    <D:propstat><D:prop><D:resourcetype/></D:prop></D:propstat>
  </D:response>
  <D:response>
    <D:href>/dav/tabby/my%20file.enc</D:href>
    <D:propstat><D:prop><D:resourcetype/></D:prop></D:propstat>
  </D:response>
</D:multistatus>"#;
        let entries = parse_multistatus(xml).unwrap();
        assert_eq!(entries.len(), 3);
        assert!(entries[0].is_collection);
        assert_eq!(entries[0].href, "/dav/tabby/");
        assert!(!entries[1].is_collection);
        assert_eq!(entries[1].href, "/dav/tabby/latest.enc");
        assert_eq!(entries[2].href, "/dav/tabby/my%20file.enc");
    }

    #[test]
    fn test_parse_multistatus_unescapes_entities() {
        let xml = r#"<multistatus xmlns="DAV:">
  <response><href>/dav/a&amp;b.enc</href><propstat><prop><resourcetype/></prop></propstat></response>
</multistatus>"#;
        let entries = parse_multistatus(xml).unwrap();
        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0].href, "/dav/a&b.enc");
        assert!(!entries[0].is_collection);
    }

    #[test]
    fn test_href_to_relative() {
        let backend = WebDavBackend::new(
            "https://dav.example.com/remote.php/dav".to_string(),
            None,
            None,
            None,
        )
        .unwrap();
        assert_eq!(
            backend.href_to_relative("/remote.php/dav/tabby/latest.enc"),
            Some("tabby/latest.enc".to_string())
        );
        assert_eq!(
            backend.href_to_relative("/remote.php/dav/tabby/my%20file.enc"),
            Some("tabby/my file.enc".to_string())
        );
        assert_eq!(
            backend.href_to_relative("https://dav.example.com/remote.php/dav/tabby/a.enc"),
            Some("tabby/a.enc".to_string())
        );
        assert_eq!(backend.href_to_relative("/remote.php/dav/"), None);
        assert_eq!(backend.href_to_relative("/other/place.enc"), None);
    }

    #[tokio::test]
    async fn test_webdav_test_fails_without_server() {
        let backend =
            WebDavBackend::new("http://127.0.0.1:1".to_string(), None, None, None).unwrap();
        assert!(backend.test().await.is_err());
    }

    #[derive(Default)]
    struct MockState {
        objects: HashMap<String, Vec<u8>>,
        collections: HashSet<String>,
    }

    struct MockServer {
        base_url: String,
        state: Arc<Mutex<MockState>>,
    }

    impl MockServer {
        async fn start(base_path: &str, expected_auth: Option<String>) -> Self {
            let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
            let addr = listener.local_addr().unwrap();
            let state = Arc::new(Mutex::new(MockState::default()));
            let state_for_task = state.clone();
            let base_path = base_path.trim_end_matches('/').to_string();
            let base_url = format!("http://{}{}", addr, base_path);
            tokio::spawn(async move {
                loop {
                    let Ok((mut stream, _)) = listener.accept().await else {
                        break;
                    };
                    let state = state_for_task.clone();
                    let base_path = base_path.clone();
                    let expected_auth = expected_auth.clone();
                    tokio::spawn(async move {
                        let response =
                            handle_mock_request(&mut stream, &state, &base_path, expected_auth)
                                .await;
                        let _ = stream.write_all(response.as_bytes()).await;
                        let _ = stream.shutdown().await;
                    });
                }
            });
            Self { base_url, state }
        }
    }

    fn status_line(code: u16) -> &'static str {
        match code {
            200 => "200 OK",
            201 => "201 Created",
            204 => "204 No Content",
            207 => "207 Multi-Status",
            401 => "401 Unauthorized",
            404 => "404 Not Found",
            405 => "405 Method Not Allowed",
            409 => "409 Conflict",
            _ => "500 Internal Server Error",
        }
    }

    fn http_response(code: u16, body: &str) -> String {
        format!(
            "HTTP/1.1 {}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
            status_line(code),
            body.len(),
            body
        )
    }

    fn base64(input: &str) -> String {
        const TABLE: &[u8; 64] =
            b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
        let bytes = input.as_bytes();
        let mut output = String::new();
        for chunk in bytes.chunks(3) {
            let b0 = chunk[0] as u32;
            let b1 = *chunk.get(1).unwrap_or(&0) as u32;
            let b2 = *chunk.get(2).unwrap_or(&0) as u32;
            output.push(TABLE[((b0 >> 2) & 0x3f) as usize] as char);
            output.push(TABLE[(((b0 << 4) | (b1 >> 4)) & 0x3f) as usize] as char);
            if chunk.len() > 1 {
                output.push(TABLE[(((b1 << 2) | (b2 >> 6)) & 0x3f) as usize] as char);
            } else {
                output.push('=');
            }
            if chunk.len() > 2 {
                output.push(TABLE[(b2 & 0x3f) as usize] as char);
            } else {
                output.push('=');
            }
        }
        output
    }

    fn encode_path(path: &str) -> String {
        path.split('/')
            .map(urlencoding::encode)
            .collect::<Vec<_>>()
            .join("/")
    }

    async fn handle_mock_request(
        stream: &mut tokio::net::TcpStream,
        state: &Arc<Mutex<MockState>>,
        base_path: &str,
        expected_auth: Option<String>,
    ) -> String {
        let mut buffer = Vec::new();
        let mut temp = [0u8; 4096];
        let header_end = loop {
            let read = stream.read(&mut temp).await.unwrap_or(0);
            if read == 0 {
                return http_response(400, "");
            }
            buffer.extend_from_slice(&temp[..read]);
            if let Some(pos) = buffer.windows(4).position(|window| window == b"\r\n\r\n") {
                break pos;
            }
        };
        let head = String::from_utf8_lossy(&buffer[..header_end]).to_string();
        let mut lines = head.lines();
        let request_line = lines.next().unwrap_or_default();
        let mut parts = request_line.split_whitespace();
        let method = parts.next().unwrap_or_default().to_string();
        let target = parts.next().unwrap_or_default().to_string();

        let mut headers = HashMap::new();
        for line in lines {
            if let Some((name, value)) = line.split_once(':') {
                headers.insert(name.trim().to_lowercase(), value.trim().to_string());
            }
        }

        if let Some(expected) = expected_auth {
            if headers.get("authorization").map(String::as_str) != Some(expected.as_str()) {
                return http_response(401, "");
            }
        }

        let content_length = headers
            .get("content-length")
            .and_then(|value| value.parse::<usize>().ok())
            .unwrap_or(0);
        let mut body = buffer[header_end + 4..].to_vec();
        while body.len() < content_length {
            let read = stream.read(&mut temp).await.unwrap_or(0);
            if read == 0 {
                break;
            }
            body.extend_from_slice(&temp[..read]);
        }
        body.truncate(content_length);

        let decoded_target = urlencoding::decode(&target)
            .map(|value| value.into_owned())
            .unwrap_or_else(|_| target.clone());
        let storage_path = if base_path.is_empty() {
            decoded_target.clone()
        } else {
            decoded_target
                .strip_prefix(base_path)
                .unwrap_or(&decoded_target)
                .to_string()
        };
        let key = storage_path.trim_matches('/').to_string();
        let depth = headers
            .get("depth")
            .cloned()
            .unwrap_or_else(|| "1".to_string());

        match method.as_str() {
            "PROPFIND" => {
                let mut state = state.lock().unwrap();
                let collection_exists = key.is_empty()
                    || state.collections.contains(&key)
                    || state
                        .objects
                        .keys()
                        .any(|object| object.starts_with(&format!("{}/", key)));
                if !collection_exists {
                    return http_response(404, "");
                }
                if !key.is_empty() {
                    state.collections.insert(key.clone());
                }
                let mut xml = String::from(
                    "<?xml version=\"1.0\" encoding=\"utf-8\"?><D:multistatus xmlns:D=\"DAV:\">",
                );
                let prefix = if base_path.is_empty() {
                    String::new()
                } else {
                    base_path.to_string()
                };
                let self_href = if key.is_empty() {
                    format!("{}/", prefix)
                } else {
                    format!("{}/{}/", prefix, encode_path(&key))
                };
                xml.push_str(&format!(
                    "<D:response><D:href>{}</D:href><D:propstat><D:prop><D:resourcetype><D:collection/></D:resourcetype></D:prop></D:propstat></D:response>",
                    self_href
                ));
                if depth != "0" {
                    let mut children: Vec<(String, bool)> = Vec::new();
                    let prefix_with_slash = if key.is_empty() {
                        String::new()
                    } else {
                        format!("{}/", key)
                    };
                    for object in state.objects.keys() {
                        if let Some(rest) = object.strip_prefix(&prefix_with_slash) {
                            if let Some((dir, _)) = rest.split_once('/') {
                                children.push((format!("{}{}", prefix_with_slash, dir), true));
                            } else {
                                children.push((object.clone(), false));
                            }
                        }
                    }
                    for collection in &state.collections {
                        if let Some(rest) = collection.strip_prefix(&prefix_with_slash) {
                            if !rest.is_empty() && !rest.contains('/') {
                                children.push((collection.clone(), true));
                            }
                        }
                    }
                    children.sort();
                    children.dedup();
                    for (child, is_collection) in children {
                        let href = if base_path.is_empty() {
                            format!("/{}", encode_path(&child))
                        } else {
                            format!("{}/{}", base_path, encode_path(&child))
                        };
                        let href = if is_collection {
                            format!("{}/", href)
                        } else {
                            href
                        };
                        let resource_type = if is_collection { "<D:collection/>" } else { "" };
                        xml.push_str(&format!(
                            "<D:response><D:href>{}</D:href><D:propstat><D:prop><D:resourcetype>{}</D:resourcetype></D:prop></D:propstat></D:response>",
                            href, resource_type
                        ));
                    }
                }
                xml.push_str("</D:multistatus>");
                http_response(207, &xml)
            }
            "MKCOL" => {
                let mut state = state.lock().unwrap();
                if key.is_empty() || state.collections.contains(&key) {
                    return http_response(405, "");
                }
                let parent = match key.rsplit_once('/') {
                    Some((parent, _)) => parent,
                    None => "",
                };
                if !parent.is_empty() && !state.collections.contains(parent) {
                    return http_response(409, "");
                }
                state.collections.insert(key);
                http_response(201, "")
            }
            "PUT" => {
                let mut state = state.lock().unwrap();
                let parent = match key.rsplit_once('/') {
                    Some((parent, _)) => parent,
                    None => "",
                };
                if !parent.is_empty() && !state.collections.contains(parent) {
                    return http_response(409, "");
                }
                state.objects.insert(key, body);
                http_response(201, "")
            }
            "GET" => {
                let state = state.lock().unwrap();
                match state.objects.get(&key) {
                    Some(data) => {
                        let mut response = format!(
                            "HTTP/1.1 {}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                            status_line(200),
                            data.len()
                        )
                        .into_bytes();
                        response.extend_from_slice(data);
                        String::from_utf8_lossy(&response).into_owned()
                    }
                    None => http_response(404, ""),
                }
            }
            "HEAD" => {
                let state = state.lock().unwrap();
                match state.objects.get(&key) {
                    Some(data) => format!(
                        "HTTP/1.1 {}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                        status_line(200),
                        data.len()
                    ),
                    None => http_response(404, ""),
                }
            }
            "DELETE" => {
                let mut state = state.lock().unwrap();
                if state.objects.remove(&key).is_some() {
                    http_response(204, "")
                } else {
                    http_response(404, "")
                }
            }
            _ => http_response(405, ""),
        }
    }

    #[tokio::test]
    async fn test_webdav_mock_put_get_list_delete() {
        let server = MockServer::start("/dav", None).await;
        let backend = WebDavBackend::new(server.base_url.clone(), None, None, None).unwrap();

        backend.test().await.unwrap();
        assert!(!backend.exists("tabby/latest.enc").await.unwrap());
        assert!(backend.list("tabby").await.unwrap().is_empty());

        backend
            .put("tabby/latest.enc", b"encrypted-payload")
            .await
            .unwrap();
        backend
            .put("tabby/history/20261220T120000Z-dev.enc", b"history")
            .await
            .unwrap();
        backend
            .put("tabby/my dir/my file.enc", b"spaced")
            .await
            .unwrap();

        assert!(backend.exists("tabby/latest.enc").await.unwrap());
        assert_eq!(
            backend.get("tabby/latest.enc").await.unwrap(),
            b"encrypted-payload"
        );
        assert_eq!(
            backend.get("tabby/my dir/my file.enc").await.unwrap(),
            b"spaced"
        );
        assert!(backend.get("tabby/missing.enc").await.is_err());

        let mut listed = backend.list("tabby").await.unwrap();
        listed.sort();
        assert_eq!(
            listed,
            vec![
                "tabby/history/20261220T120000Z-dev.enc".to_string(),
                "tabby/latest.enc".to_string(),
                "tabby/my dir/my file.enc".to_string(),
            ]
        );

        backend.delete("tabby/latest.enc").await.unwrap();
        assert!(!backend.exists("tabby/latest.enc").await.unwrap());

        {
            let state = server.state.lock().unwrap();
            assert!(state.collections.contains("tabby"));
            assert!(state.collections.contains("tabby/history"));
            assert!(state.collections.contains("tabby/my dir"));
        }
    }

    #[tokio::test]
    async fn test_webdav_mock_basic_auth() {
        let expected = format!("Basic {}", base64("alice:secret"));
        let server = MockServer::start("/dav", Some(expected)).await;

        let bad = WebDavBackend::new(
            server.base_url.clone(),
            Some("alice".to_string()),
            Some("wrong".to_string()),
            None,
        )
        .unwrap();
        let error = bad.test().await.unwrap_err().to_string();
        assert!(error.contains("401") || error.contains("authentication"));

        let good = WebDavBackend::new(
            server.base_url.clone(),
            Some("alice".to_string()),
            Some("secret".to_string()),
            None,
        )
        .unwrap();
        good.test().await.unwrap();
        good.put("ns/a.enc", b"data").await.unwrap();
        assert_eq!(good.get("ns/a.enc").await.unwrap(), b"data");
    }

    #[tokio::test]
    async fn test_webdav_mock_bearer_auth() {
        let server = MockServer::start("/dav", Some("Bearer token-123".to_string())).await;
        let backend = WebDavBackend::new(
            server.base_url.clone(),
            None,
            None,
            Some("token-123".to_string()),
        )
        .unwrap();
        backend.test().await.unwrap();
        backend.put("ns/a.enc", b"data").await.unwrap();
        assert!(backend.exists("ns/a.enc").await.unwrap());
    }
}
