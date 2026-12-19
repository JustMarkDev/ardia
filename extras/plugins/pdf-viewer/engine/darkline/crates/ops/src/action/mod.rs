//! A document's actions, read as data and handed to a host: the JavaScript and other actions
//! `/Names`, `/OpenAction`, `/AA`, `/A`, `/Next` and the outline carry, and the UI-free boundary
//! (`ActionHost`) they ask for prompts and effects through.
//!
//! Static reading only: nothing here runs a script, opens a URI, submits a form or prints.

pub mod host;
pub mod inventory;
pub mod link_leak;
pub mod parse;
pub mod submit;

pub use host::{ActionEffect, ActionHost, ActionOutcome, AlertKind, DocViewState, HostPrompt, OcgViewState, PromptAnswer, effect_json, prompt_json};
pub use inventory::{FieldActionsReport, FieldScripts, NamedScript, OpenActionReport, PageTriggerScript, ScriptText, ScriptsReport, TriggerScript, script_inventory};
pub use link_leak::{leaked_fields_in_doc, leaked_form_fields};
pub use parse::{DocumentActions, MAX_DOC_BYTES, MAX_SCRIPT_BYTES, MAX_SCRIPTS, Script, action_chain, document_actions};
pub use submit::{MAX_REDIRECTS, PreparedSubmit, SubmitDecision, SubmitFormat, SubmitOutcome, SubmitRefusal, prepare_submit};
#[cfg(not(target_arch = "wasm32"))]
pub use submit::{SubmitLookup, SubmitRequest, SubmitResponse, SubmitTransport, SystemLookup, TransportError, send_submit_with};
#[cfg(all(not(target_arch = "wasm32"), feature = "submit"))]
pub use submit::{UreqTransport, send_submit};