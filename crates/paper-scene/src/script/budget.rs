use std::cell::Cell;
use std::rc::Rc;
use std::time::{Duration, Instant};

pub const ENGINE_WATCHDOG: Duration = Duration::from_secs(15);
pub const LOAD_BUDGET: Duration = Duration::from_secs(5);
const CLEANUP_BUDGET: Duration = Duration::from_millis(100);
const HOST_TRACE: &str = "paper_scene::script::host";
const HOST_EXHAUSTED: &str = "SceneScript host operation budget exhausted";

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Limits {
    pub load: Duration,
    pub compose: Duration,
}

impl Default for Limits {
    fn default() -> Self {
        Self { load: LOAD_BUDGET, compose: ENGINE_WATCHDOG }
    }
}

#[derive(Clone, Default)]
pub(crate) enum Clock {
    #[default]
    Real,
    #[cfg(test)]
    Manual(Rc<Cell<Instant>>),
}

impl Clock {
    pub(super) fn now(&self) -> Instant {
        match self {
            Self::Real => Instant::now(),
            #[cfg(test)]
            Self::Manual(now) => now.get(),
        }
    }
}

#[cfg(test)]
impl Clock {
    pub(super) const ADVANCE: &str = "advanceClock";

    pub(super) fn manual() -> Self {
        Self::Manual(Rc::new(Cell::new(Instant::now())))
    }

    pub(super) fn advance(&self, by: Duration) {
        let Self::Manual(now) = self else { panic!("real clock") };
        now.set(now.get() + by);
    }

    pub(super) fn bind(self, context: &rquickjs::Context) -> rquickjs::Result<()> {
        let Self::Manual(_) = self else { return Ok(()) };
        let advance = move |ms: u64| self.advance(Duration::from_millis(ms));
        context.with(|ctx| {
            ctx.globals().set(Self::ADVANCE, rquickjs::Function::new(ctx.clone(), advance)?)
        })
    }
}

pub(super) struct Budget {
    clock: Clock,
    deadline: Cell<Instant>,
    allowance: Cell<Duration>,
    spent: Cell<Duration>,
    depth: Cell<u32>,
}

impl Budget {
    pub(super) fn new(allowance: Duration, clock: Clock) -> Rc<Self> {
        Rc::new(Self {
            deadline: Cell::new(clock.now() + allowance),
            clock,
            allowance: Cell::new(allowance),
            spent: Cell::new(Duration::ZERO),
            depth: Cell::new(0),
        })
    }

    pub(super) fn now(&self) -> Instant {
        self.clock.now()
    }

    pub(super) fn get(&self) -> Instant {
        self.deadline.get()
    }

    pub(super) fn exhausted(&self) -> bool {
        self.clock.now() >= self.deadline.get()
    }

    pub(super) fn enter(self: &Rc<Self>) -> Entry {
        let started = self.clock.now();
        if self.depth.replace(self.depth.get() + 1) == 0 {
            self.deadline.set(started + self.allowance.get().saturating_sub(self.spent.get()));
        }
        Entry { budget: self.clone(), started }
    }

    pub(super) fn renew(&self, allowance: Duration) {
        self.allowance.set(allowance);
        self.spent.set(Duration::ZERO);
    }

    pub(super) fn spent(&self) -> bool {
        self.spent.get() >= self.allowance.get()
    }

    pub(super) fn cleanup(&self) {
        self.deadline.set(self.clock.now() + CLEANUP_BUDGET);
    }

    pub(super) fn restore(&self, deadline: Instant) {
        self.deadline.set(deadline);
    }

    pub(super) fn host(&self) -> Result<HostWork, &'static str> {
        let started = self.clock.now();
        if started >= self.get() {
            return Err(HOST_EXHAUSTED);
        }
        Ok(HostWork { started })
    }
}

pub(super) struct Entry {
    budget: Rc<Budget>,
    started: Instant,
}

impl Drop for Entry {
    fn drop(&mut self) {
        let depth = self.budget.depth.get() - 1;
        self.budget.depth.set(depth);
        if depth == 0 {
            let elapsed = self.budget.clock.now() - self.started;
            self.budget.spent.set(self.budget.spent.get() + elapsed);
        }
    }
}

pub(super) struct HostWork {
    started: Instant,
}

impl Drop for HostWork {
    fn drop(&mut self) {
        tracing::trace!(target: HOST_TRACE, elapsed_us = self.started.elapsed().as_micros());
    }
}
