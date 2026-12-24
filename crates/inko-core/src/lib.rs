//! Motore di Inko: trova stampanti e scanner, prepara i documenti, stampa e segue i lavori.
//! Non sa nulla dell'interfaccia: espone uno stato e dei codici, che la UI traduce in parole.

pub mod app;
pub mod caps;
pub mod doc;
pub mod engine;
pub mod escl;
pub mod http;
pub mod ipp;
pub mod jobs;
pub mod log;
pub mod mdns;
pub mod pdfout;
pub mod printer;
pub mod raster;
pub mod report;
pub mod scan;
pub mod spool;
pub mod system;
pub mod temp;
pub mod update;
pub mod wia;
#[cfg(windows)]
mod winprint;

pub const VERSION: &str = env!("CARGO_PKG_VERSION");
