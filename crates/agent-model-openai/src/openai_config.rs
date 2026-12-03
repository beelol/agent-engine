//! Which endpoint is called, and the rule for when a key and HTTPS are required.

use crate::ModelError;
use agent_model_core::loopback;
use url::Url;

pub struct OpenAIConfig {
    pub(crate) base_url: Url,
    pub(crate) api_key: Option<String>,
}

impl OpenAIConfig {
    /// `base_url` must end in `/v1`. HTTP is accepted only for literal loopback hosts or
    /// `localhost`; a non-local endpoint needs HTTPS and a nonempty API key.
    pub fn new(base_url: &str, api_key: Option<String>) -> Result<Self, ModelError> {
        let mut url =
            Url::parse(base_url).map_err(|_| ModelError::InvalidConfig("invalid base URL"))?;
        if url.query().is_some()
            || url.fragment().is_some()
            || !url.username().is_empty()
            || url.password().is_some()
        {
            return Err(ModelError::InvalidConfig(
                "URL credentials, queries and fragments are forbidden",
            ));
        }

        let last_segment = url.path().trim_end_matches('/').rsplit('/').next();
        if last_segment != Some("v1") {
            return Err(ModelError::InvalidConfig("base URL must end in /v1"));
        }

        let key = api_key.filter(|key| !key.is_empty());
        let key_has_control = match &key {
            Some(key) => key.chars().any(char::is_control),
            None => false,
        };
        if key_has_control {
            return Err(ModelError::InvalidConfig(
                "API key contains control characters",
            ));
        }

        let is_loopback = match url.host_str() {
            Some(host) => loopback::is_loopback_host(host),
            None => false,
        };
        match url.scheme() {
            "http" if is_loopback => {}
            "https" if is_loopback || key.is_some() => {}
            "https" => {
                return Err(ModelError::InvalidConfig(
                    "remote HTTPS requires an API key",
                ))
            }
            _ => {
                return Err(ModelError::InvalidConfig(
                    "only loopback HTTP or HTTPS is allowed",
                ))
            }
        }

        // With a final `/`, joining `models` keeps the `/v1` instead of replacing it.
        if !url.path().ends_with('/') {
            url.set_path(&format!("{}/", url.path()));
        }

        Ok(Self {
            base_url: url,
            api_key: key,
        })
    }
}
