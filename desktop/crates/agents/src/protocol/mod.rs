//! What the agents are told and what they answer: the preambles, the team, shared and board blocks, the reply blocks
//! (`<dispatch>`, `<shared>`, `<plan>`, `<report>`, `<member>`) and the notes to the orchestrator. This is
//! `server/agents/protocol.ts`; `fixtures/protocol` holds what that file gives, which the tests here must match.

mod blocks;
#[cfg(test)]
mod golden;
pub(crate) mod js;
mod parse;
mod preamble;

pub use blocks::*;
pub use parse::*;
pub use preamble::*;
