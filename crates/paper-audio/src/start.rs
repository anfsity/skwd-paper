use std::time::Instant;

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Start {
    pub seconds: f64,
    pub anchor: Option<Instant>,
}

impl Start {
    #[must_use]
    pub fn at(self, now: Instant) -> f64 {
        let elapsed = self.anchor.map(|anchor| now.saturating_duration_since(anchor));
        self.seconds + elapsed.map_or(0.0, |elapsed| elapsed.as_secs_f64())
    }

    pub fn hold(&mut self, now: Instant) {
        *self = Self { seconds: self.at(now), anchor: None };
    }

    pub fn run(&mut self, now: Instant) {
        self.anchor.get_or_insert(now);
    }
}

#[cfg(test)]
#[path = "start_tests.rs"]
mod tests;
