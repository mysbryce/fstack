//! `client/src/routes/workspace.tsx`: a workspace's page. The feed with its composer in the middle, the right rail beside it.

mod composer;
mod highlight;
mod markdown;
mod menu;

pub use composer::{Composer, ComposerEvent};
