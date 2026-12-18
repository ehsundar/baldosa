//! S3-compatible object storage: MinIO locally, Cloudflare R2 in production (`media/docs/media-pipeline.md` §1,
//! `tiles/docs/published-content.md` §2).
//!
//! [`ObjectStore`] is the small surface the publisher and seed need. [`S3Bucket`] implements it with
//! `aws-sdk-s3` (custom endpoint, path-style addressing, presigned `PUT` for uploads); [`MemoryStore`]
//! implements it in memory for tests.

use std::{
    collections::BTreeMap,
    future::Future,
    sync::{Arc, Mutex},
    time::Duration,
};

use aws_sdk_s3::{
    Client,
    config::{
        BehaviorVersion, Credentials, Region, RequestChecksumCalculation,
        ResponseChecksumValidation, timeout::TimeoutConfig,
    },
    presigning::PresigningConfig,
    primitives::ByteStream,
    types::{Delete, ObjectIdentifier},
};

use time::OffsetDateTime;

use crate::StorageConfig;

/// `Content-Type` of published JSON documents.
pub const JSON: &str = "application/json";
/// `Content-Type` of image variants.
pub const WEBP: &str = "image/webp";
/// `Cache-Control` of `world.json`, the only mutable public object (`tiles/docs/published-content.md` §2).
pub const CACHE_MUTABLE: &str = "public, max-age=10";
/// `Cache-Control` of every versioned public object (chunks, tile documents, image variants).
pub const CACHE_IMMUTABLE: &str = "public, max-age=31536000, immutable";

/// S3 `DeleteObjects` accepts at most this many keys per request (protocol limit, not a policy cap).
const DELETE_BATCH: usize = 1_000;

#[derive(Debug, thiserror::Error)]
pub enum StorageError {
    #[error("object storage request failed: {0}")]
    Request(String),
}

impl StorageError {
    fn from_sdk(err: impl std::error::Error) -> Self {
        // `DisplayErrorContext` includes the whole source chain (HTTP status, S3 error code).
        Self::Request(aws_sdk_s3::error::DisplayErrorContext(err).to_string())
    }
}

/// Metadata of a stored object (from `HEAD`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ObjectMeta {
    pub size: u64,
    pub content_type: Option<String>,
    pub cache_control: Option<String>,
}

/// One bucket. Keys are bucket-relative (`world.json`, `c/0_-1/v42.json`, `i/{id}/64.webp`).
pub trait ObjectStore: Send + Sync {
    /// Writes (or overwrites) an object with exact `Content-Type` and `Cache-Control` headers.
    fn put(
        &self,
        key: &str,
        body: Vec<u8>,
        content_type: &str,
        cache_control: &str,
    ) -> impl Future<Output = Result<(), StorageError>> + Send;

    /// Reads an object; `None` if it does not exist.
    fn get(&self, key: &str) -> impl Future<Output = Result<Option<Vec<u8>>, StorageError>> + Send;

    /// Object metadata; `None` if it does not exist.
    fn head(
        &self,
        key: &str,
    ) -> impl Future<Output = Result<Option<ObjectMeta>, StorageError>> + Send;

    /// The first `len` bytes of an object (fewer if it is shorter); `None` if it does not exist.
    fn get_prefix(
        &self,
        key: &str,
        len: usize,
    ) -> impl Future<Output = Result<Option<Vec<u8>>, StorageError>> + Send;

    /// Copies an object within the bucket, keeping its headers.
    fn copy(&self, from: &str, to: &str) -> impl Future<Output = Result<(), StorageError>> + Send;

    /// Keys starting with `prefix` with their last-modified time, in lexicographic order.
    fn list_modified(
        &self,
        prefix: &str,
    ) -> impl Future<Output = Result<Vec<(String, OffsetDateTime)>, StorageError>> + Send;

    /// Deletes the given keys (missing keys are not an error).
    fn delete(&self, keys: &[String]) -> impl Future<Output = Result<(), StorageError>> + Send;

    /// Keys starting with `prefix`, in lexicographic order.
    fn list(&self, prefix: &str) -> impl Future<Output = Result<Vec<String>, StorageError>> + Send;

    /// Deletes every object under `prefix`; returns how many were deleted.
    fn delete_prefix(
        &self,
        prefix: &str,
    ) -> impl Future<Output = Result<usize, StorageError>> + Send {
        async move {
            let keys = self.list(prefix).await?;
            self.delete(&keys).await?;
            Ok(keys.len())
        }
    }
}

/// A presigned `PUT` (for direct uploads to the private bucket, M4).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PresignedPut {
    pub url: String,
    /// Headers the client must send with the `PUT` (name, value).
    pub headers: Vec<(String, String)>,
}

/// An S3 client configured from `[storage]`, shared by both buckets.
#[derive(Clone)]
pub struct Storage {
    client: Client,
    public_bucket: String,
    private_bucket: String,
}

impl Storage {
    pub fn new(config: &StorageConfig) -> Self {
        let credentials = Credentials::new(
            &config.access_key_id,
            &config.secret_access_key,
            None,
            None,
            "baldosa-config",
        );
        let s3 = aws_sdk_s3::Config::builder()
            .behavior_version(BehaviorVersion::latest())
            .region(Region::new(config.region.clone()))
            .endpoint_url(&config.endpoint)
            .force_path_style(config.force_path_style)
            .credentials_provider(credentials)
            // R2 and MinIO: only send/validate checksums where the S3 API requires them.
            .request_checksum_calculation(RequestChecksumCalculation::WhenRequired)
            .response_checksum_validation(ResponseChecksumValidation::WhenRequired)
            .timeout_config(
                TimeoutConfig::builder()
                    .operation_timeout(Duration::from_secs(config.request_timeout_secs))
                    .build(),
            )
            .build();
        Self {
            client: Client::from_conf(s3),
            public_bucket: config.public_bucket.clone(),
            private_bucket: config.private_bucket.clone(),
        }
    }

    /// `baldosa-public`: the published projection, served by the CDN.
    pub fn public(&self) -> S3Bucket {
        S3Bucket {
            client: self.client.clone(),
            bucket: self.public_bucket.clone(),
        }
    }

    /// `baldosa-private`: uploads and originals, never public.
    pub fn private(&self) -> S3Bucket {
        self.bucket(&self.private_bucket)
    }

    /// Any bucket by name (tests and tooling).
    pub fn bucket(&self, name: &str) -> S3Bucket {
        S3Bucket {
            client: self.client.clone(),
            bucket: name.to_owned(),
        }
    }

    /// Creates a bucket. Production buckets are provisioned by infrastructure; this is for tests
    /// against MinIO.
    pub async fn create_bucket(&self, name: &str) -> Result<S3Bucket, StorageError> {
        self.client
            .create_bucket()
            .bucket(name)
            .send()
            .await
            .map_err(StorageError::from_sdk)?;
        Ok(self.bucket(name))
    }

    /// Deletes every object in a bucket, then the bucket (tests).
    pub async fn delete_bucket(&self, name: &str) -> Result<(), StorageError> {
        self.bucket(name).delete_prefix("").await?;
        self.client
            .delete_bucket()
            .bucket(name)
            .send()
            .await
            .map_err(StorageError::from_sdk)?;
        Ok(())
    }
}

/// One S3 bucket.
#[derive(Clone)]
pub struct S3Bucket {
    client: Client,
    bucket: String,
}

impl S3Bucket {
    pub fn name(&self) -> &str {
        &self.bucket
    }

    /// A presigned `PUT` for `key`, bound to `content_type` (and to `content_length` when given: the
    /// signature then covers `Content-Length`), valid for `expires_in`.
    pub async fn presign_put(
        &self,
        key: &str,
        content_type: &str,
        content_length: Option<u64>,
        expires_in: Duration,
    ) -> Result<PresignedPut, StorageError> {
        let presigning =
            PresigningConfig::expires_in(expires_in).map_err(StorageError::from_sdk)?;
        let mut put = self
            .client
            .put_object()
            .bucket(&self.bucket)
            .key(key)
            .content_type(content_type);
        if let Some(len) = content_length {
            put = put.content_length(
                i64::try_from(len).map_err(|e| StorageError::Request(e.to_string()))?,
            );
        }
        let request = put
            .presigned(presigning)
            .await
            .map_err(StorageError::from_sdk)?;
        Ok(PresignedPut {
            url: request.uri().to_owned(),
            headers: request
                .headers()
                .map(|(k, v)| (k.to_owned(), v.to_owned()))
                .collect(),
        })
    }
}

impl S3Bucket {
    /// A presigned `GET` for `key`, valid for `expires_in` (the owner's original, for re-cropping).
    pub async fn presign_get(
        &self,
        key: &str,
        expires_in: Duration,
    ) -> Result<String, StorageError> {
        let presigning =
            PresigningConfig::expires_in(expires_in).map_err(StorageError::from_sdk)?;
        let request = self
            .client
            .get_object()
            .bucket(&self.bucket)
            .key(key)
            .presigned(presigning)
            .await
            .map_err(StorageError::from_sdk)?;
        Ok(request.uri().to_owned())
    }
}

impl ObjectStore for S3Bucket {
    async fn put(
        &self,
        key: &str,
        body: Vec<u8>,
        content_type: &str,
        cache_control: &str,
    ) -> Result<(), StorageError> {
        self.client
            .put_object()
            .bucket(&self.bucket)
            .key(key)
            .content_type(content_type)
            .cache_control(cache_control)
            .body(ByteStream::from(body))
            .send()
            .await
            .map_err(StorageError::from_sdk)?;
        Ok(())
    }

    async fn get(&self, key: &str) -> Result<Option<Vec<u8>>, StorageError> {
        let out = match self
            .client
            .get_object()
            .bucket(&self.bucket)
            .key(key)
            .send()
            .await
        {
            Ok(out) => out,
            Err(err) if err.as_service_error().is_some_and(|e| e.is_no_such_key()) => {
                return Ok(None);
            }
            Err(err) => return Err(StorageError::from_sdk(err)),
        };
        let bytes = out
            .body
            .collect()
            .await
            .map_err(StorageError::from_sdk)?
            .into_bytes();
        Ok(Some(bytes.to_vec()))
    }

    async fn get_prefix(&self, key: &str, len: usize) -> Result<Option<Vec<u8>>, StorageError> {
        if len == 0 {
            return Ok(self.head(key).await?.map(|_| Vec::new()));
        }
        let out = match self
            .client
            .get_object()
            .bucket(&self.bucket)
            .key(key)
            .range(format!("bytes=0-{}", len - 1))
            .send()
            .await
        {
            Ok(out) => out,
            Err(err) if err.as_service_error().is_some_and(|e| e.is_no_such_key()) => {
                return Ok(None);
            }
            Err(err) => return Err(StorageError::from_sdk(err)),
        };
        let bytes = out
            .body
            .collect()
            .await
            .map_err(StorageError::from_sdk)?
            .into_bytes();
        Ok(Some(bytes.iter().take(len).copied().collect()))
    }

    async fn copy(&self, from: &str, to: &str) -> Result<(), StorageError> {
        self.client
            .copy_object()
            .bucket(&self.bucket)
            .key(to)
            .copy_source(format!("{}/{from}", self.bucket))
            .send()
            .await
            .map_err(StorageError::from_sdk)?;
        Ok(())
    }

    async fn list_modified(
        &self,
        prefix: &str,
    ) -> Result<Vec<(String, OffsetDateTime)>, StorageError> {
        let mut out = Vec::new();
        let mut pages = self
            .client
            .list_objects_v2()
            .bucket(&self.bucket)
            .prefix(prefix)
            .into_paginator()
            .send();
        while let Some(page) = pages.next().await {
            let page = page.map_err(StorageError::from_sdk)?;
            for o in page.contents() {
                let (Some(key), Some(modified)) = (o.key(), o.last_modified()) else {
                    continue;
                };
                let at = OffsetDateTime::from_unix_timestamp(modified.secs())
                    .map_err(|e| StorageError::Request(e.to_string()))?;
                out.push((key.to_owned(), at));
            }
        }
        out.sort();
        Ok(out)
    }

    async fn head(&self, key: &str) -> Result<Option<ObjectMeta>, StorageError> {
        match self
            .client
            .head_object()
            .bucket(&self.bucket)
            .key(key)
            .send()
            .await
        {
            Ok(out) => Ok(Some(ObjectMeta {
                size: out
                    .content_length
                    .and_then(|n| u64::try_from(n).ok())
                    .unwrap_or_default(),
                content_type: out.content_type,
                cache_control: out.cache_control,
            })),
            Err(err) if err.as_service_error().is_some_and(|e| e.is_not_found()) => Ok(None),
            Err(err) => Err(StorageError::from_sdk(err)),
        }
    }

    async fn delete(&self, keys: &[String]) -> Result<(), StorageError> {
        for batch in keys.chunks(DELETE_BATCH) {
            let objects = batch
                .iter()
                .map(|k| ObjectIdentifier::builder().key(k).build())
                .collect::<Result<Vec<_>, _>>()
                .map_err(StorageError::from_sdk)?;
            let delete = Delete::builder()
                .set_objects(Some(objects))
                .quiet(true)
                .build()
                .map_err(StorageError::from_sdk)?;
            let out = self
                .client
                .delete_objects()
                .bucket(&self.bucket)
                .delete(delete)
                .send()
                .await
                .map_err(StorageError::from_sdk)?;
            if let Some(err) = out.errors().first() {
                return Err(StorageError::Request(format!(
                    "deleting {}: {}",
                    err.key().unwrap_or_default(),
                    err.message().unwrap_or_default()
                )));
            }
        }
        Ok(())
    }

    async fn list(&self, prefix: &str) -> Result<Vec<String>, StorageError> {
        let mut keys = Vec::new();
        let mut pages = self
            .client
            .list_objects_v2()
            .bucket(&self.bucket)
            .prefix(prefix)
            .into_paginator()
            .send();
        while let Some(page) = pages.next().await {
            let page = page.map_err(StorageError::from_sdk)?;
            keys.extend(
                page.contents()
                    .iter()
                    .filter_map(|o| o.key().map(str::to_owned)),
            );
        }
        keys.sort();
        Ok(keys)
    }
}

/// A stored object in [`MemoryStore`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StoredObject {
    pub body: Vec<u8>,
    pub content_type: String,
    pub cache_control: String,
}

#[derive(Debug, Default)]
struct MemoryState {
    objects: BTreeMap<String, StoredObject>,
    /// Last-modified time of every object (`put` time, or set by [`MemoryStore::set_modified`]).
    modified: BTreeMap<String, OffsetDateTime>,
    /// Every successful `put`, in order.
    puts: Vec<String>,
    /// Every successful `put` (`"put {key}"`) and deleted key (`"delete {key}"`), in order.
    ops: Vec<String>,
    /// `put`s of keys containing any of these substrings fail.
    fail_puts_matching: Vec<String>,
    /// `delete`s of keys containing any of these substrings fail.
    fail_deletes_matching: Vec<String>,
    /// Immutable keys that were overwritten with a different body (an immutability violation).
    rewritten_immutable: Vec<String>,
}

/// An in-memory [`ObjectStore`] for tests: records the order of writes and can inject failures.
#[derive(Debug, Clone, Default)]
pub struct MemoryStore {
    state: Arc<Mutex<MemoryState>>,
}

impl MemoryStore {
    pub fn new() -> Self {
        Self::default()
    }

    fn with<T>(&self, f: impl FnOnce(&mut MemoryState) -> T) -> T {
        // A poisoned lock only means another test thread panicked; the data is still usable.
        let mut state = self
            .state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        f(&mut state)
    }

    /// Keys of successful `put`s, in the order they happened.
    pub fn puts(&self) -> Vec<String> {
        self.with(|s| s.puts.clone())
    }

    pub fn clear_puts(&self) {
        self.with(|s| {
            s.puts.clear();
            s.ops.clear();
        });
    }

    /// Puts and deletes in the order they happened: `"put {key}"` / `"delete {key}"`.
    pub fn ops(&self) -> Vec<String> {
        self.with(|s| s.ops.clone())
    }

    /// Keys stored with [`CACHE_IMMUTABLE`] that were later written with a different body. Must
    /// always be empty: an immutable URL never changes content (`tiles/docs/published-content.md` §2).
    pub fn rewritten_immutable(&self) -> Vec<String> {
        self.with(|s| s.rewritten_immutable.clone())
    }

    pub fn object(&self, key: &str) -> Option<StoredObject> {
        self.with(|s| s.objects.get(key).cloned())
    }

    pub fn keys(&self) -> Vec<String> {
        self.with(|s| s.objects.keys().cloned().collect())
    }

    /// Makes every later `put` of a key containing `pattern` fail (until [`Self::heal`]).
    pub fn fail_puts_matching(&self, pattern: &str) {
        self.with(|s| s.fail_puts_matching.push(pattern.to_owned()));
    }

    /// Makes every later `delete` of a key containing `pattern` fail (until [`Self::heal`]).
    pub fn fail_deletes_matching(&self, pattern: &str) {
        self.with(|s| s.fail_deletes_matching.push(pattern.to_owned()));
    }

    /// Removes an object behind the publisher's back (a bucket accident), without logging it.
    pub fn lose(&self, key: &str) {
        self.with(|s| s.objects.remove(key));
    }

    /// Pretends `key` was last written at `at` (tests of time-based cleanup).
    pub fn set_modified(&self, key: &str, at: OffsetDateTime) {
        self.with(|s| {
            if s.objects.contains_key(key) {
                s.modified.insert(key.to_owned(), at);
            }
        });
    }

    pub fn heal(&self) {
        self.with(|s| {
            s.fail_puts_matching.clear();
            s.fail_deletes_matching.clear();
        });
    }
}

impl ObjectStore for MemoryStore {
    async fn put(
        &self,
        key: &str,
        body: Vec<u8>,
        content_type: &str,
        cache_control: &str,
    ) -> Result<(), StorageError> {
        self.with(|s| {
            if s.fail_puts_matching
                .iter()
                .any(|p| key.contains(p.as_str()))
            {
                return Err(StorageError::Request(format!("injected failure for {key}")));
            }
            if let Some(old) = s.objects.get(key)
                && old.cache_control == CACHE_IMMUTABLE
                && old.body != body
            {
                s.rewritten_immutable.push(key.to_owned());
            }
            s.objects.insert(
                key.to_owned(),
                StoredObject {
                    body,
                    content_type: content_type.to_owned(),
                    cache_control: cache_control.to_owned(),
                },
            );
            s.modified.insert(key.to_owned(), OffsetDateTime::now_utc());
            s.puts.push(key.to_owned());
            s.ops.push(format!("put {key}"));
            Ok(())
        })
    }

    async fn get(&self, key: &str) -> Result<Option<Vec<u8>>, StorageError> {
        Ok(self.object(key).map(|o| o.body))
    }

    async fn get_prefix(&self, key: &str, len: usize) -> Result<Option<Vec<u8>>, StorageError> {
        Ok(self
            .object(key)
            .map(|o| o.body.into_iter().take(len).collect()))
    }

    async fn copy(&self, from: &str, to: &str) -> Result<(), StorageError> {
        let obj = self
            .object(from)
            .ok_or_else(|| StorageError::Request(format!("copy: no such key {from}")))?;
        self.put(to, obj.body, &obj.content_type, &obj.cache_control)
            .await
    }

    async fn list_modified(
        &self,
        prefix: &str,
    ) -> Result<Vec<(String, OffsetDateTime)>, StorageError> {
        Ok(self.with(|s| {
            s.objects
                .keys()
                .filter(|k| k.starts_with(prefix))
                .map(|k| {
                    let at = s
                        .modified
                        .get(k)
                        .copied()
                        .unwrap_or(OffsetDateTime::UNIX_EPOCH);
                    (k.clone(), at)
                })
                .collect()
        }))
    }

    async fn head(&self, key: &str) -> Result<Option<ObjectMeta>, StorageError> {
        Ok(self.object(key).map(|o| ObjectMeta {
            size: o.body.len() as u64,
            content_type: Some(o.content_type),
            cache_control: Some(o.cache_control),
        }))
    }

    async fn delete(&self, keys: &[String]) -> Result<(), StorageError> {
        self.with(|s| {
            if let Some(key) = keys.iter().find(|k| {
                s.fail_deletes_matching
                    .iter()
                    .any(|p| k.contains(p.as_str()))
            }) {
                return Err(StorageError::Request(format!("injected failure for {key}")));
            }
            for key in keys {
                s.modified.remove(key);
                if s.objects.remove(key).is_some() {
                    s.ops.push(format!("delete {key}"));
                }
            }
            Ok(())
        })
    }

    async fn list(&self, prefix: &str) -> Result<Vec<String>, StorageError> {
        Ok(self.with(|s| {
            s.objects
                .keys()
                .filter(|k| k.starts_with(prefix))
                .cloned()
                .collect()
        }))
    }
}

/// One app's objects under `prefix` in a shared bucket (the CMS's are under `cms/` of the platform
/// buckets): every key is prefixed on the way in and stripped from listings on the way out.
#[derive(Clone)]
pub struct Prefixed<S> {
    inner: S,
    prefix: String,
}

impl<S> Prefixed<S> {
    /// `prefix` is used as given (`"cms/"`); empty means no prefix.
    pub fn new(inner: S, prefix: impl Into<String>) -> Self {
        Self {
            inner,
            prefix: prefix.into(),
        }
    }

    pub fn inner(&self) -> &S {
        &self.inner
    }

    /// The bucket key of `key`.
    pub fn key(&self, key: &str) -> String {
        format!("{}{key}", self.prefix)
    }

    fn strip(&self, key: String) -> String {
        key.strip_prefix(&self.prefix)
            .map(str::to_owned)
            .unwrap_or(key)
    }
}

impl<S: ObjectStore> ObjectStore for Prefixed<S> {
    async fn put(
        &self,
        key: &str,
        body: Vec<u8>,
        content_type: &str,
        cache_control: &str,
    ) -> Result<(), StorageError> {
        self.inner
            .put(&self.key(key), body, content_type, cache_control)
            .await
    }

    async fn get(&self, key: &str) -> Result<Option<Vec<u8>>, StorageError> {
        self.inner.get(&self.key(key)).await
    }

    async fn head(&self, key: &str) -> Result<Option<ObjectMeta>, StorageError> {
        self.inner.head(&self.key(key)).await
    }

    async fn get_prefix(&self, key: &str, len: usize) -> Result<Option<Vec<u8>>, StorageError> {
        self.inner.get_prefix(&self.key(key), len).await
    }

    async fn copy(&self, from: &str, to: &str) -> Result<(), StorageError> {
        self.inner.copy(&self.key(from), &self.key(to)).await
    }

    async fn list_modified(
        &self,
        prefix: &str,
    ) -> Result<Vec<(String, OffsetDateTime)>, StorageError> {
        Ok(self
            .inner
            .list_modified(&self.key(prefix))
            .await?
            .into_iter()
            .map(|(k, t)| (self.strip(k), t))
            .collect())
    }

    async fn delete(&self, keys: &[String]) -> Result<(), StorageError> {
        let keys: Vec<String> = keys.iter().map(|k| self.key(k)).collect();
        self.inner.delete(&keys).await
    }

    async fn list(&self, prefix: &str) -> Result<Vec<String>, StorageError> {
        Ok(self
            .inner
            .list(&self.key(prefix))
            .await?
            .into_iter()
            .map(|k| self.strip(k))
            .collect())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn memory_store_round_trips_and_records_order() {
        let store = MemoryStore::new();
        store
            .put("b", b"1".to_vec(), JSON, CACHE_MUTABLE)
            .await
            .unwrap();
        store
            .put("a/x", b"2".to_vec(), WEBP, CACHE_IMMUTABLE)
            .await
            .unwrap();
        assert_eq!(store.puts(), vec!["b", "a/x"]);
        assert_eq!(store.get("b").await.unwrap(), Some(b"1".to_vec()));
        let meta = store.head("a/x").await.unwrap().unwrap();
        assert_eq!(meta.content_type.as_deref(), Some(WEBP));
        assert_eq!(meta.cache_control.as_deref(), Some(CACHE_IMMUTABLE));
        assert_eq!(store.delete_prefix("a/").await.unwrap(), 1);
        assert_eq!(store.keys(), vec!["b"]);
        store.fail_puts_matching("c/");
        assert!(
            store
                .put("c/1", vec![], JSON, CACHE_IMMUTABLE)
                .await
                .is_err()
        );
        store.heal();
        assert!(
            store
                .put("c/1", vec![], JSON, CACHE_IMMUTABLE)
                .await
                .is_ok()
        );
    }

    #[tokio::test]
    async fn prefixed_keeps_its_objects_under_the_prefix() {
        let store = MemoryStore::new();
        store
            .put("i/x/64.webp", vec![], WEBP, CACHE_IMMUTABLE)
            .await
            .unwrap();
        let cms = Prefixed::new(store.clone(), "cms/");
        cms.put("i/y/64.webp", vec![1], WEBP, CACHE_IMMUTABLE)
            .await
            .unwrap();
        assert_eq!(store.keys(), vec!["cms/i/y/64.webp", "i/x/64.webp"]);
        assert_eq!(cms.list("i/").await.unwrap(), vec!["i/y/64.webp"]);
        assert_eq!(cms.get("i/y/64.webp").await.unwrap(), Some(vec![1]));
        assert_eq!(cms.delete_prefix("i/").await.unwrap(), 1);
        assert_eq!(store.keys(), vec!["i/x/64.webp"]);
    }

    #[tokio::test]
    async fn presigned_put_is_signed_and_path_style() {
        let bucket = Storage::new(&StorageConfig::local()).private();
        let put = bucket
            .presign_put("incoming/abc", "image/jpeg", None, Duration::from_secs(900))
            .await
            .unwrap();
        assert!(
            put.url
                .starts_with("http://localhost:9000/baldosa-private/incoming/abc?"),
            "{}",
            put.url
        );
        assert!(put.url.contains("X-Amz-Signature="));
        assert!(put.url.contains("X-Amz-Expires=900"));
        assert!(
            put.headers
                .iter()
                .any(|(k, v)| k.eq_ignore_ascii_case("content-type") && v == "image/jpeg")
        );
    }
}
