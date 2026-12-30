use crate::decode::still::StillDecoder;
use crate::fill::fill_mode;

pub(super) struct StartFade {
    pub(super) from: String,
    pub(super) shader: Option<String>,
    pub(super) duration_ms: u64,
    pub(super) overlay: bool,
    pub(super) held: bool,
    pub(super) reports_end: bool,
    pub(super) not_before_ms: Option<u64>,
    pub(super) from_still: Option<StillDecoder>,
    pub(super) to_still: Option<StillDecoder>,
}

impl StartFade {
    pub(super) fn prefetch(self, to: &str, dims: &[(u32, u32)]) -> Self {
        let mode = fill_mode();
        Self {
            from_still: StillDecoder::prefetch(&self.from, dims, mode),
            to_still: StillDecoder::prefetch(to, dims, mode),
            ..self
        }
    }
}
