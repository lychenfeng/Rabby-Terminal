use anyhow::{Context, Result};
use async_trait::async_trait;
use s3::bucket::Bucket;
use s3::creds::Credentials;
use s3::error::S3Error;
use s3::region::Region;

use crate::backend::Backend;

/// An S3-compatible sync backend (FR-SY02).
///
/// Supports AWS S3, MinIO, Cloudflare R2, Backblaze B2, and other
/// S3-compatible object storage with custom endpoints.
pub struct S3Backend {
    bucket: Box<Bucket>,
}

impl S3Backend {
    /// Create a new S3 backend.
    ///
    /// - `endpoint`: custom endpoint URL (e.g. MinIO/R2/B2). None = AWS default.
    /// - `region`: AWS region name (e.g. "us-east-1", or "auto" for R2).
    /// - `bucket`: bucket name.
    /// - `access_key` / `secret_key`: credentials.
    /// - `path_style`: use path-style addressing (required for MinIO/some providers).
    pub fn new(
        endpoint: Option<&str>,
        region: &str,
        bucket: &str,
        access_key: &str,
        secret_key: &str,
        path_style: bool,
    ) -> Result<Self> {
        if bucket.trim().is_empty() {
            anyhow::bail!("S3 bucket name is required");
        }
        if region.trim().is_empty() {
            anyhow::bail!("S3 region is required");
        }
        if access_key.trim().is_empty() || secret_key.trim().is_empty() {
            anyhow::bail!("S3 access key and secret key are required");
        }

        let endpoint = endpoint
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .map(|value| value.trim_end_matches('/').to_string());
        if let Some(ref value) = endpoint {
            let parsed = reqwest::Url::parse(value)
                .with_context(|| format!("Invalid S3 endpoint URL: {}", value))?;
            if !matches!(parsed.scheme(), "http" | "https") {
                anyhow::bail!("S3 endpoint must use http:// or https://");
            }
        }

        let region = match endpoint {
            Some(ep) => Region::Custom {
                region: region.trim().to_string(),
                endpoint: ep,
            },
            None => region
                .trim()
                .parse()
                .with_context(|| format!("Invalid region: {}", region))?,
        };

        let credentials = Credentials::new(
            Some(access_key.trim()),
            Some(secret_key.trim()),
            None,
            None,
            None,
        )
        .context("Failed to create S3 credentials")?;

        let mut s3_bucket = Bucket::new(bucket.trim(), region, credentials)
            .with_context(|| format!("Failed to create S3 bucket handle: {}", bucket))?;

        if path_style {
            s3_bucket.set_path_style();
        }

        Ok(Self { bucket: s3_bucket })
    }
}

fn is_not_found(error: &S3Error) -> bool {
    match error {
        S3Error::HttpFailWithBody(status, _) => *status == 404,
        S3Error::HttpFail => true,
        _ => false,
    }
}

#[async_trait]
impl Backend for S3Backend {
    async fn test(&self) -> Result<()> {
        self.bucket.list(String::new(), None).await.context(
            "S3 connectivity test failed (check endpoint, region, bucket and credentials)",
        )?;
        Ok(())
    }

    async fn put(&self, path: &str, data: &[u8]) -> Result<()> {
        self.bucket
            .put_object(path, data)
            .await
            .with_context(|| format!("Failed to put object to S3: {}", path))?;
        Ok(())
    }

    async fn get(&self, path: &str) -> Result<Vec<u8>> {
        let response = self
            .bucket
            .get_object(path)
            .await
            .with_context(|| format!("Failed to get object from S3: {}", path))?;
        Ok(response.to_vec())
    }

    async fn exists(&self, path: &str) -> Result<bool> {
        match self.bucket.head_object(path).await {
            Ok((_, status)) if (200..300).contains(&status) => Ok(true),
            Ok((_, 404)) => Ok(false),
            Ok((_, status)) => anyhow::bail!("S3 HEAD failed with status {} for {}", status, path),
            Err(error) if is_not_found(&error) => Ok(false),
            Err(error) => Err(error).with_context(|| format!("Failed to HEAD S3 object: {}", path)),
        }
    }

    async fn list(&self, prefix: &str) -> Result<Vec<String>> {
        let results = self
            .bucket
            .list(prefix.to_string(), None)
            .await
            .with_context(|| format!("Failed to list S3 objects with prefix: {}", prefix))?;

        let mut keys = Vec::new();
        for result in results {
            for object in result.contents {
                keys.push(object.key);
            }
        }
        keys.sort();
        keys.dedup();
        Ok(keys)
    }

    async fn delete(&self, path: &str) -> Result<()> {
        self.bucket
            .delete_object(path)
            .await
            .with_context(|| format!("Failed to delete object from S3: {}", path))?;
        Ok(())
    }

    fn name(&self) -> &str {
        "s3"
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
    fn test_s3_backend_creation() {
        // Creation should succeed without network access (lazy connection).
        let backend = S3Backend::new(
            None,
            "us-east-1",
            "test-bucket",
            "AKIAIOSFODNN7EXAMPLE",
            "wJalrXUtnFEMI/K7MDENG/bPxRfiCYEXAMPLEKEY",
            false,
        );
        assert!(backend.is_ok());
        let backend = backend.unwrap();
        assert_eq!(backend.name(), "s3");
    }

    #[test]
    fn test_s3_backend_custom_endpoint() {
        let backend = S3Backend::new(
            Some("http://localhost:9000"),
            "us-east-1",
            "test-bucket",
            "minioadmin",
            "minioadmin",
            true,
        );
        assert!(backend.is_ok());
    }

    #[test]
    fn test_s3_backend_validates_endpoint() {
        assert!(S3Backend::new(
            Some("localhost:9000"),
            "us-east-1",
            "bucket",
            "key",
            "secret",
            true,
        )
        .is_err());
        assert!(S3Backend::new(
            Some("ftp://localhost:9000"),
            "us-east-1",
            "bucket",
            "key",
            "secret",
            true,
        )
        .is_err());
    }

    #[test]
    fn test_s3_backend_validates_required_fields() {
        assert!(S3Backend::new(
            Some("http://localhost:9000"),
            "us-east-1",
            "",
            "key",
            "secret",
            true,
        )
        .is_err());
        assert!(S3Backend::new(
            Some("http://localhost:9000"),
            "us-east-1",
            "bucket",
            "",
            "secret",
            true,
        )
        .is_err());
        assert!(S3Backend::new(
            Some("http://localhost:9000"),
            "us-east-1",
            "bucket",
            "key",
            "",
            true,
        )
        .is_err());
    }

    #[test]
    fn test_s3_backend_invalid_region() {
        // Custom endpoints accept any non-empty region string.
        let backend = S3Backend::new(
            Some("http://localhost:9000"),
            "invalid region with spaces",
            "bucket",
            "key",
            "secret",
            false,
        );
        assert!(backend.is_ok());
    }

    struct MockS3 {
        endpoint: String,
    }

    impl MockS3 {
        async fn start() -> Self {
            let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
            let addr = listener.local_addr().unwrap();
            let objects = Arc::new(Mutex::new(HashMap::new()));
            let objects_for_task = objects.clone();
            tokio::spawn(async move {
                loop {
                    let Ok((mut stream, _)) = listener.accept().await else {
                        break;
                    };
                    let objects = objects_for_task.clone();
                    tokio::spawn(async move {
                        let response = handle_request(&mut stream, objects).await;
                        let _ = stream.write_all(&response).await;
                        let _ = stream.shutdown().await;
                    });
                }
            });
            Self {
                endpoint: format!("http://{}", addr),
            }
        }
    }

    fn decode_target(target: &str) -> String {
        urlencoding::decode(target)
            .map(|value| value.into_owned())
            .unwrap_or_else(|_| target.to_string())
    }

    async fn handle_request(
        stream: &mut tokio::net::TcpStream,
        objects: Arc<Mutex<HashMap<String, Vec<u8>>>>,
    ) -> Vec<u8> {
        let mut buffer = Vec::new();
        let mut temp = [0u8; 4096];
        let header_end = loop {
            let read = stream.read(&mut temp).await.unwrap_or(0);
            if read == 0 {
                return b"HTTP/1.1 400 Bad Request\r\nContent-Length: 0\r\n\r\n".to_vec();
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
        let content_length = headers
            .get("content-length")
            .and_then(|value| value.parse::<usize>().ok())
            .unwrap_or(0);
        if headers
            .get("transfer-encoding")
            .map(|value| value.to_lowercase().contains("chunked"))
            .unwrap_or(false)
        {
            // Read chunked body until the terminating chunk.
            loop {
                if buffer[header_end + 4..]
                    .windows(5)
                    .any(|window| window == b"0\r\n\r\n")
                {
                    break;
                }
                let read = stream.read(&mut temp).await.unwrap_or(0);
                if read == 0 {
                    break;
                }
                buffer.extend_from_slice(&temp[..read]);
            }
        }
        let mut body = buffer[header_end + 4..].to_vec();
        if content_length > 0 {
            while body.len() < content_length {
                let read = stream.read(&mut temp).await.unwrap_or(0);
                if read == 0 {
                    break;
                }
                body.extend_from_slice(&temp[..read]);
            }
            body.truncate(content_length);
        }

        let (path_part, query_part) = target
            .split_once('?')
            .map(|(path, query)| (path, Some(query)))
            .unwrap_or((target.as_str(), None));
        let decoded_path = decode_target(path_part);
        // Path-style request: /<bucket>/<key>
        let key = decoded_path
            .trim_start_matches('/')
            .split_once('/')
            .map(|(_, key)| key.to_string())
            .unwrap_or_default();

        match method.as_str() {
            "PUT" => {
                objects.lock().unwrap().insert(key, body);
                b"HTTP/1.1 200 OK\r\nContent-Length: 0\r\nConnection: close\r\n\r\n".to_vec()
            }
            "GET" if query_part.unwrap_or_default().contains("list-type=2") => {
                let prefix = query_part
                    .unwrap_or_default()
                    .split('&')
                    .find_map(|pair| pair.strip_prefix("prefix="))
                    .map(decode_target)
                    .unwrap_or_default();
                let objects = objects.lock().unwrap();
                let mut keys: Vec<&String> = objects
                    .keys()
                    .filter(|key| key.starts_with(&prefix))
                    .collect();
                keys.sort();
                let mut xml = String::from(
                    "<?xml version=\"1.0\" encoding=\"UTF-8\"?><ListBucketResult xmlns=\"http://s3.amazonaws.com/doc/2006-03-01/\">",
                );
                xml.push_str("<Name>bucket</Name><Prefix>");
                xml.push_str(&prefix);
                xml.push_str("</Prefix><KeyCount>");
                xml.push_str(&keys.len().to_string());
                xml.push_str("</KeyCount><MaxKeys>1000</MaxKeys><IsTruncated>false</IsTruncated>");
                for key in keys {
                    xml.push_str(&format!(
                        "<Contents><Key>{}</Key><LastModified>2026-12-20T00:00:00.000Z</LastModified><Size>{}</Size></Contents>",
                        key,
                        objects.get(key).map(Vec::len).unwrap_or(0)
                    ));
                }
                xml.push_str("</ListBucketResult>");
                format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: application/xml\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                    xml.len(),
                    xml
                )
                .into_bytes()
            }
            "GET" => match objects.lock().unwrap().get(&key).cloned() {
                Some(data) => {
                    let mut response = format!(
                        "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                        data.len()
                    )
                    .into_bytes();
                    response.extend_from_slice(&data);
                    response
                }
                None => b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
                    .to_vec(),
            },
            "HEAD" => match objects.lock().unwrap().get(&key) {
                Some(data) => format!(
                    "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                    data.len()
                )
                .into_bytes(),
                None => b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
                    .to_vec(),
            },
            "DELETE" => {
                objects.lock().unwrap().remove(&key);
                b"HTTP/1.1 204 No Content\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
                    .to_vec()
            }
            _ => {
                b"HTTP/1.1 405 Method Not Allowed\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
                    .to_vec()
            }
        }
    }

    #[tokio::test]
    async fn test_s3_mock_put_get_list_exists_delete() {
        let server = MockS3::start().await;
        let backend = S3Backend::new(
            Some(&server.endpoint),
            "us-east-1",
            "bucket",
            "access",
            "secret",
            true,
        )
        .unwrap();

        backend.test().await.unwrap();
        assert!(!backend.exists("ns/latest.enc").await.unwrap());
        assert!(backend.list("ns").await.unwrap().is_empty());

        backend.put("ns/latest.enc", b"payload").await.unwrap();
        backend
            .put("ns/history/20261220T120000Z-dev.enc", b"hist")
            .await
            .unwrap();

        assert!(backend.exists("ns/latest.enc").await.unwrap());
        assert_eq!(backend.get("ns/latest.enc").await.unwrap(), b"payload");
        assert_eq!(
            backend.list("ns").await.unwrap(),
            vec![
                "ns/history/20261220T120000Z-dev.enc".to_string(),
                "ns/latest.enc".to_string(),
            ]
        );

        backend.delete("ns/latest.enc").await.unwrap();
        assert!(!backend.exists("ns/latest.enc").await.unwrap());
    }
}
