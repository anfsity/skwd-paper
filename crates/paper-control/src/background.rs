use paper_geom::Background;
use std::sync::OnceLock;

pub const BACKGROUND_ENV: &str = "SKWD_PAPER_BACKGROUND";

pub fn worker_background() -> Background {
    static VALUE: OnceLock<Background> = OnceLock::new();
    *VALUE.get_or_init(|| {
        std::env::var(BACKGROUND_ENV)
            .ok()
            .and_then(|value| serde_json::from_str(&value).ok())
            .unwrap_or_default()
    })
}
