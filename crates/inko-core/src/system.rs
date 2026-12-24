//! Strada di riserva: le stampanti già installate nel sistema operativo.

pub struct Installed {
    pub name: String,
    pub driver: String,
    pub port: String,
    pub location: String,
}

#[cfg(windows)]
pub use crate::winprint::{deliver, list, print, query};

#[cfg(not(windows))]
mod none {
    use super::Installed;
    use crate::caps::{Caps, Status};
    use crate::jobs::{Ctx, End};

    pub fn list() -> Vec<Installed> {
        vec![]
    }
    pub fn query(_name: &str) -> Option<(Caps, Status)> {
        None
    }
    pub fn print(_c: &Ctx, _name: &str, _job: &crate::spool::Job, _before: usize, _total: usize) -> End {
        End::Failed("unreachable")
    }
}
#[cfg(not(windows))]
pub use none::*;
