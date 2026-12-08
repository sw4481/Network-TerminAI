//! Root/binding evidence only; never full schema, provenance or publication authority.
use super::analysis_protocol::{ArtifactRef, OutputFormat};
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::fmt;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) struct Error;
impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("FW_ANALYSIS_BODY")
    }
}
impl fmt::Debug for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        fmt::Display::fmt(self, f)
    }
}
impl std::error::Error for Error {}
type Result<T> = std::result::Result<T, Error>;

pub(crate) struct SourceBinding {
    sha256: String,
    byte_length: u64,
}
impl SourceBinding {
    pub(crate) fn from_source(bytes: &[u8]) -> Result<Self> {
        if bytes.len() > 268435412 {
            return Err(Error);
        }
        Ok(Self {
            sha256: format!("{:x}", Sha256::digest(bytes)),
            byte_length: bytes.len() as u64,
        })
    }
}
pub(crate) struct AssessmentBinding {
    version: u64,
    selected_context: Value,
    scope: Value,
}
impl AssessmentBinding {
    /// Expected ref and plaintext must come from protected native input ownership.
    pub(crate) fn from_inputs(
        bytes: &[u8],
        reference: &ArtifactRef,
        source: &SourceBinding,
    ) -> Result<Self> {
        if bytes.len() > 134217728
            || bytes.len() as u64 != reference.byte_length
            || format!("{:x}", Sha256::digest(bytes)) != reference.sha256
        {
            return Err(Error);
        }
        let mut root = parse(bytes)?;
        keys(
            &root,
            &[
                "version",
                "kind",
                "source_sha256",
                "selected_context",
                "scope",
                "component_decisions",
            ],
        )?;
        let version = version(&root)?;
        if root["kind"] != "analysis_inputs"
            || root["source_sha256"].as_str() != Some(&source.sha256)
        {
            return Err(Error);
        }
        let mut names = vec![
            "ipv4_addresses",
            "ipv6_addresses",
            "protocol_services",
            "schedules",
        ];
        if matches!(version, 2 | 3) {
            names.extend(["networking", "policies"]);
        }
        if version == 3 {
            names.extend(["nat", "identity", "inspection"]);
        }
        keys(&root["component_decisions"], &names)?;
        if !root["selected_context"].is_object() || !root["scope"].is_object() {
            return Err(Error);
        }
        Ok(Self {
            version,
            selected_context: root["selected_context"].take(),
            scope: root["scope"].take(),
        })
    }
}
fn parse(bytes: &[u8]) -> Result<Value> {
    super::analysis_protocol::strict_body_json(bytes).map_err(|_| Error)
}
fn keys(v: &Value, names: &[&str]) -> Result<()> {
    let o = v.as_object().ok_or(Error)?;
    if o.len() != names.len() || names.iter().any(|k| !o.contains_key(*k)) {
        return Err(Error);
    }
    Ok(())
}
fn version(v: &Value) -> Result<u64> {
    match v["version"].as_u64() {
        Some(n @ (1 | 2 | 3)) => Ok(n),
        _ => Err(Error),
    }
}
pub(crate) fn gate_output<'a>(
    bytes: &'a [u8],
    format: OutputFormat,
    source: &SourceBinding,
    assessment: Option<&AssessmentBinding>,
) -> Result<&'a [u8]> {
    let root = parse(bytes)?;
    let version = version(&root)?;
    let mut names = vec![
        "version",
        "kind",
        "source_sha256",
        "source_byte_length",
        "assessment_only",
        "effective_resolved",
        "absolute_resolved",
        "execution_admitted",
    ];
    match format {
        OutputFormat::SourceInventory => {
            names.extend([
                "declared_version",
                "declared_build",
                "completeness",
                "contexts",
                "tables",
                "feature_counts",
                "safe_issues",
            ]);
            if version != 1
                || root["kind"] != "source_discovery"
                || root["completeness"] != "unknown"
            {
                return Err(Error);
            }
            for k in ["declared_version", "declared_build"] {
                if !root[k].is_null() && !root[k].is_string() {
                    return Err(Error);
                }
            }
            for k in ["contexts", "tables", "feature_counts", "safe_issues"] {
                if !root[k].is_array() {
                    return Err(Error);
                }
            }
        }
        OutputFormat::SourceAssessment => {
            let expected = assessment.ok_or(Error)?;
            names.extend([
                "source_line_count",
                "source_metadata",
                "selected_context",
                "scope",
                "inventory",
                "components",
                "resources",
                "issues",
                "blocked",
            ]);
            if matches!(version, 2 | 3) {
                names.push("blocked_features");
                if !root["blocked_features"].is_array() {
                    return Err(Error);
                }
            }
            if version == 3 {
                names.extend(["source_coverage_complete", "questions", "requirements"]);
                if root["source_coverage_complete"].as_bool() != Some(false)
                    || !root["questions"].is_array()
                    || !root["requirements"].is_array()
                {
                    return Err(Error);
                }
            }
            if version != expected.version
                || root["kind"] != "source_assessment"
                || root["selected_context"] != expected.selected_context
                || root["scope"] != expected.scope
                || !root["blocked"].is_boolean()
                || !root["source_line_count"]
                    .as_u64()
                    .is_some_and(|n| (1..=268435457).contains(&n))
            {
                return Err(Error);
            }
            for k in ["source_metadata", "inventory"] {
                if !root[k].is_object() {
                    return Err(Error);
                }
            }
            for k in ["components", "resources", "issues"] {
                if !root[k].is_array() {
                    return Err(Error);
                }
            }
        }
    }
    keys(&root, &names)?;
    if root["source_sha256"].as_str() != Some(&source.sha256)
        || root["source_byte_length"].as_u64() != Some(source.byte_length)
        || root["assessment_only"].as_bool() != Some(true)
    {
        return Err(Error);
    }
    for k in [
        "effective_resolved",
        "absolute_resolved",
        "execution_admitted",
    ] {
        if root[k].as_bool() != Some(false) {
            return Err(Error);
        }
    }
    // AST drops here; only the exact original bytes leave the gate.
    Ok(bytes)
}
