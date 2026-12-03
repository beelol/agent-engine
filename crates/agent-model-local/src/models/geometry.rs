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
        kv_heads: &Value,
        key: Option<u64>,
        value: Option<u64>,
        embedding: Option<u64>,
        heads: Option<u64>,
    ) -> Option<Self> {
        let kv_heads_per_layer: Vec<u64> = match kv_heads {
            // Hybrid-attention models report one entry per layer, zero for layers without a cache.
            Value::Array(layers) => layers
                .iter()
                .map(|layer| layer.as_u64().unwrap_or(0))
                .collect(),
            // Every other model reports one number that holds for each of its blocks.
            Value::Number(every_layer) => vec![every_layer.as_u64()?; blocks? as usize],
            _ => return None,
        };

        // A model that does not give the width of a key or a value has the embedding split
        // evenly over its attention heads.
        let head_width = match (embedding, heads) {
            (Some(embedding), Some(heads)) if heads > 0 => Some(embedding / heads),
            _ => None,
        };
        let key_length = key.or(head_width)?;
        let value_length = value.or(head_width)?;

        if kv_heads_per_layer.is_empty() || key_length == 0 {
            return None;
        }

        Some(Self {
            kv_heads_per_layer,
            key_length,
            value_length,
        })
    }

    /// From `/api/show`'s `model_info`, whose keys carry the architecture's name.
    pub fn from_model_info(info: &Value) -> Option<Self> {
        let architecture = info["general.architecture"].as_str()?;
        let number = |key: &str| info[format!("{architecture}.{key}")].as_u64();

        Self::build(
            number("block_count"),
            &info[format!("{architecture}.attention.head_count_kv")],
            number("attention.key_length"),
            number("attention.value_length"),
            number("embedding_length"),
            number("attention.head_count"),
        )
    }

    pub(super) fn from_catalogue(geometry: &Value) -> Option<Self> {
        Self::build(
            geometry["block_count"].as_u64(),
            &geometry["head_count_kv"],
            geometry["key_length"].as_u64(),
            geometry["value_length"].as_u64(),
            None,
            None,
        )
    }
}
