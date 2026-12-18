#![doc = include_str!("../README.md")]
#![deny(missing_docs)]
use cel::Context;
use http::StatusCode;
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

    /// Allow set WSGI application target.
    pub fn target(mut self, target: &'a str) -> Self {
        self.target = target;
        self
    }

    /// Allow set WSGI application directory.
    pub fn code(mut self, code: &'a str) -> Self {
        self.code = code;
        self
    }

    /// Build the `WsgiHookConfig` with the configured settings.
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

/// Configuration for a WSGI application hook.
#[derive(Clone, Serialize, Deserialize, Debug)]
pub struct WsgiHookConfig {
    matcher: Option<Box<dyn MatcherConfig>>,
    target: Str,
    code: Str,
}

#[typetag::serde(name = "wsgi")]
impl HookConfig for WsgiHookConfig {
    fn matcher(&self) -> Option<&dyn MatcherConfig> {
        self.matcher
            .as_ref()
            .map(|matcher| matcher.as_ref())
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
    pub fn builder<'a>() -> WsgiHookConfigBuilder<'a> {
        WsgiHookConfigBuilder { matcher: None, target: "main:app", code: "." }
    }

    /// Returns the WSGI application target (`module:application`).
    pub fn target(&self) -> &str {
        &self.target
    }

    /// Returns mutable WSGI application target.
    pub fn target_mut(&mut self) -> &mut Str {
        &mut self.target
    }

    /// Returns the WSGI application directory.
    pub fn code(&self) -> &str {
        &self.code
    }

    /// Returns mutable WSGI application directory.
    pub fn code_mut(&mut self) -> &mut Str {
        &mut self.code
    }
}

/// WSGI application hook.
pub struct WsgiHook {
    config: WsgiHookConfig,
    matcher: Option<Box<dyn Matcher>>,
}

unsafe impl Send for WsgiHook {}
unsafe impl Sync for WsgiHook {}

impl WsgiHook {
    /// Create a WSGI hook with the provided configuration.
    pub fn new(config: WsgiHookConfig) -> WsgiHook {
        WsgiHook { matcher: None, config }
    }

    /// Return reference to the hook configuration.
    pub fn config(&self) -> &WsgiHookConfig {
        &self.config
    }

    /// Return mutable reference to the hook configuration.
    pub fn config_mut(&mut self) -> &mut WsgiHookConfig {
        &mut self.config
    }
}

impl Hook for WsgiHook {
    fn init<'a>(&'a mut self) -> VetisFutureResult<'a, ()> {
        Box::pin(async move {
            self.matcher = self
                .config
                .matcher()
                .map(|config| config.boxed_matcher());
            worker::pool::register_pool(
                self.config
                    .code
                    .to_string(),
                self.config
                    .target
                    .to_string(),
            )?;
            Ok(())
        })
    }

    fn has_matches(&self, context: &Context) -> bool {
        self.matcher
            .as_ref()
            .is_none_or(|matcher| matcher.is_match(context))
    }

    fn phase(&self) -> HookPhase {
        HookPhase::Content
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
        Box::pin(async move {
            let response = worker::handle(
                self.config
                    .code
                    .as_str(),
                self.config
                    .target
                    .as_str(),
                &request,
            )
            .await?;
            Ok((request, Some(response)))
        })
    }
}
