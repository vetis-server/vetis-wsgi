#![doc = include_str!("../README.md")]
#![deny(missing_docs)]
use cel::Context;
use http::{HeaderValue, StatusCode, header::LOCATION};
use serde::{Deserialize, Serialize};
use vetis::{
    Request, Response, Str, ToCompactString as _, VetisFutureResult, VetisHook, VetisResult,
    errors::{ConfigError, VetisError},
    hook::{Hook, HookConfig, HookPhase},
    matcher::{Matcher, MatcherConfig},
};

/// WSGI worker implementation
mod callback;
mod tests;
mod worker;

/// Builder for creating `WsgiHookConfig` instances.
#[derive(Deserialize)]
pub struct WsgiHookConfigBuilder<'a> {
    matcher: Option<Box<dyn MatcherConfig>>,
    target: &'a str,
    code: &'a str,
}

impl<'a> WsgiHookConfigBuilder<'a> {
    /// Allow set a matcher
    ///
    /// # Returns
    ///
    /// * `Self` - The builder.
    pub fn matcher<M>(mut self, matcher: M) -> Self
    where
        M: MatcherConfig + Send + Sync + 'static,
    {
        self.matcher = Some(Box::new(matcher));
        self
    }

    /// Allow set redirection target.
    ///
    /// # Arguments
    ///
    /// * `target` - Wsgiect to this uri
    ///
    /// # Returns
    ///
    /// * `Self` - The builder.
    pub fn target(mut self, target: &'a str) -> Self {
        self.target = target;
        self
    }

    /// Allow set redirect code.
    ///
    /// # Arguments
    ///
    /// * `code` - How to redirect
    ///
    /// # Returns
    ///
    /// * `Self` - The builder.
    pub fn code(mut self, code: &'a str) -> Self {
        self.code = code;
        self
    }

    /// Build the `WsgiHookConfig` with the configured settings.
    ///
    /// # Returns
    ///
    /// * `VetisResult<WsgiHookConfig>` - The `WsgiHookConfig` with the configured settings.
    pub fn build(self) -> VetisResult<WsgiHookConfig> {
        if self
            .target
            .is_empty()
        {
            return Err(VetisError::config(ConfigError::Hook(
                "Target cannot be empty".to_compact_string(),
            )));
        }

        Ok(WsgiHookConfig {
            matcher: self.matcher,
            target: self
                .target
                .to_compact_string(),
            code: self
                .code
                .to_compact_string(),
        })
    }
}

/// Configuration for a proxy path.
#[derive(Clone, Serialize, Deserialize, Debug)]
pub struct WsgiHookConfig {
    matcher: Option<Box<dyn MatcherConfig>>,
    target: Str,
    code: Str,
}

#[typetag::serde(name = "redir")]
impl HookConfig for WsgiHookConfig {
    fn matcher(&self) -> Option<&dyn MatcherConfig> {
        self.matcher
            .as_ref()
            .map(|m| m.as_ref())
    }

    fn boxed_clone(&self) -> Box<dyn HookConfig> {
        Box::new(self.clone())
    }

    fn boxed_hook(&self) -> Box<dyn VetisHook> {
        Box::new(WsgiHook::new(self.clone()))
    }
}

impl WsgiHookConfig {
    /// Creates a new `WsgiHookConfigBuilder` with default settings.
    ///
    /// # Returns
    ///
    /// * `WsgiHookConfigBuilder` - The builder.
    pub fn builder<'a>() -> WsgiHookConfigBuilder<'a> {
        WsgiHookConfigBuilder { matcher: None, target: "http://localhost:8080", code: "temporary" }
    }

    /// Returns the target of the proxy path.
    ///
    /// # Returns
    ///
    /// * `&str` - The target of the proxy path.
    pub fn target(&self) -> &str {
        &self.target
    }

    /// Returns mutable target of the proxy path.
    ///
    /// # Returns
    ///
    /// * `&mut Str` - The mutable target of the proxy path.
    pub fn target_mut(&mut self) -> &mut Str {
        &mut self.target
    }

    /// Returns the code of the proxy path.
    ///
    /// # Returns
    ///
    /// * `&str` - The code of the proxy path.
    pub fn code(&self) -> &str {
        &self.code
    }

    /// Returns mutable code of the proxy path.
    ///
    /// # Returns
    ///
    /// * `&mut Str` - The mutable code of the proxy path.
    pub fn code_mut(&mut self) -> &mut Str {
        &mut self.code
    }
}

/// Proxy path
pub struct WsgiHook {
    config: WsgiHookConfig,
    matcher: Option<Box<dyn Matcher>>,
}

unsafe impl Send for WsgiHook {}
unsafe impl Sync for WsgiHook {}

impl WsgiHook {
    /// Create a new redir hook with provided configuration
    ///
    /// # Arguments
    ///
    /// * `config` - The redir hook configuration
    ///
    /// # Returns
    ///
    /// * `WsgiHook` - The redir hook
    pub fn new(config: WsgiHookConfig) -> WsgiHook {
        WsgiHook { matcher: None, config }
    }

    /// Return reference to the hook configuration
    pub fn config(&self) -> &WsgiHookConfig {
        &self.config
    }

    /// Return mutable reference to the hook configuration
    pub fn config_mut(&mut self) -> &mut WsgiHookConfig {
        &mut self.config
    }
}

impl Hook for WsgiHook {
    fn init<'a>(&'a mut self) -> VetisFutureResult<'a, ()> {
        Box::pin(async move {
            let matcher = self
                .config
                .matcher()
                .map(|matcher_config| matcher_config.boxed_matcher());
            self.matcher = matcher;
            Ok(())
        })
    }

    fn has_matches(&self, context: &Context) -> bool {
        if let Some(matcher) = &self.matcher { matcher.is_match(context) } else { true }
    }

    fn phase(&self) -> HookPhase {
        HookPhase::Rewrite
    }

    fn matcher_mut(&mut self) -> Option<&mut Box<dyn Matcher>> {
        self.matcher
            .as_mut()
    }

    fn handle<'a>(
        &'a self,
        request: Request,
        _response: Option<Response>,
    ) -> VetisFutureResult<'a, (Request, Option<Response>)> {
        let future = async move {
            let status = match self
                .config
                .code
                .as_str()
            {
                "temporary" => StatusCode::TEMPORARY_REDIRECT,
                "permanent" => StatusCode::PERMANENT_REDIRECT,
                "html" => StatusCode::OK,
                code => code
                    .parse::<StatusCode>()
                    .map_err(|e| VetisError::hook(e.to_compact_string()))?,
            };

            let header_value = HeaderValue::from_bytes(
                self.config
                    .target
                    .as_bytes(),
            )
            .map_err(|e| VetisError::hook(e.to_compact_string()))?;
            let response = Response::builder()
                .header(LOCATION, header_value)
                .status(status)
                .empty();
            Ok((request, Some(response)))
        };
        Box::pin(future)
    }
}
