use std::sync::Mutex;

use super::*;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum WindowSource {
    Manual,
    Server,
    Estimated,
    Adjusted,
}

struct Entry {
    expires: Instant,
    window: usize,
    source: WindowSource,
}

#[derive(Default)]
pub(super) struct WindowCache(Mutex<HashMap<(String, String), Entry>>);

fn cache_key(config: &ProviderConfig) -> (String, String) {
    (config.endpoint(), config.model.trim().to_owned())
}

impl WindowCache {
    pub(super) async fn resolve(
        &self,
        transport: &trust::Transport,
        config: &ProviderConfig,
        key: &ApiKey,
        cancel: &CancellationToken,
        fallback: usize,
    ) -> Result<(usize, WindowSource), AiError> {
        if !config.uses_auto_window() {
            return Ok((fallback, WindowSource::Manual));
        }
        if let Some(value) = self.get(config) {
            return Ok(value);
        }
        let (window, source) =
            match crate::model_window::discover(transport, config, key, cancel).await? {
                Some(size) => (size, WindowSource::Server),
                None => (fallback, WindowSource::Estimated),
            };
        if !cancel.is_cancelled() {
            self.save(config, window, source);
        }
        Ok((window, source))
    }

    fn get(&self, config: &ProviderConfig) -> Option<(usize, WindowSource)> {
        let map = self.0.lock().ok()?;
        let entry = map.get(&cache_key(config))?;
        (entry.expires > Instant::now()).then_some((entry.window, entry.source))
    }

    pub(super) fn save(&self, config: &ProviderConfig, window: usize, source: WindowSource) {
        let Ok(mut map) = self.0.lock() else { return };
        let now = Instant::now();
        map.retain(|_, entry| entry.expires > now);
        if map.len() >= 64 {
            map.clear();
        }
        let ttl = if source == WindowSource::Estimated {
            120
        } else {
            900
        };
        map.insert(
            cache_key(config),
            Entry {
                expires: now + Duration::from_secs(ttl),
                window,
                source,
            },
        );
    }
}

impl AiClient {
    pub fn cached_window(&self, config: &ProviderConfig) -> Option<(usize, WindowSource)> {
        config
            .uses_auto_window()
            .then(|| self.windows.get(config))
            .flatten()
    }
}
