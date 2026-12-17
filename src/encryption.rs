use std::collections::HashMap;
use std::sync::Arc;

use aes::Aes128;
use cbc::Decryptor;
use cipher::block_padding::Pkcs7;
use cipher::{BlockModeDecrypt, KeyIvInit};
use reqwest::Client;
use tokio::sync::Mutex;

use crate::error::{AppErr, AppRes};

// ---
fn normalize_key(bytes: Vec<u8>) -> AppRes<[u8; 16]> {
    bytes
        .try_into()
        .map_err(|_| AppErr::Other(String::from("Failed to normalize key.")))
}

// ---
pub(crate) struct KeyCache {
    map: HashMap<String, [u8; 16]>
}

impl KeyCache {
    pub(crate) fn new() -> Self {
        Self { 
            map: HashMap::new()
        }
    }

    pub(crate) async fn get(&mut self, uri: &str, client: &Client) -> AppRes<[u8; 16]> {
        if let Some(key) = self.map.get(uri) {
            return Ok(*key);
        }

        let res = client.get(uri)
            .send().await?
            .bytes().await?;

        let key = normalize_key(res.to_vec())?;

        self.map.insert(String::from(uri), key);
        
        Ok(key)
    }
}

// ---
pub(crate) type SharedKeyCache = Arc<Mutex<KeyCache>>;

pub(crate) fn new_shared_key_cache() -> SharedKeyCache {
    Arc::new(Mutex::new(KeyCache::new()))
}

// ---
pub(crate) fn decrypt_aes128_cbc(data: Vec<u8>, key: &[u8; 16], iv: &[u8; 16]) -> AppRes<Vec<u8>> {
    let mut buf = data.clone();
    let cihper = Decryptor::<Aes128>::new(key.into(), iv.into());

    cihper
        .decrypt_padded::<Pkcs7>(&mut buf)
        .map(|x| x.to_vec())
        .map_err(|_| AppErr::Other(String::from("Decryption failed.")))
}

// ---
pub(crate) fn get_nearest_value<T: Clone>(data: &[(usize, T)], i: usize) -> Option<T> {
    let idx = data.partition_point(|&(key, _)| key <= i);

    if idx == 0 {
        None
    } else {
        Some(data[idx - 1].1.clone())
    }
}