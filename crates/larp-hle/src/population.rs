//! The crowd and traffic density settings: how many people and vehicles the
//! title keeps around, as a fraction of its own.
//!
//! The title asks a few small functions how dense its population should be,
//! and each answers with a multiplier in `xmm0`. The binary detours them
//! (`hooks::population` in `apps/larp`) and multiplies each answer by a
//! factor it reads from a cell of its own; this module decides what the
//! cells hold. A group, people or vehicles, is scaled only once every one
//! of its functions is detoured: with half a group the title's counts would
//! disagree with each other, so such a group stays at the title's own.
//!
//! Fewer people and vehicles is less simulation and fewer draws, which is
//! what a crowded street costs the processor.

use std::sync::Mutex;
use std::sync::atomic::{AtomicU32, Ordering};

/// The most a setting may ask: half again the title's own.
const MOST: f32 = 1.5;

/// The detours' cells, as `f32` bits.
pub struct Cells {
    /// People: the ambient and scenario densities.
    pub people: &'static AtomicU32,
    /// People: the share of the title's pool it fills. Never above the
    /// title's own, so the pool is never asked for more than it holds.
    pub people_count: &'static AtomicU32,
    /// Vehicles: on the roads and parked.
    pub vehicles: &'static AtomicU32,
}

struct Group {
    asked: f32,
    detoured: bool,
}

impl Group {
    const fn new() -> Self {
        Group { asked: 1.0, detoured: false }
    }

    fn factor(&self) -> f32 {
        if self.detoured { self.asked } else { 1.0 }
    }

    fn status(&self, what: &str) -> String {
        if self.detoured { String::new() } else { format!("{what} density is not available for this build of the game.") }
    }
}

struct State {
    people: Group,
    vehicles: Group,
    cells: Option<Cells>,
}

impl State {
    const fn new() -> Self {
        State { people: Group::new(), vehicles: Group::new(), cells: None }
    }

    /// Puts the factors in the cells, if the binary gave any.
    fn publish(&self) {
        let Some(cells) = &self.cells else { return };
        let people = self.people.factor();
        cells.people.store(people.to_bits(), Ordering::Release);
        cells.people_count.store(people.min(1.0).to_bits(), Ordering::Release);
        cells.vehicles.store(self.vehicles.factor().to_bits(), Ordering::Release);
    }
}

static STATE: Mutex<State> = Mutex::new(State::new());

fn change<R>(state: &Mutex<State>, f: impl FnOnce(&mut State) -> R) -> R {
    let mut state = state.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    let r = f(&mut state);
    state.publish();
    r
}

/// A setting's value as a factor: unset or not a number is the title's
/// own (1), the rest is kept within 0 to [`MOST`].
fn factor(value: Option<f32>) -> f32 {
    value.filter(|v| v.is_finite()).map_or(1.0, |v| v.clamp(0.0, MOST))
}

/// The binary's cells, and which groups had all their functions detoured.
pub fn detoured(cells: Cells, people: bool, vehicles: bool) {
    change(&STATE, |s| {
        s.cells = Some(cells);
        s.people.detoured = people;
        s.vehicles.detoured = vehicles;
    });
}

/// The crowd density setting (`None`: the title's own).
pub fn set_crowd(value: Option<f32>) {
    change(&STATE, |s| s.people.asked = factor(value));
}

/// The traffic density setting (`None`: the title's own).
pub fn set_traffic(value: Option<f32>) {
    change(&STATE, |s| s.vehicles.asked = factor(value));
}

/// Empty while the crowd density works, else why it does not.
pub fn crowd_status() -> String {
    change(&STATE, |s| s.people.status("Crowd"))
}

/// Empty while the traffic density works, else why it does not.
pub fn traffic_status() -> String {
    change(&STATE, |s| s.vehicles.status("Traffic"))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn read(cell: &AtomicU32) -> f32 {
        f32::from_bits(cell.load(Ordering::Acquire))
    }

    #[test]
    fn a_setting_becomes_a_factor_within_bounds() {
        assert_eq!(factor(None), 1.0);
        assert_eq!(factor(Some(f32::NAN)), 1.0);
        assert_eq!(factor(Some(f32::INFINITY)), 1.0);
        assert_eq!(factor(Some(-2.0)), 0.0);
        assert_eq!(factor(Some(0.5)), 0.5);
        assert_eq!(factor(Some(4.0)), MOST);
    }

    #[test]
    fn a_group_is_scaled_only_once_detoured() {
        static PEOPLE: AtomicU32 = AtomicU32::new(0);
        static COUNT: AtomicU32 = AtomicU32::new(0);
        static VEHICLES: AtomicU32 = AtomicU32::new(0);
        let state = Mutex::new(State::new());
        change(&state, |s| {
            s.people.asked = factor(Some(1.25));
            s.vehicles.asked = factor(Some(0.5));
        });
        change(&state, |s| {
            s.cells = Some(Cells { people: &PEOPLE, people_count: &COUNT, vehicles: &VEHICLES });
            s.vehicles.detoured = true;
        });
        assert_eq!((read(&PEOPLE), read(&COUNT), read(&VEHICLES)), (1.0, 1.0, 0.5));
        change(&state, |s| s.people.detoured = true);
        assert_eq!((read(&PEOPLE), read(&COUNT), read(&VEHICLES)), (1.25, 1.0, 0.5));
        change(&state, |s| s.people.asked = factor(Some(0.25)));
        assert_eq!((read(&PEOPLE), read(&COUNT)), (0.25, 0.25));
    }
}
