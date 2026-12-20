use anyhow::{Context, Result};
use async_trait::async_trait;

use crate::backend::Backend;

/// A WebDAV sync backend (FR-SY01).
///
/// Uses reqwest for HTTP operations against a WebDAV server.
pub struct WebDavBackend {
    client: reqwest::Client,
    base_url: String,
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
        let client = reqwest::Client::builder()
            .build()
            .context("Failed to build HTTP client")?;
        Ok(Self {
            client,
            base_url: base_url.trim_end_matches('/').to_string(),
            username,
            password,
            bearer_token,
        })
    }

    fn url_for(&self, path: &str) -> String {
        format!("{}/{}", self.base_url, path.trim_start_matches('/'))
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
}

#[async_trait]
impl Backend for WebDavBackend {
    async fn test(&self) -> Result<()> {
        // PROPFIND on the base URL to check connectivity + auth.
        let response = self
            .apply_auth(self.client.request(reqwest::Method::from_str("PROPFIND").unwrap(), &self.base_url))
            .header("Depth", "0")
            .send()
            .await
            .context("WebDAV connectivity test failed")?;

        if !response.status().is_success() {
            anyhow::bail!(
                "WebDAV server returned status {}",
                response.status()
            );
        }
        Ok(())
    }

    async fn put(&self, path: &str, data: &[u8]) -> Result<()> {
        let url = self.url_for(path);
        let response = self
            .apply_auth(self.client.put(&url))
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
            .map(|b| b.to_vec())
    }

    async fn list(&self, prefix: &str) -> Result<Vec<String>> {
        // WebDAV listing requires PROPFIND with Depth: 1 and XML parsing.
        // For now, return an empty list (full implementation pending XML parsing).
        let url = self.url_for(prefix);
        let response = self
            .apply_auth(
                self.client
                    .request(reqwest::Method::from_str("PROPFIND").unwrap(), &url),
            )
            .header("Depth", "1")
            .send()
            .await
            .with_context(|| format!("Failed to PROPFIND WebDAV: {}", url))?;

        if !response.status().is_success() {
            anyhow::bail!(
                "WebDAV PROPFIND failed with status {} for {}",
                response.status(),
                url
            );
        }

        // TODO: Parse the multistatus XML response to extract hrefs.
        // For now, return empty (the backend works for put/get/delete).
        Ok(Vec::new())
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

use std::str::FromStr;

#[cfg(test)]
mod tests {
    use super::*;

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
    fn test_webdav_name() {
        let backend =
            WebDavBackend::new("https://dav.example.com".to_string(), None, None, None).unwrap();
        assert_eq!(backend.name(), "webdav");
    }

    #[tokio::test]
    async fn test_webdav_test_fails_without_server() {
        let backend =
            WebDavBackend::new("http://127.0.0.1:1".to_string(), None, None, None).unwrap();
        // Should fail to connect (nothing listening on port 1).
        assert!(backend.test().await.is_err());
    }
}