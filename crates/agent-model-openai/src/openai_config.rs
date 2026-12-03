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
        if url.path().trim_end_matches('/').rsplit('/').next() != Some("v1") {
            return Err(ModelError::InvalidConfig("base URL must end in /v1"));
        }
        let loopback = url.host_str().is_some_and(loopback::is_loopback_host);
        let key = api_key.filter(|s| !s.is_empty());
        if key
            .as_ref()
            .is_some_and(|s| s.chars().any(char::is_control))
        {
            return Err(ModelError::InvalidConfig(
                "API key contains control characters",
            ));
        }
        match url.scheme() {
            "http" if loopback => {}
            "https" if loopback || key.is_some() => {}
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
        if !url.path().ends_with('/') {
            url.set_path(&format!("{}/", url.path()));
        }
        Ok(Self {
            base_url: url,
            api_key: key,
        })
    }
}
