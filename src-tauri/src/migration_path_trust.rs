use std::path::{Component, Path};

/// Accept only a resolved Python.org framework interpreter, not an arbitrary
/// file under the framework tree or a logical venv path.
pub(super) fn framework_python_target(path: &Path) -> bool {
    let Ok(suffix) = path.strip_prefix("/Library/Frameworks/Python.framework/Versions") else {
        return false;
    };
    let parts: Vec<_> = suffix.components().collect();
    let [Component::Normal(version), Component::Normal(bin), Component::Normal(executable)] =
        parts.as_slice()
    else {
        return false;
    };
    let (Some(version), Some(bin), Some(executable)) =
        (version.to_str(), bin.to_str(), executable.to_str())
    else {
        return false;
    };
    let Some(minor) = version.strip_prefix("3.") else {
        return false;
    };
    !minor.is_empty()
        && minor.bytes().all(|digit| digit.is_ascii_digit())
        && bin == "bin"
        && executable == format!("python{version}")
}

pub(super) fn trusted_metadata(
    owner: u32,
    group: u32,
    mode: u32,
    symlink: bool,
    effective_user: u32,
    framework_interpreter: bool,
) -> bool {
    (owner == 0 || owner == effective_user)
        && (symlink
            || mode & 0o002 == 0
                && (mode & 0o020 == 0
                    || framework_interpreter && owner == 0 && (group == 0 || group == 80)))
}
