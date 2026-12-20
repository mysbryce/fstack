//! The api agent: fstack's own agent for OpenAI-compatible providers (`server/agents/api/` today). Providers live in
//! `providers.json`; a turn runs as its own process (`fstack api-turn`), so stop, the hang watch and retries work as
//! they do for a CLI.

mod agent;
mod cli;
mod js;
mod prompt;
mod providers;
#[cfg(test)]
mod standin;
mod tools;

pub use agent::{ApiTurn, Event, run_turn};
pub use cli::run;
pub use providers::{
    ApiTarget, InvalidProvider, add_provider, api_catalog, delete_provider, list_providers, parse_provider,
    resolve_api, update_provider,
};
