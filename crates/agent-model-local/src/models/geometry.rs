//! The shape of a model's attention, which decides how much memory its KV cache needs.

use serde::Serialize;
use serde_json::Value;

/// What the KV cache needs: the KV heads of every layer and the width of a key and a value.
#[derive(Serialize, Clone, Debug, PartialEq)]
pub struct Geometry {
    pub kv_heads_per_layer: Vec<u64>,
    pub key_length: u64,
    pub value_length: u64,
}

impl Geometry {
    /// Bytes of KV cache per token of context, with Ollama's default f16 cache.
    pub fn kv_bytes_per_token(&self) -> u64 {
        self.kv_heads_per_layer.iter().sum::<u64>() * (self.key_length + self.value_length) * 2
    }

    fn build(
        blocks: Option<u64>,
        kv: &Value,
        key: Option<u64>,
        value: Option<u64>,
        embedding: Option<u64>,
        heads: Option<u64>,
    ) -> Option<Self> {
        let per_layer: Vec<u64> = match kv {
            // Hybrid-attention models report one entry per layer, zero for layers without a cache.
            Value::Array(a) => a.iter().map(|x| x.as_u64().unwrap_or(0)).collect(),
            Value::Number(n) => vec![n.as_u64()?; blocks? as usize],
            _ => return None,
        };
        let width = || Some(embedding? / heads.filter(|h| *h > 0)?);
        let key_length = key.or_else(width)?;
        let value_length = value.or_else(width)?;
        (!per_layer.is_empty() && key_length > 0).then_some(Self {
            kv_heads_per_layer: per_layer,
            key_length,
            value_length,
        })
    }

    /// From `/api/show`'s `model_info`, whose keys carry the architecture's name.
    pub fn from_model_info(info: &Value) -> Option<Self> {
        let arch = info["general.architecture"].as_str()?;
        let n = |key: &str| info[format!("{arch}.{key}")].as_u64();
        Self::build(
            n("block_count"),
            &info[format!("{arch}.attention.head_count_kv")],
            n("attention.key_length"),
            n("attention.value_length"),
            n("embedding_length"),
            n("attention.head_count"),
        )
    }

    pub(super) fn from_catalogue(g: &Value) -> Option<Self> {
        Self::build(
            g["block_count"].as_u64(),
            &g["head_count_kv"],
            g["key_length"].as_u64(),
            g["value_length"].as_u64(),
            None,
            None,
        )
    }
}
