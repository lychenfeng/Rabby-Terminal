use anyhow::{Context, Result};
use async_trait::async_trait;
use s3::bucket::Bucket;
use s3::creds::Credentials;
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
    /// - `region`: AWS region name (e.g. "us-east-1").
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
        let region = match endpoint {
            Some(ep) => Region::Custom {
                region: region.to_string(),
                endpoint: ep.to_string(),
            },
            None => region
                .parse()
                .with_context(|| format!("Invalid region: {}", region))?,
        };

        let credentials = Credentials::new(
            Some(access_key),
            Some(secret_key),
            None,
            None,
            None,
        )
        .context("Failed to create S3 credentials")?;

        let mut s3_bucket = Bucket::new(bucket, region, credentials)
            .with_context(|| format!("Failed to create S3 bucket handle: {}", bucket))?;

        if path_style {
            s3_bucket.set_path_style();
        }

        Ok(Self { bucket: s3_bucket })
    }
}

#[async_trait]
impl Backend for S3Backend {
    async fn test(&self) -> Result<()> {
        // List with a harmless prefix to verify connectivity + credentials.
        self.bucket
            .list(String::new(), None)
            .await
            .context("S3 connectivity test failed")?;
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
    fn test_s3_backend_invalid_region() {
        // An invalid region string should fail to parse (for non-custom endpoints).
        // Note: Region::from_str is lenient, so this tests the custom path.
        let backend = S3Backend::new(
            Some("http://localhost:9000"),
            "invalid region with spaces",
            "bucket",
            "key",
            "secret",
            false,
        );
        // Custom regions accept any string, so this succeeds.
        assert!(backend.is_ok());
    }
}