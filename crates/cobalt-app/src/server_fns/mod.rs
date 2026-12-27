//! The server-function boundary.
//!
//! Everything the browser can ask the server to do passes through here. Each
//! function re-establishes who is calling and re-checks their permission:
//! hiding a control in the UI is an aid, never the enforcement
//! (`design/05_non_functional.md` §6.3).

pub mod account;
pub mod attendance;
pub mod audit;
pub mod auth;
pub mod backup;
pub mod chat;
pub mod home;
pub mod issues;
pub mod mail;
pub mod meetings;
pub mod notifications;
pub mod org;
pub mod projects;
pub mod requests;
pub mod schedule;
pub mod search;
pub mod settings;
pub mod storage;
pub mod users;
pub mod views;
pub mod wiki;

#[cfg(feature = "ssr")]
pub mod guard;
#[cfg(feature = "ssr")]
pub mod support;
