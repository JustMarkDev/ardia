use parking_lot::RwLock;
use std::collections::HashMap;
use std::sync::Arc;
use std::time::Duration;

#[derive(Debug, thiserror::Error)]
pub enum BlobError {
    #[error("blob not found")]
    NotFound,
    #[error("blob store error: {0}")]
    Failed(String),
}

#[derive(Clone)]
pub enum BlobStore {
    Memory(Arc<RwLock<HashMap<String, Vec<u8>>>>),
    Seaweed {
        base_url: String,
        client: reqwest::Client,
    },
}

impl BlobStore {
    pub fn memory() -> Self {
        BlobStore::Memory(Arc::new(RwLock::new(HashMap::new())))
    }

    pub fn seaweed(base_url: String) -> Result<Self, BlobError> {
        let client = reqwest::Client::builder()
            .timeout(Duration::from_secs(20))
            .build()
            .map_err(|e| BlobError::Failed(e.to_string()))?;
        Ok(BlobStore::Seaweed {
            base_url: base_url.trim_end_matches('/').to_owned(),
            client,
        })
    }

    pub async fn put(&self, key: &str, bytes: Vec<u8>) -> Result<(), BlobError> {
        match self {
            BlobStore::Memory(map) => {
                map.write().insert(key.to_owned(), bytes);
                Ok(())
            }
            BlobStore::Seaweed { base_url, client } => {
                let url = format!("{base_url}/buckets/sync-blobs/{key}");
                let resp = client
                    .put(url)
                    .body(bytes)
                    .send()
                    .await
                    .map_err(|e| BlobError::Failed(e.to_string()))?;
                if resp.status().is_success() {
                    Ok(())
                } else {
                    Err(BlobError::Failed(format!("seaweed put {}", resp.status())))
                }
            }
        }
    }

    pub async fn get(&self, key: &str) -> Result<Vec<u8>, BlobError> {
        match self {
            BlobStore::Memory(map) => map.read().get(key).cloned().ok_or(BlobError::NotFound),
            BlobStore::Seaweed { base_url, client } => {
                let url = format!("{base_url}/buckets/sync-blobs/{key}");
                let resp = client
                    .get(url)
                    .send()
                    .await
                    .map_err(|e| BlobError::Failed(e.to_string()))?;
                if resp.status() == reqwest::StatusCode::NOT_FOUND {
                    return Err(BlobError::NotFound);
                }
                if !resp.status().is_success() {
                    return Err(BlobError::Failed(format!("seaweed get {}", resp.status())));
                }
                resp.bytes()
                    .await
                    .map(|b| b.to_vec())
                    .map_err(|e| BlobError::Failed(e.to_string()))
            }
        }
    }

    pub async fn delete(&self, key: &str) -> Result<(), BlobError> {
        match self {
            BlobStore::Memory(map) => {
                map.write().remove(key);
                Ok(())
            }
            BlobStore::Seaweed { base_url, client } => {
                let url = format!("{base_url}/buckets/sync-blobs/{key}");
                let resp = client
                    .delete(url)
                    .send()
                    .await
                    .map_err(|e| BlobError::Failed(e.to_string()))?;
                if resp.status().is_success() || resp.status() == reqwest::StatusCode::NOT_FOUND {
                    Ok(())
                } else {
                    Err(BlobError::Failed(format!(
                        "seaweed delete {}",
                        resp.status()
                    )))
                }
            }
        }
    }
}
