//! The model credential proxy: a confined run's one way to its model.
//!
//! It runs on the trusted side and holds the real sign-in. The run gets the
//! proxy's address and a placeholder made for it, so there is nothing in the
//! run to steal: the placeholder works at this proxy only, while it is up.
//!
//! A model call can itself reach out, since a provider fetches what a
//! request names: a server for its connector, a web search, an image by
//! address. No wall around the run sees that connection. So the proxy reads
//! each body and passes on only the calls it can tell are none of those,
//! and refuses what it can't tell: a field, a tool or a kind of content it
//! doesn't know, a compressed body, a key given twice. The bytes it checked
//! are the bytes it sends.
//!
//! Each request leaves one [`Line`] with no header and no body in it.
//!
//! What this can't do: be the *only* way to the model. The wall around the
//! run must close every other one (docs/design/confinement.md).

mod anthropic;
mod json;
mod openai;
mod provider;
mod refusal;
mod rules;
mod server;

pub use provider::{Credential, Provider};
pub use refusal::{Name, Refusal};
pub use server::{Line, Log, Proxy, Running};
