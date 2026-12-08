//! Native-only firewall migration boundary and source assessment primitives.
pub(crate) mod access;
pub(crate) mod analysis_body;
pub(crate) mod analysis_protocol;
pub(crate) mod artifact;
pub(crate) mod bootstrap;
pub(crate) mod bootstrap_flow;
pub(crate) mod controller;
pub(crate) mod facade;
pub(crate) mod files;
pub(crate) mod intake;
pub(crate) mod response;
pub(crate) mod review_worker;
pub(crate) mod runtime;
pub(crate) mod runtime_lease;
pub(crate) mod service;
pub(crate) mod source_evidence;
pub(crate) mod store;
