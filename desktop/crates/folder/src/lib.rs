//! Files, git, changes, the code graph and language servers (server/folder/ today). Nothing here knows the UI; the
//! functions are async where they run a process, so the runtime can await them beside its own work.

pub mod changes;
mod collate;
pub mod exec;
pub mod fgraph;
pub mod files;
pub mod git;
#[cfg(test)]
mod golden;
pub mod graph;
pub mod job;
mod js;
pub mod lsp;
pub mod symbols;
#[cfg(test)]
mod testing;
